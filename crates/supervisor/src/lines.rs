use std::io;
use std::time::Duration;

use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{SemaphorePermit, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};

use crate::Error;
use crate::worker::{Worker, communication, discard};

const LINE_BYTES: usize = 1024 * 1024;
const REQUEST_BYTES: usize = 8 * LINE_BYTES;
const OUTPUT_BYTES: usize = 16 * LINE_BYTES;
const OUTPUT_LINES: usize = 32768;
const DIAGNOSTIC_BYTES: u64 = 1024 * 1024;
const CLOSED: Error = Error::Communication(io::ErrorKind::BrokenPipe);

struct Write {
    bytes: Vec<u8>,
    ack: oneshot::Sender<()>,
}

/// A single supervised process with one writer and one cancellation-safe reader.
/// Dropping it requests tree cleanup. Await finish or terminate to observe failures.
pub struct LineProcess {
    input: Option<mpsc::Sender<Write>>,
    sent: usize,
    output: mpsc::Receiver<Vec<u8>>,
    cancel: Option<oneshot::Sender<()>>,
    owner: JoinHandle<Result<(), Error>>,
    result: Option<Result<(), Error>>,
}

impl LineProcess {
    pub(super) fn spawn(
        command: Command,
        timeout: Duration,
        permit: SemaphorePermit<'static>,
        home: Option<TempDir>,
    ) -> Result<Self, Error> {
        let deadline = Instant::now() + timeout;
        let mut worker = Worker::spawn(command)?;
        let (input, incoming) = mpsc::channel(1);
        // The total byte and line ceilings also bound the queue. Reading stdout
        // must stay independent of a caller blocked on a large write to stdin.
        let (outgoing, output) = mpsc::channel(OUTPUT_LINES);
        let (cancel, cancelled) = oneshot::channel();
        let owner = tokio::spawn(async move {
            let _permit = permit;
            let result = tokio::select! {
                biased;
                _ = cancelled => Ok(()),
                result = timeout_at(deadline, exchange(&mut worker, incoming, outgoing, home.is_some())) =>
                    result.unwrap_or(Err(Error::Timeout)),
            };
            if !worker.reaped() {
                worker.terminate().await?;
            }
            drop(home);
            result
        });
        Ok(Self {
            input: Some(input),
            sent: 0,
            output,
            cancel: Some(cancel),
            owner,
            result: None,
        })
    }

    /// Write one line and its terminating LF. A successful write establishes
    /// neither provider acceptance nor application-level delivery.
    pub async fn send(&mut self, line: &[u8]) -> Result<(), Error> {
        if line.len() > LINE_BYTES || line.iter().any(|b| matches!(b, b'\r' | b'\n')) {
            return Err(Error::InvalidRequest);
        }
        let mut bytes = line.to_vec();
        bytes.push(b'\n');
        self.write(bytes).await
    }

    /// Write one bounded chunk with no delimiter, for stdin read through EOF.
    /// A cancelled write has an unknown outcome. Never replay it implicitly.
    pub async fn send_raw(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.is_empty() || bytes.len() > LINE_BYTES {
            return Err(Error::InvalidRequest);
        }
        self.write(bytes.to_vec()).await
    }

    async fn write(&mut self, bytes: Vec<u8>) -> Result<(), Error> {
        let tx = self.input.as_ref().ok_or(CLOSED)?;
        if self.sent + bytes.len() > REQUEST_BYTES {
            return Err(Error::InvalidRequest);
        }
        self.sent += bytes.len();
        let (ack, written) = oneshot::channel();
        if tx.send(Write { bytes, ack }).await.is_err() || written.await.is_err() {
            self.wait().await?;
            return Err(CLOSED);
        }
        Ok(())
    }

    /// Close stdin once all submitted writes finish. Already closed is harmless.
    pub fn close_input(&mut self) {
        self.input = None;
    }

    /// Read the next complete line without LF or CRLF. This method is safe to
    /// cancel in select. None requires drained pipes and a successful process exit.
    pub async fn recv(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if let Some(line) = self.output.recv().await {
            return Ok(Some(line));
        }
        self.wait().await?;
        Ok(None)
    }

    /// Close stdin, drain remaining output without delivering it, then reap the child.
    pub async fn finish(mut self) -> Result<(), Error> {
        self.close_input();
        self.wait().await
    }

    /// Request forced group or job termination and await cleanup. An earlier
    /// terminal error, including a timeout, remains observable.
    pub async fn terminate(mut self) -> Result<(), Error> {
        self.cancel = None;
        self.wait().await
    }

    async fn wait(&mut self) -> Result<(), Error> {
        if let Some(result) = self.result {
            return result;
        }
        // Await by reference. Cancelling a recv never loses the owner's handle.
        let result = (&mut self.owner).await.unwrap_or(Err(Error::Cleanup));
        self.result = Some(result);
        result
    }
}

async fn exchange(
    worker: &mut Worker,
    input: mpsc::Receiver<Write>,
    output: mpsc::Sender<Vec<u8>>,
    probe: bool,
) -> Result<(), Error> {
    let (stdin, stdout, stderr) = worker.pipes()?;
    let finish = async {
        tokio::try_join!(
            read_lines(stdout, output, probe),
            discard(stderr, DIAGNOSTIC_BYTES)
        )?;
        // Keep the leader unreaped while descendants may still hold a pipe.
        worker.wait().await
    };
    tokio::pin!(finish);
    tokio::select! {
        result = write_input(stdin, input) => {
            result?;
            finish.await
        }
        result = &mut finish => result,
    }
}

async fn write_input(
    mut stdin: impl AsyncWrite + Unpin,
    mut input: mpsc::Receiver<Write>,
) -> Result<(), Error> {
    while let Some(Write { bytes, ack }) = input.recv().await {
        stdin.write_all(&bytes).await.map_err(communication)?;
        let _ = ack.send(());
    }
    Ok(())
}

async fn read_lines(
    stdout: impl AsyncRead + Unpin,
    output: mpsc::Sender<Vec<u8>>,
    probe: bool,
) -> Result<(), Error> {
    let mut reader = BufReader::new(stdout);
    let mut remaining = OUTPUT_BYTES;
    let mut count = 0;
    loop {
        let mut line = Vec::new();
        let bytes = (&mut reader)
            .take((LINE_BYTES + 2).min(remaining + 1) as u64)
            .read_until(b'\n', &mut line)
            .await
            .map_err(communication)?;
        if bytes == 0 {
            return Ok(());
        }
        count += 1;
        if count > OUTPUT_LINES || bytes > remaining {
            return Err(Error::OutputLimit);
        }
        remaining -= bytes;
        if line.last() == Some(&b'\n') {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
        } else if !probe && bytes <= LINE_BYTES {
            // Never treat a truncated final NDJSON frame as a receipt.
            return Err(Error::InvalidResponse);
        }
        if line.len() > LINE_BYTES {
            return Err(Error::OutputLimit);
        }
        output.try_send(line).map_err(|_| CLOSED)?;
    }
}

#[cfg(test)]
mod tests;
