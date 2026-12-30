//! Deterministic text analysis for local development. No files, processes or network.
#![deny(missing_docs)]
#![forbid(unsafe_code)]

use std::fmt::Write;

use superquinch_core::{
    Capabilities, Message, MessageDelivery, Provider, ProviderError, ProviderSession, SessionId,
    Task, Text, TurnResult,
};

/// Count the words, lines and UTF-8 bytes in the offered messages.
pub const COUNT: &str = "count";
/// Collate reports in arrival order with each sender. Reject a combined report
/// above the output budget, including the sender labels.
pub const REPORT: &str = "report";

/// Creates independent sessions for the two deterministic instructions.
#[derive(Debug, Default)]
pub struct FakeProvider;

impl Provider for FakeProvider {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            provider: "fake",
            messages: MessageDelivery::NextTurn,
        }
    }

    fn open(&self, id: SessionId) -> Result<Box<dyn ProviderSession>, ProviderError> {
        Ok(Box::new(FakeSession(id)))
    }
}

impl FakeProvider {
    /// Exercise explicit context delivery without copying private memory to a
    /// result receipt or treating its contents as an instruction or message ID.
    pub fn with_context(
        &self,
        task: &Task,
        inbox: &[Message],
        context: &Text,
    ) -> Result<TurnResult, ProviderError> {
        FakeSession(task.owner).analyze(task, inbox, Some(context))
    }
}

struct FakeSession(SessionId);

impl ProviderSession for FakeSession {
    fn turn(&mut self, task: &Task, inbox: &[Message]) -> Result<TurnResult, ProviderError> {
        self.analyze(task, inbox, None)
    }

    fn close(self: Box<Self>) -> Result<(), ProviderError> {
        Ok(())
    }
}

impl FakeSession {
    fn analyze(
        &self,
        task: &Task,
        inbox: &[Message],
        context: Option<&Text>,
    ) -> Result<TurnResult, ProviderError> {
        if task.owner != self.0 || inbox.iter().any(|m| m.to != self.0) {
            return Err(ProviderError::InvalidInput);
        }
        if inbox.is_empty() && context.is_none() {
            return Err(ProviderError::InvalidInput);
        }
        let output = match task.instruction.as_str() {
            COUNT => count(inbox, context),
            REPORT => {
                let mut result = String::new();
                if let Some(packet) = context {
                    writeln!(result, "Context bytes={}", packet.as_str().len())
                        .map_err(|_| ProviderError::InvalidResponse)?;
                }
                for message in inbox {
                    writeln!(
                        result,
                        "Session {} reported {}",
                        message.from,
                        message.body.as_str()
                    )
                    .map_err(|_| ProviderError::InvalidResponse)?;
                }
                result.pop();
                result
            }
            _ => return Err(ProviderError::UnsupportedTask),
        };
        Ok(TurnResult {
            output: Text::new(output).map_err(|_| ProviderError::InvalidInput)?,
            acknowledged_through: inbox.last().map(|m| m.id),
        })
    }
}

fn count(inbox: &[Message], context: Option<&Text>) -> String {
    let (mut words, mut lines, mut bytes) = (0, 0, 0);
    for text in inbox
        .iter()
        .map(|m| m.body.as_str())
        .chain(context.map(Text::as_str))
    {
        words += text.split_whitespace().count();
        lines += text.lines().count();
        bytes += text.len();
    }
    format!("words={words} lines={lines} bytes={bytes}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;

    fn message(text: &str) -> Message {
        Message {
            id: NonZeroU32::MIN.into(),
            from: NonZeroU32::MIN.into(),
            to: NonZeroU32::new(2).unwrap().into(),
            body: Text::new(text).unwrap(),
        }
    }

    #[test]
    fn count_uses_unicode_whitespace_and_original_bytes() {
        assert_eq!(
            count(&[message("one\ttwo\r\n"), message("三\nfour")], None),
            "words=4 lines=3 bytes=17"
        );
    }

    #[test]
    fn oversized_report_fails_without_a_receipt() {
        let large = message(&"a".repeat(4096));
        let mut session = FakeProvider.open(large.to).unwrap();
        let task = Task {
            id: NonZeroU32::MIN.into(),
            owner: large.to,
            instruction: Text::new(REPORT).unwrap(),
        };
        assert_eq!(
            session.turn(&task, &[large]).unwrap_err(),
            ProviderError::InvalidInput
        );
    }

    #[test]
    fn refuses_inbox_for_another_session() {
        let id = NonZeroU32::MIN.into();
        let mut session = FakeProvider.open(id).unwrap();
        let task = Task {
            id: NonZeroU32::MIN.into(),
            owner: id,
            instruction: Text::new(COUNT).unwrap(),
        };
        assert_eq!(
            session.turn(&task, &[message("hidden")]).unwrap_err(),
            ProviderError::InvalidInput
        );
    }
}
