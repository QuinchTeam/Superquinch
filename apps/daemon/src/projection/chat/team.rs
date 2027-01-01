//! A grant is a per-user-post snapshot. Only aliases in the snapshot's
//! roster can turn into work. Native agents never enter the address book.
use super::*;
use superquinch_harness::{Preferences, Recipient, Role, TeamTurn};
use superquinch_protocol::Recruit;

fn config(post: &ChatPost) -> Option<&TeamConfig> {
    if let Some(TeamStep::User { config, .. }) = &post.step {
        config.as_deref()
    } else {
        None
    }
}

// A persisted Unsent record only reserves a handoff while the owner
// still holds its live queue entry. Withdrawal and restart release it.
fn accepted(catalog: &Catalog, lead: SessionRef, post: &ChatPost) -> bool {
    post.deliveries.iter().any(|delivery| {
        matches!(delivery.state, ChatState::Dispatched { .. })
            || (delivery.state == ChatState::Unsent
                && catalog.queue.contains(&Pending {
                    lead,
                    offset: post.offset,
                    session: lead,
                }))
    })
}

fn reported_offsets(catalog: &Catalog, lead: SessionRef, posts: &[ChatPost]) -> Vec<u16> {
    posts
        .iter()
        .filter_map(|post| match post.step {
            Some(TeamStep::Report { assignment }) if accepted(catalog, lead, post) => {
                Some(assignment)
            }
            _ => None,
        })
        .collect()
}

pub(super) fn view(catalog: &Catalog, lead: SessionRef, posts: &[ChatPost]) -> Option<TeamView> {
    let latest = posts.iter().rev().find_map(config)?.clone();
    let reported = reported_offsets(catalog, lead, posts);
    let pending = unanswered(posts, &reported).collect();
    Some(TeamView {
        pending,
        config: Box::new(latest),
        reported,
    })
}

fn unanswered<'a>(posts: &'a [ChatPost], reported: &'a [u16]) -> impl Iterator<Item = u16> + 'a {
    posts.iter().filter_map(|post| {
        (matches!(post.step, Some(TeamStep::Handoff { .. })) && !reported.contains(&post.offset))
            .then_some(post.offset)
    })
}

/// Keep a review slot per live batch and one return slot for each open
/// handoff, including those on older pages. New work cannot consume them.
fn reserved(catalog: &Catalog, lead: SessionRef, posts: &[ChatPost]) -> usize {
    let active = live_reviews(catalog, lead);
    let reported = reported_offsets(catalog, lead, posts);
    active + unanswered(posts, &reported).count()
}

fn live_reviews(catalog: &Catalog, lead: SessionRef) -> usize {
    catalog.rounds.iter().filter(|(id, _)| *id == lead).count()
}

pub(super) fn fits(catalog: &Catalog, lead: SessionRef, posts: &[ChatPost]) -> bool {
    // A withdrawn or orphaned manual return can reopen a handoff close to
    // the hard cap. Preserve all live reviews even in that case. Manual
    // resubmissions compete for the remaining slots, never a review slot.
    let reserve = match posts.last().and_then(|p| p.step.as_ref()) {
        Some(TeamStep::Review { .. } | TeamStep::Report { .. }) => live_reviews(catalog, lead),
        _ => reserved(catalog, lead, posts),
    };
    posts.len() + reserve <= POSTS
}

fn only(post: &ChatPost, session: SessionRef) -> bool {
    matches!(&post.deliveries[..],[d] if d.session==session && !d.spawned)
}

fn initiated(post: &ChatPost, lead: SessionRef) -> bool {
    matches!(
        post.step,
        Some(TeamStep::User {
            summary_only: false,
            ..
        })
    ) && post.text.is_some()
        && post.deliveries.first().is_some_and(|d| d.session == lead)
        && post.deliveries[1..]
            .iter()
            .all(|d| d.state == ChatState::Added)
        && config(post).is_some_and(|c| c.coordinate)
}

fn grant<'a>(config: &'a TeamConfig, profile: &ProfileId, handoff: bool) -> Option<&'a Recruit> {
    config
        .recruits
        .iter()
        .find(|r| r.profile == *profile && r.handoff == handoff)
}

fn valid_preferences(p: &Preferences, provider: Harness) -> bool {
    if !p.valid() || p.labels().any(superquinch_core::sensitive) {
        return false;
    }
    match provider {
        Harness::Antigravity => {
            p.speed.is_none()
                && p.subagents == superquinch_harness::Subagents::Auto
                && p.subagent_model.is_none()
                && p.subagent_effort.is_none()
                && p.effort.as_deref().is_none_or(|level| {
                    matches!(level, "none" | "low" | "medium" | "high" | "extra" | "max")
                })
        }
        // Codex 0.169 exposes reasoning effort as a model-specific
        // string. Validate its shape above. The selected model decides
        // which levels it supports, including newly advertised ones.
        Harness::Codex => true,
        Harness::Claude => {
            p.speed.is_none()
                && p.subagents.required().is_none()
                && [&p.model, &p.subagent_model]
                    .into_iter()
                    .flatten()
                    .all(|model| matches!(model.as_str(), "opus" | "sonnet" | "haiku" | "fable"))
                && [&p.effort, &p.subagent_effort]
                    .into_iter()
                    .flatten()
                    .all(|effort| {
                        matches!(effort.as_str(), "low" | "medium" | "high" | "xhigh" | "max")
                    })
        }
    }
}

fn invalid() -> Fault {
    Fault::new(
        -32005,
        "Review the team's approved accounts, settings and worker limit",
    )
}

impl Projection {
    fn provider_of(&self, profile: &ProfileId) -> Result<Harness, Fault> {
        self.bindings
            .get(profile)
            .map(|binding| binding.provider)
            .ok_or_else(invalid)
    }

    fn member_profile(&self, session: SessionRef) -> Result<ProfileId, Fault> {
        self.profile(self.session(session)?)
    }

    fn check_config(
        &self,
        lead: SessionRef,
        posts: &[ChatPost],
        cfg: &TeamConfig,
    ) -> Result<(), Fault> {
        let leader = self.member_profile(lead)?;
        if (cfg.coordinate && self.provider_of(&leader)? != Harness::Codex)
            || !(1..MEMBERS).contains(&usize::from(cfg.limit))
            || cfg.recruits.len() > MEMBERS
            || cfg.members.len() != members(posts).count()
            || serde_json::to_vec(cfg).map_or(true, |bytes| {
                bytes.len() > superquinch_protocol::CHAT_SETTINGS_BYTES
            })
        {
            return Err(invalid());
        }
        let mut names = BTreeSet::new();
        for recruit in &cfg.recruits {
            let provider = if recruit.handoff {
                Harness::Claude
            } else {
                self.provider_of(&recruit.profile)?
            };
            if !names.insert(&recruit.profile)
                || (provider == Harness::Claude) != recruit.handoff
                || (!self.chats.scopes.contains_key(&lead) && recruit.profile != leader)
                || !valid_preferences(&recruit.settings, provider)
                || superquinch_core::sensitive(&recruit.profile.to_string())
            {
                return Err(invalid());
            }
        }
        for (id, prefs) in members(posts).zip(&cfg.members) {
            // Previous clients could add other provider kinds. Preserve
            // their positions without granting those profiles new capabilities.
            let profile = self.member_profile(id)?;
            let Some(provider @ (Harness::Codex | Harness::Antigravity)) =
                self.bindings.get(&profile).map(|b| b.provider)
            else {
                if prefs != &Preferences::default() {
                    return Err(invalid());
                }
                continue;
            };
            if !valid_preferences(prefs, provider)
                || (id == lead && prefs.subagents.required().is_some())
                || (id == lead
                    && cfg.coordinate
                    && (prefs.subagent_model.is_some() || prefs.subagent_effort.is_some()))
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// Check on admission and on every recovered prefix. Never reconstruct
    /// grants from the currently connected profiles or active UI selection.
    pub(super) fn validate_step(&self, lead: SessionRef, posts: &[ChatPost]) -> Result<(), Fault> {
        let Some((post, prior)) = posts.split_last() else {
            return Err(invalid());
        };
        let Some(step) = &post.step else {
            // Before the first team action, plain clients still own their original chats.
            // Once configured, dropping the step would restore the lead's native tools.
            if prior.iter().any(|p| p.step.is_some()) {
                return Err(Fault::new(
                    -32005,
                    "Open this team with a current client to preserve its worker settings",
                ));
            }
            return Ok(());
        };
        let source_config = |source: u16| {
            let origin = prior
                .get(usize::from(source))
                .filter(|p| initiated(p, lead))
                .ok_or_else(invalid)?;
            config(origin).ok_or_else(invalid)
        };
        if !matches!(step, TeamStep::User { .. }) && post.text.is_none() {
            return Err(invalid());
        }
        match step {
            TeamStep::User {
                config: Some(cfg),
                summary_only,
            } => {
                if *summary_only && (!only(post, lead) || post.text.is_none()) {
                    return Err(invalid());
                }
                self.check_config(lead, posts, cfg)?;
            }
            TeamStep::User { config: None, .. } => return Err(invalid()),
            TeamStep::Report { assignment } => {
                if !only(post, lead)
                    || !matches!(
                        prior
                            .get(usize::from(*assignment))
                            .and_then(|p| p.step.as_ref()),
                        Some(TeamStep::Handoff { .. })
                    )
                    || prior
                        .iter()
                        .any(|p| p.step == post.step && accepted(&self.chats, lead, p))
                {
                    return Err(invalid());
                }
            }
            TeamStep::Review { source } => {
                source_config(*source)?;
                if !only(post, lead)
                    || prior.iter().any(|p| p.step == post.step)
                    || !prior
                        .iter()
                        .any(|p| p.step == Some(TeamStep::Assignment { source: *source }))
                {
                    return Err(invalid());
                }
            }
            TeamStep::Handoff { source, .. } | TeamStep::Assignment { source } => {
                let cfg = source_config(*source)?;
                let mut count = 0;
                for other in prior {
                    match &other.step {
                        Some(
                            TeamStep::Assignment { source: id }
                            | TeamStep::Handoff { source: id, .. },
                        ) if id == source => {
                            count += 1;
                            if (post.deliveries.is_empty() && post.step == other.step)
                                || other.deliveries.iter().any(|d| only(post, d.session))
                            {
                                return Err(invalid());
                            }
                        }
                        Some(TeamStep::Review { source: id }) if id == source => {
                            return Err(invalid());
                        }
                        _ => (),
                    }
                }
                if count >= cfg.limit {
                    return Err(full());
                }
                if let TeamStep::Handoff { profile, .. } = step {
                    if grant(cfg, profile, true).is_none() || !post.deliveries.is_empty() {
                        return Err(invalid());
                    }
                } else {
                    let [d] = &post.deliveries[..] else {
                        return Err(invalid());
                    };
                    if d.session == lead
                        || grant(cfg, &self.member_profile(d.session)?, false).is_none()
                        || (!d.spawned
                            && !members(&prior[..=usize::from(*source)]).any(|s| s == d.session))
                    {
                        return Err(invalid());
                    }
                }
            }
        }
        Ok(())
    }

    fn roster(
        &self,
        lead: SessionRef,
        room: &[ChatPost],
        origin: &ChatPost,
        cfg: &TeamConfig,
    ) -> Result<Role, Fault> {
        let rows = self.session_rows();
        let mut roster = Vec::new();
        let ready = |session| {
            rows.iter().any(|s| {
                s.id == session && matches!(s.state, SessionState::Idle | SessionState::Running)
            }) && self
                .chats
                .queue
                .iter()
                .filter(|q| q.session == session)
                .count()
                < QUEUE
        };
        for (index, session) in members(&room[..=usize::from(origin.offset)])
            .enumerate()
            .skip(1)
        {
            let name = self.member_profile(session)?;
            if grant(cfg, &name, false).is_none() {
                continue;
            }
            let provider = self.provider_of(&name)?;
            roster.push(Recipient {
                alias: format!("worker-{index}"),
                provider: provider.name().into(),
                account: name.to_string(),
                available: ready(session),
                subagents: (provider == Harness::Codex)
                    .then_some(cfg.members.get(index).ok_or_else(invalid)?.subagents),
            });
        }
        let vacancies = MEMBERS.saturating_sub(members(room).count());
        for (index, recruit) in cfg.recruits.iter().enumerate() {
            let (prefix, provider) = if recruit.handoff {
                ("handoff", Harness::Claude)
            } else {
                ("new", self.provider_of(&recruit.profile)?)
            };
            roster.push(Recipient {
                alias: format!("{prefix}-{}", index + 1),
                provider: provider.name().into(),
                account: recruit.profile.to_string(),
                available: recruit.handoff || vacancies > 0,
                subagents: (provider == Harness::Codex).then_some(recruit.settings.subagents),
            });
        }
        // Tools are fixed at native thread creation. A thread first prompted
        // without the tool can only request the explicit structured schema.
        let first = room.iter().find(|p| {
            p.deliveries
                .iter()
                .any(|d| d.session == lead && matches!(d.state, ChatState::Dispatched { .. }))
        });
        let structured = first.is_some_and(|p| !initiated(p, lead));
        let remaining = POSTS.saturating_sub(room.len() + reserved(&self.chats, lead, room));
        // All automated workers share one review. Each manual handoff
        // may need its own return. Check the exact mix again at dispatch.
        let free = if cfg.recruits.iter().all(|r| r.handoff) {
            remaining / 2
        } else {
            remaining.saturating_sub(1)
        };
        if free == 0 {
            roster.clear()
        }
        Ok(Role::Lead {
            source: origin.offset,
            roster,
            vacancies,
            structured,
            limit: usize::from(cfg.limit).min(free.max(1)),
        })
    }

    pub(crate) fn team_turn(
        &self,
        session: SessionRef,
        task: TaskRef,
    ) -> Result<Option<TeamTurn>, Fault> {
        let Some((&lead, offset)) = self.chats.rooms.iter().find_map(|(lead, room)| {
            room.iter()
                .find(|p| {
                    p.deliveries
                        .iter()
                        .any(|d| d.session == session && d.state == ChatState::Dispatched { task })
                })
                .map(|p| (lead, p.offset))
        }) else {
            return Ok(None);
        };
        Ok(self
            .team_turn_at(lead, offset, session)?
            .map(|(_, team)| team))
    }

    // Dispatch and replay must use the same immutable source preferences,
    // including the recruit defaults for workers first added by this turn.
    pub(in crate::projection) fn team_turn_at(
        &self,
        lead: SessionRef,
        offset: u16,
        session: SessionRef,
    ) -> Result<Option<(Harness, TeamTurn)>, Fault> {
        let room = self.chats.rooms.get(&lead).ok_or_else(invalid)?;
        let post = room.get(usize::from(offset)).ok_or_else(invalid)?;
        let Some(step) = &post.step else {
            return Ok(None);
        };
        let profile = self.member_profile(session)?;
        let Some(provider @ (Harness::Codex | Harness::Antigravity)) =
            self.bindings.get(&profile).map(|b| b.provider)
        else {
            return Ok(None);
        };
        let mut handoff = None;
        let source = match step {
            TeamStep::User { .. } => post.offset,
            TeamStep::Assignment { source } | TeamStep::Review { source } => *source,
            TeamStep::Report { assignment } => match &room[usize::from(*assignment)].step {
                Some(TeamStep::Handoff { source, profile }) => {
                    handoff = Some((*assignment, profile.to_string()));
                    *source
                }
                _ => return Err(invalid()),
            },
            TeamStep::Handoff { .. } => return Err(invalid()),
        };
        let origin = &room[usize::from(source)];
        let cfg = config(origin).ok_or_else(invalid)?;
        let index = members(room)
            .position(|s| s == session)
            .ok_or_else(invalid)?;
        let preferences = cfg
            .members
            .get(index)
            .or_else(|| grant(cfg, &profile, false).map(|r| &r.settings))
            .ok_or_else(invalid)?
            .clone();
        let role = if session != lead || provider == Harness::Antigravity {
            Role::Worker
        } else if matches!(step, TeamStep::Review { .. } | TeamStep::Report { .. }) {
            Role::Review { source, handoff }
        } else if !initiated(post, lead) {
            Role::Guide
        } else {
            self.roster(lead, room, origin, cfg)?
        };
        Ok(Some((provider, TeamTurn { preferences, role })))
    }

    /// Map a validated alias back through the source grant. Concurrent joins
    /// cannot change an index or authorize a new account for an active turn.
    pub(crate) fn team_batch(
        &self,
        lead: SessionRef,
        task: TaskRef,
        jobs: &[superquinch_harness::Assignment],
    ) -> Result<(u16, Vec<Call>), Fault> {
        let room = self.chats.rooms.get(&lead).ok_or_else(invalid)?;
        let origin = room
            .iter()
            .find(|p| {
                p.deliveries
                    .iter()
                    .any(|d| d.session == lead && d.state == ChatState::Dispatched { task })
            })
            .ok_or_else(invalid)?;
        let cfg = config(origin).ok_or_else(invalid)?;
        let handoffs = jobs
            .iter()
            .filter(|job| job.target.starts_with("handoff-"))
            .count();
        let returns = handoffs + usize::from(handoffs < jobs.len());
        if !initiated(origin, lead)
            || !self.roster(lead, room, origin, cfg)?.accepts(jobs)
            || room.len() + jobs.len() + returns + reserved(&self.chats, lead, room) > POSTS
        {
            return Err(invalid());
        }
        let source = origin.offset;
        let mut batch = Vec::with_capacity(jobs.len());
        for job in jobs {
            let (kind, id) = job.target.split_once('-').ok_or_else(invalid)?;
            let index = id
                .parse::<usize>()
                .ok()
                .filter(|&i| i > 0)
                .ok_or_else(invalid)?;
            let mut step = TeamStep::Assignment { source };
            let targets = match kind {
                "worker" => vec![ChatTarget::Member {
                    session: members(room).nth(index).ok_or_else(invalid)?,
                }],
                "new" | "handoff" => {
                    let recruit = cfg.recruits.get(index - 1).ok_or_else(invalid)?;
                    let profile = recruit.profile.clone();
                    if recruit.handoff {
                        step = TeamStep::Handoff { source, profile };
                        Vec::new()
                    } else {
                        vec![ChatTarget::Spawn { profile }]
                    }
                }
                _ => return Err(invalid()),
            };
            batch.push(Call::ChatPost {
                key: RequestKey::generate(),
                lead: Some(lead),
                targets,
                title: None,
                scope: None,
                text: Some(Text::new(&job.task).map_err(|_| invalid())?),
                step: Some(step),
            });
        }
        Ok((source, batch))
    }
}

impl Projection {
    pub(crate) fn await_reports(&mut self, lead: SessionRef, source: u16) {
        self.chats.rounds.insert((lead, source));
    }

    /// Check the live queue first. Persisted Unsent by itself proves no
    /// delivery, and this set of running batches is empty after restart.
    pub(crate) fn take_reports(&mut self) -> Option<super::super::Reports> {
        if self.chats.rounds.is_empty() {
            return None;
        }
        let running: BTreeSet<_> = self
            .pending()
            .filter_map(|call| match call {
                Call::Execute { task, .. } => Some(task),
                _ => None,
            })
            .collect();
        'batch: for &(lead, source) in &self.chats.rounds {
            // Preserve a ready batch while the lead's queue drains.
            if self
                .chats
                .queue
                .iter()
                .filter(|q| q.session == lead)
                .count()
                >= QUEUE
            {
                continue;
            }
            let room = &self.chats.rooms[&lead];
            let mut workers = Vec::new();
            let mut manual = 0;
            for post in room {
                match post.step {
                    Some(TeamStep::Assignment { source: id }) if id == source => {
                        let d = &post.deliveries[0];
                        if self.chats.queue.contains(&Pending {
                            lead,
                            offset: post.offset,
                            session: d.session,
                        }) {
                            continue 'batch;
                        }
                        let task = match d.state {
                            ChatState::Dispatched { task } if running.contains(&task) => {
                                continue 'batch;
                            }
                            ChatState::Dispatched { task } => Some(task),
                            _ => None,
                        };
                        let index = members(room).position(|s| s == d.session)?;
                        workers.push((index, task));
                    }
                    Some(TeamStep::Handoff { source: id, .. }) if id == source => manual += 1,
                    _ => (),
                }
            }
            self.chats.rounds.remove(&(lead, source));
            return Some(super::super::Reports {
                lead,
                source,
                workers,
                manual,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effort_names_are_model_specific_bounded_labels() {
        let mut prefs = Preferences {
            effort: Some("ultra".into()),
            subagent_effort: Some("low".into()),
            ..Default::default()
        };
        assert!(valid_preferences(&prefs, Harness::Codex));
        assert!(!valid_preferences(&prefs, Harness::Claude));
        assert!(!valid_preferences(&prefs, Harness::Antigravity));
        prefs.effort = Some("low --other".into());
        assert!(!valid_preferences(&prefs, Harness::Codex));
        prefs.effort = Some("l".repeat(97));
        assert!(!valid_preferences(&prefs, Harness::Codex));
    }

    #[test]
    fn a_full_lead_queue_preserves_review_capacity_and_pending_manual_returns() {
        let mut state = Projection::default();
        let lead = SessionRef::generate();
        let worker = SessionRef::generate();
        let mut room = vec![ChatPost {
            offset: 0,
            title: None,
            text: None,
            created_ms: 0,
            step: None,
            deliveries: vec![ChatDelivery {
                session: lead,
                spawned: true,
                state: ChatState::Added,
            }],
        }];
        room.push(ChatPost {
            offset: 1,
            title: None,
            text: Some(Text::new("Check").unwrap()),
            created_ms: 1,
            step: Some(TeamStep::Assignment { source: 0 }),
            deliveries: vec![ChatDelivery {
                session: worker,
                spawned: true,
                state: ChatState::Withdrawn,
            }],
        });
        room.push(ChatPost {
            offset: 2,
            title: None,
            text: Some(Text::new("Review").unwrap()),
            created_ms: 2,
            step: Some(TeamStep::Handoff {
                source: 0,
                profile: ProfileId::new("personal").unwrap(),
            }),
            deliveries: vec![],
        });
        state.chats.rooms.insert(lead, room);
        state.await_reports(lead, 0);
        for offset in 3..(3 + QUEUE as u16) {
            state.chats.queue.push_back(Pending {
                lead,
                offset,
                session: lead,
            });
        }
        assert!(state.take_reports().is_none());
        assert_eq!(reserved(&state.chats, lead, &state.chats.rooms[&lead]), 2);
        state.chats.queue.pop_front();
        let batch = state.take_reports().unwrap();
        assert_eq!(batch.workers, vec![(1, None)]);
        assert_eq!(batch.manual, 1);
        assert_eq!(reserved(&state.chats, lead, &state.chats.rooms[&lead]), 1);
        assert!(state.take_reports().is_none());
    }

    #[test]
    fn a_reopened_handoff_never_uses_the_last_automatic_review_slot() {
        let lead = SessionRef::generate();
        let mut state = Catalog::default();
        state.rounds.insert((lead, 0));
        let user = ChatPost {
            offset: 0,
            created_ms: 0,
            step: None,
            text: None,
            title: None,
            deliveries: vec![],
        };
        let mut posts = vec![user.clone(); POSTS - 2];
        posts[1].step = Some(TeamStep::Handoff {
            source: 0,
            profile: ProfileId::new("manual").unwrap(),
        });
        let mut report = user.clone();
        report.step = Some(TeamStep::Report { assignment: 1 });
        report.offset = posts.len() as u16;
        report.deliveries.push(ChatDelivery {
            session: lead,
            spawned: false,
            state: ChatState::Unsent,
        });
        let pending = Pending {
            lead,
            offset: report.offset,
            session: lead,
        };
        posts.push(user.clone());
        assert!(!fits(&state, lead, &posts));
        posts.pop();
        posts.push(report.clone());
        state.queue.push_back(pending);
        assert!(fits(&state, lead, &posts));
        state.queue.clear();
        posts.push(report);
        assert!(!fits(&state, lead, &posts));
        state.rounds.clear();
        posts.last_mut().unwrap().step = Some(TeamStep::Review { source: 0 });
        assert!(fits(&state, lead, &posts));
    }
}
