//! Owner-only posts use the same durable receipts, queue and dispatch path
//! as user text. No code here starts a provider or acts on plain replies.
use super::*;
use superquinch_core::Text;
use superquinch_harness::Assignment;
use superquinch_protocol::{ChatTarget, SubagentReport, TeamStep, chat_text_allowed};

pub(super) fn internal_post(call: &Call) -> bool {
    matches!(
        call,
        Call::ChatPost {
            step: Some(
                TeamStep::Assignment { .. } | TeamStep::Handoff { .. } | TeamStep::Review { .. }
            ),
            ..
        }
    )
}

pub(super) async fn check_handoffs(data: &Path, call: &Call) -> Result<(), Fault> {
    let Call::ChatPost {
        lead,
        targets,
        step:
            Some(TeamStep::User {
                config: Some(cfg),
                summary_only: false,
            }),
        ..
    } = call
    else {
        return Ok(());
    };
    // A direct update or disabled delegation cannot create a handoff.
    if !cfg.coordinate
        || lead.is_some_and(
            |id| !matches!(targets.as_slice(),[ChatTarget::Member{session}] if *session==id),
        )
    {
        return Ok(());
    }
    let names = cfg
        .recruits
        .iter()
        .filter(|r| r.handoff)
        .map(|r| r.profile.clone())
        .collect::<Vec<_>>();
    if names.is_empty() {
        return Ok(());
    }
    let data = data.to_owned();
    tokio::task::spawn_blocking(move || {
        let available = crate::setup::configured(&data)?;
        if names
            .iter()
            .all(|name| available.iter().any(|p| p.direct && p.name == *name))
        {
            Ok(())
        } else {
            Err(Fault::new(
                -32005,
                "Choose a configured Claude Code account for each manual handoff",
            ))
        }
    })
    .await
    .map_err(|_| Fault::internal())?
}

impl Owner {
    /// Validate the entire batch on a disposable projection before any
    /// recipient becomes visible. The actor retains ownership through commit.
    pub(super) async fn prepare_batch(
        &self,
        lead: SessionRef,
        task: TaskRef,
        jobs: &[Assignment],
    ) -> Result<(u16, Vec<Call>), Fault> {
        if self.revision + jobs.len() as u64 + 2 >= REVISION_LIMIT {
            return Err(policy::denied());
        }
        let (source, calls) = self.state.team_batch(lead, task, jobs)?;
        let mut next = self.state.clone();
        let mut targets = Vec::new();
        for call in &calls {
            let Action::Complete(Reply::ChatAccepted { sessions, .. }) =
                next.apply(call.clone())?
            else {
                return Err(Fault::internal());
            };
            targets.extend(sessions);
        }
        next.check_chat_scope(&self.data, lead, &targets).await?;
        Ok((source, calls))
    }

    pub(super) async fn dispatch_batch(
        &mut self,
        lead: SessionRef,
        source: u16,
        calls: Vec<Call>,
    ) -> Result<()> {
        let mut pending = false;
        for call in calls {
            let automated = matches!(
                &call,
                Call::ChatPost {
                    step: Some(TeamStep::Assignment { .. }),
                    ..
                }
            );
            let result = self
                .mutate(
                    call.key()
                        .ok_or_else(|| anyhow!("missing assignment key"))?,
                    call,
                    None,
                )
                .await?;
            if !matches!(
                result,
                Admission::Ready(Outcome::Result(Reply::ChatAccepted { .. }))
            ) {
                // A folder or profile may have changed after the preflight.
                // Never substitute another account or replay this batch.
                break;
            }
            pending |= automated;
        }
        if pending {
            self.state.await_reports(lead, source);
        }
        Ok(())
    }

    pub(super) async fn collect_reports(&mut self) -> Result<()> {
        while let Some(batch) = self.state.take_reports() {
            let lead = batch.lead;
            let source = batch.source;
            let mut reports = Vec::new();
            let budget = 3200 / batch.workers.len().max(1);
            for (index, task) in batch.workers {
                let (status, output, subagents) = if let Some(task) = task {
                    match self.read(Call::Result { task }).await? {
                        Outcome::Result(Reply::ProviderCompleted {
                            output, subagents, ..
                        }) => {
                            let status = if subagents.is_some_and(SubagentReport::incomplete) {
                                "subagents incomplete"
                            } else {
                                "completed"
                            };
                            (status, output, subagents)
                        }
                        Outcome::Error(fault) if fault.code == -32014 => {
                            ("cancelled", String::new(), None)
                        }
                        _ => ("no verified result", String::new(), None),
                    }
                } else {
                    ("not dispatched", String::new(), None)
                };
                reports.push(report(index, status, &output, subagents, budget));
            }
            let body = serde_json::json!({"source":source,"manual_handoffs":batch.manual,
                "worker_reports":reports});
            let Ok(text) = Text::new(body.to_string()) else {
                continue;
            };
            if !chat_text_allowed(&text) {
                continue;
            }
            let key = RequestKey::generate();
            let call = Call::ChatPost {
                key,
                lead: Some(lead),
                targets: vec![ChatTarget::Member { session: lead }],
                text: Some(text),
                title: None,
                scope: None,
                step: Some(TeamStep::Review { source }),
            };
            // A closed or full lead cannot receive the summary. The worker
            // receipts stay available. No hidden retries or fresh sessions.
            self.mutate(key, call, None).await?;
        }
        Ok(())
    }
}

/// Bound the serialized size, including escapes, without cutting a scalar.
fn report(
    index: usize,
    status: &str,
    output: &str,
    subagents: Option<SubagentReport>,
    budget: usize,
) -> serde_json::Value {
    // Validate before JSON escaping and truncation. An unsafe reply must
    // neither leak through an escape nor suppress unrelated worker reports.
    let (status, output) = if !output.is_empty()
        && (!superquinch_protocol::chat_body_allowed(output) || output.trim().is_empty())
    {
        ("withheld", "")
    } else {
        (status, output)
    };
    let mut n = output.len().min(budget);
    loop {
        let body = &output[..output.floor_char_boundary(n)];
        let mut value = serde_json::json!({"worker":index,"status":status,
            "body":body,"truncated":body.len()!=output.len()});
        if let Some(counts) = subagents {
            value["subagents"] = serde_json::json!(counts);
        }
        if value.to_string().len() <= budget || n == 0 {
            return value;
        }
        n = n * 3 / 4;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_preserve_safe_peers_and_never_split_escaped_text_or_forward_hidden_content() {
        let budget = 3200 / 7;
        for marker in ["\u{202e}", "secret=", "\u{0007}"] {
            let rejected = report(
                1,
                "completed",
                &format!("{}{}", "x".repeat(budget), marker),
                None,
                budget,
            );
            assert_eq!(rejected["status"], "withheld");
            assert_eq!(rejected["body"], "");
        }
        let message = "🌴\n\t\"\\".repeat(980);
        let reports = (1..=7)
            .map(|i| {
                report(
                    i,
                    "subagents incomplete",
                    &message,
                    Some(SubagentReport {
                        started: 4,
                        completed: 0,
                        required: Some(4),
                    }),
                    budget,
                )
            })
            .collect::<Vec<_>>();
        for item in &reports {
            assert!(item.to_string().len() <= budget);
            assert_eq!(item["truncated"], true);
            let excerpt = item["body"].as_str().unwrap();
            assert!(!excerpt.is_empty() && message.starts_with(excerpt));
        }
        let body = serde_json::json!({"source":110,"manual_handoffs":0,"worker_reports":reports});
        assert!(chat_text_allowed(&Text::new(body.to_string()).unwrap()));
    }
}
