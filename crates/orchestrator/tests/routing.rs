#![cfg(test)]
#![forbid(unsafe_code)]

use proptest::prelude::*;
use serde_json::json;
use superquinch_core::{
    MessageDelivery, MessageId, ProfileId, ProviderError, SessionId, SessionState, Text, TurnResult,
};
use superquinch_orchestrator::{
    Coordinator, Error, EventKind, Eviction, EvictionReason, INBOX_LIMIT, MAX_BROADCAST,
    MAX_GRANTS, TaskOutcome,
};

fn text(value: &str) -> Text {
    Text::new(value).unwrap()
}

fn tree() -> (Coordinator, [SessionId; 4]) {
    let mut model = Coordinator::default();
    let local = ProfileId::new("local").unwrap();
    let org = ProfileId::new("org").unwrap();
    for profile in [local.clone(), org.clone()] {
        model.register(profile, MessageDelivery::NextTurn).unwrap();
    }
    let sender = model.create(local.clone(), None).unwrap();
    let child = model.create(local.clone(), Some(sender)).unwrap();
    let peer = model.create(local, None).unwrap();
    let foreign = model.create(org, None).unwrap();
    model.take_events();
    (model, [sender, child, peer, foreign])
}

fn result(through: Option<MessageId>) -> Result<TurnResult, ProviderError> {
    Ok(TurnResult {
        output: text("ok"),
        acknowledged_through: through,
    })
}

fn restored(model: &Coordinator) -> Coordinator {
    serde_json::from_slice(&serde_json::to_vec(model).unwrap()).unwrap()
}

#[test]
fn grants_are_directional_profile_exact_and_never_override_family_or_capabilities() {
    let (mut c, [from, child, peer, foreign]) = tree();
    for (to, cross) in [
        (from, false),
        (child, false),
        (peer, true),
        (foreign, false),
    ] {
        assert_eq!(c.grant(from, to, cross, 5, 10), Err(Error::AccessDenied));
    }
    assert_eq!(c.grant(from, peer, false, 5, 5), Err(Error::AccessDenied));
    assert_eq!(c.revoke(from, child, 5), Err(Error::AccessDenied));
    assert!(c.grants().is_empty());
    let unavailable = ProfileId::new("unsupported").unwrap();
    c.register(unavailable.clone(), MessageDelivery::Unsupported)
        .unwrap();
    let blocked = c.create(unavailable, None).unwrap();
    assert_eq!(
        c.grant(from, blocked, true, 5, 10),
        Err(Error::UnsupportedMessages)
    );
    for (to, cross) in [(peer, false), (foreign, true)] {
        c.grant(from, to, cross, 5, 10).unwrap();
        c.authorize(from, to, 9).unwrap();
        assert_eq!(c.authorize(to, from, 9), Err(Error::AccessDenied));
        assert_eq!(c.authorize(from, to, 10), Err(Error::AccessDenied));
        assert_eq!(c.send(from, to, text("untimed")), Err(Error::AccessDenied));
    }
    let mut c = restored(&c);
    let copies = c
        .broadcast(from, &[foreign, child, peer], text("contract"), 9, 12)
        .unwrap();
    assert_eq!(
        copies.iter().copied().map(u32::from).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(c.next_expiry(), Some(10));
    assert_eq!(
        c.grant(from, peer, false, 10, 15).unwrap(),
        [
            Eviction {
                message: copies[2],
                reason: EvictionReason::Expired
            },
            Eviction {
                message: copies[0],
                reason: EvictionReason::Expired
            }
        ]
    );
    assert_eq!(c.grants().len(), 1);
    assert_eq!(c.next_expiry(), Some(12));
    assert_eq!(
        c.queued_routes().collect::<Vec<_>>(),
        [(copies[1], from, child)]
    );
    assert_eq!(c.expire(12).len(), 1);
    assert_eq!(c.next_expiry(), Some(15));
    assert!(c.expire(15).is_empty());
    assert_eq!(c.next_expiry(), None);
    assert!(c.grants().is_empty());
}

#[test]
fn broadcast_rejection_never_reaps_or_commits_partial_copies() {
    let (mut c, [from, child, peer, foreign]) = tree();
    c.grant(from, peer, false, 1, 40).unwrap();
    c.broadcast(from, &[child], text("expired"), 1, 2).unwrap();
    for _ in 0..INBOX_LIMIT {
        c.broadcast(from, &[peer], text("queued"), 1, 3).unwrap();
    }
    c.take_events();
    let before = serde_json::to_value(&c).unwrap();
    for recipients in [
        vec![],
        vec![child; MAX_BROADCAST + 1],
        vec![child, child],
        vec![child, foreign],
        vec![child, peer],
    ] {
        assert!(
            c.broadcast(from, &recipients, text("all or none"), 2, 40)
                .is_err()
        );
        assert_eq!(serde_json::to_value(&c).unwrap(), before);
        assert!(c.take_events().is_empty());
    }
    assert_eq!(
        c.broadcast(from, &[child, peer], text("now fits"), 3, 4)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(c.queued_routes().count(), 2);
    let mut snapshot = serde_json::to_value(&c).unwrap();
    snapshot["messages_issued"] = json!(1023);
    let mut exhausted: Coordinator = serde_json::from_value(snapshot.clone()).unwrap();
    assert_eq!(
        exhausted.broadcast(from, &[child, peer], text("two"), 3, 5),
        Err(Error::Limit("messages"))
    );
    assert_eq!(serde_json::to_value(&exhausted).unwrap(), snapshot);
}

#[test]
fn revoke_expire_and_regrant_preserve_offers_but_never_resurrect_unaccepted_input() {
    let (mut c, [from, _, _, to]) = tree();
    c.grant(from, to, true, 1, 50).unwrap();
    let first = c.broadcast(from, &[to], text("expires"), 1, 2).unwrap()[0];
    let second = c.broadcast(from, &[to], text("revoked"), 1, 6).unwrap()[0];
    let task = c.assign(to, text("read")).unwrap();
    c.begin_at(to, task, 1).unwrap();
    let late = c.broadcast(from, &[to], text("not offered"), 1, 9).unwrap()[0];
    assert_eq!(c.lease(first), Some(task));
    assert_eq!(c.lease(second), Some(task));
    assert_eq!(c.lease(late), None);
    assert!(c.expire(2).is_empty());
    assert_eq!(c.next_expiry(), Some(6));
    assert_eq!(
        c.revoke(from, to, 3).unwrap(),
        [Eviction {
            message: late,
            reason: EvictionReason::Revoked
        }]
    );
    assert_eq!(c.next_expiry(), None);
    assert_eq!(c.queued_routes().count(), 2);
    let mut c = restored(&c);
    c.grant(from, to, true, 4, 40).unwrap();
    let fresh = c
        .broadcast(from, &[to], text("allowed again"), 4, 19)
        .unwrap()[0];
    c.resolve(to, task, result(Some(first))).unwrap();
    let events = c.take_events();
    assert!(events.contains(&EventKind::MessageAcknowledged {
        message: first,
        task
    }));
    assert!(events.contains(&EventKind::MessageEvicted {
        message: second,
        reason: EvictionReason::Revoked
    }));
    assert_eq!(c.lease(first), None);
    assert_eq!(c.queued_routes().collect::<Vec<_>>(), [(fresh, from, to)]);
    let next = c.assign(to, text("fresh only")).unwrap();
    let turn = c.begin_at(to, next, 5).unwrap();
    assert_eq!(turn.inbox.len(), 1);
    assert_eq!(turn.inbox[0].id, fresh);
}

#[test]
fn two_running_peers_exchange_late_messages_in_either_completion_order() {
    for first in [0, 1] {
        let (mut c, [a, _, _, b]) = tree();
        let peers = [a, b];
        c.grant(a, b, true, 1, 40).unwrap();
        c.grant(b, a, true, 1, 40).unwrap();
        let turns = peers.map(|session| {
            let task = c.assign(session, text("working")).unwrap();
            c.begin_at(session, task, 2).unwrap()
        });
        let forward = c.broadcast(a, &[b], text("from a"), 3, 20).unwrap()[0];
        let reverse = c.broadcast(b, &[a], text("from b"), 3, 20).unwrap()[0];
        let mut c = restored(&c);
        c.finish_external(&turns[first], false).unwrap();
        c.finish_external(&turns[1 - first], true).unwrap();
        assert_eq!(
            c.queued_routes().collect::<Vec<_>>(),
            [(reverse, b, a), (forward, a, b)]
        );
        for (recipient, expected) in [(a, reverse), (b, forward)] {
            let task = c.assign(recipient, text("next")).unwrap();
            let next = c.begin_at(recipient, task, 4).unwrap();
            assert_eq!(next.inbox.len(), 1);
            assert_eq!(next.inbox[0].id, expected);
            c.resolve(recipient, task, result(Some(expected))).unwrap();
        }
        assert_eq!(c.queued_routes().count(), 0);
    }
}

#[test]
fn late_message_cannot_be_receipted_even_by_a_restored_empty_offer() {
    let (mut c, [from, child, ..]) = tree();
    let task = c.assign(child, text("empty")).unwrap();
    assert!(c.begin_at(child, task, 1).unwrap().inbox.is_empty());
    let late = c.send(from, child, text("later")).unwrap();
    let mut c = restored(&c);
    assert_eq!(
        c.resolve(child, task, result(Some(late))).unwrap_err(),
        Error::Provider {
            session: child,
            source: ProviderError::InvalidResponse
        }
    );
    assert_eq!(c.sessions()[1].state, SessionState::Failed);
    let events = c.take_events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, EventKind::MessageAcknowledged { .. }))
    );
    assert!(events.contains(&EventKind::MessageUnconfirmed { message: late }));
}

#[test]
fn external_completion_and_interruption_remove_only_the_exact_leased_prefix() {
    for interrupted in [false, true] {
        let (mut c, [from, child, ..]) = tree();
        let first = c.send(from, child, text("leased")).unwrap();
        let task = c.assign(child, text("read")).unwrap();
        let mut turn = c.begin_at(child, task, 1).unwrap();
        let late = c.send(from, child, text("next")).unwrap();
        let mut c = restored(&c);
        let original = turn.inbox.pop().unwrap();
        assert_eq!(
            c.finish_external(&turn, interrupted),
            Err(Error::NotAssigned(child))
        );
        turn.inbox.push(original);
        turn.inbox[0].body = text("forged");
        assert_eq!(
            c.finish_external(&turn, interrupted),
            Err(Error::NotAssigned(child))
        );
        turn.inbox[0].body = text("leased");
        c.finish_external(&turn, interrupted).unwrap();
        assert_eq!(
            c.finish_external(&turn, interrupted),
            Err(Error::NotAssigned(child))
        );
        assert_eq!(c.queued_routes().collect::<Vec<_>>(), [(late, from, child)]);
        let events = c.take_events();
        assert!(events.contains(&EventKind::MessageUnconfirmed { message: first }));
        assert!(!events.contains(&EventKind::MessageUnconfirmed { message: late }));
    }
}

#[test]
fn only_a_current_unstarted_reservation_can_be_released_for_new_work() {
    let (mut c, [from, child, ..]) = tree();
    let pending = c.send(from, child, text("safe to retry")).unwrap();
    let stale = c.broadcast(from, &[child], text("expired"), 1, 2).unwrap()[0];
    let task = c.assign(child, text("work")).unwrap();
    assert_eq!(
        c.release_unstarted(child, task, 1),
        Err(Error::NotAssigned(child))
    );
    c.begin_at(child, task, 1).unwrap();
    c.release_unstarted(child, task, 2).unwrap();
    assert_eq!(c.sessions()[1].state, SessionState::Idle);
    assert_eq!(c.next_expiry(), None);
    assert_eq!(c.lease(pending), None);
    let events = c.take_events();
    assert!(events.contains(&EventKind::TaskFinished {
        session: child,
        task,
        outcome: TaskOutcome::Failed
    }));
    assert!(events.contains(&EventKind::MessageEvicted {
        message: stale,
        reason: EvictionReason::Expired
    }));
    let retry = c.assign(child, text("new attempt")).unwrap();
    assert_ne!(retry, task);
    let turn = c.begin_at(child, retry, 3).unwrap();
    assert_eq!(turn.inbox.len(), 1);
    assert_eq!(turn.inbox[0].id, pending);
    assert_eq!(
        c.release_unstarted(child, task, 3),
        Err(Error::NotAssigned(child))
    );
    c.disconnect(child, retry).unwrap();
    assert_eq!(
        c.release_unstarted(child, retry, 3),
        Err(Error::NotAssigned(child))
    );
    assert!(matches!(
        c.assign(child, text("forbidden")),
        Err(Error::Transition(_))
    ));
}

#[test]
fn withdrawal_targets_one_unleased_copy_without_dropping_its_route_or_siblings() {
    let (mut c, [from, child, peer, ..]) = tree();
    c.grant(from, peer, false, 1, 80).unwrap();
    let untimed = c.send(from, child, text("local input")).unwrap();
    assert_eq!(c.queued_expiry(untimed), None);
    let copies = c
        .broadcast(from, &[peer, child], text("forwarded"), 1, 25)
        .unwrap();
    let task = c.assign(peer, text("work")).unwrap();
    c.begin_at(peer, task, 2).unwrap();
    let late = c
        .broadcast(from, &[peer], text("withdraw only this"), 3, 10)
        .unwrap()[0];
    let mut c = restored(&c);
    assert_eq!(c.queued_expiry(copies[0]), Some(25));
    assert_eq!(c.next_expiry(), Some(10));
    assert_eq!(c.withdraw(copies[0]), Err(Error::InFlight));
    c.withdraw(late).unwrap();
    assert_eq!(c.withdraw(late), Err(Error::AccessDenied));
    assert_eq!(c.next_expiry(), Some(25));
    assert_eq!(c.queued_expiry(late), None);
    assert_eq!(
        c.take_events(),
        [EventKind::MessageEvicted {
            message: late,
            reason: EvictionReason::Revoked
        }]
    );
    c.release_unstarted(peer, task, 4).unwrap();
    c.withdraw(copies[0]).unwrap();
    assert_eq!(c.queued_expiry(copies[1]), Some(25));
    assert_eq!(
        c.queued_routes().map(|(id, _, _)| id).collect::<Vec<_>>(),
        [untimed, copies[1]]
    );
    restored(&c).authorize(from, peer, 5).unwrap();
}

#[test]
fn checkpoint_rejects_forged_grants_leases_and_delivery_windows() {
    let (mut c, [from, _, peer, foreign]) = tree();
    c.grant(from, foreign, true, 1, 40).unwrap();
    c.broadcast(from, &[foreign], text("handoff"), 1, 20)
        .unwrap();
    let task = c.assign(foreign, text("review")).unwrap();
    c.begin_at(foreign, task, 1).unwrap();
    c.broadcast(from, &[foreign], text("late"), 1, 20).unwrap();
    let snapshot = serde_json::to_value(&c).unwrap();
    let grant = &snapshot["routing"]["grants"][0];
    for (path, replacement) in [
        ("/routing/grants", json!([])),
        ("/routing/grants", json!([grant, grant])),
        ("/routing/grants/0/from", json!(peer)),
        ("/routing/grants/0/to", json!(from)),
        ("/routing/grants/0/cross_profile", json!(false)),
        ("/routing/grants/0/expires_at", json!(0)),
        ("/routing/leases", json!({})),
        ("/routing/leases/4/task", json!(2)),
        ("/routing/leases/4/offered", json!([2])),
        ("/routing/leases/4/offered", json!([1, 1])),
        ("/routing/windows", json!({})),
        ("/routing/windows/1/expires_at", json!(0)),
        ("/routing/windows/2/invalidated", json!("revoked")),
    ] {
        let mut bad = snapshot.clone();
        *bad.pointer_mut(path).unwrap() = replacement;
        assert!(
            serde_json::from_value::<Coordinator>(bad).is_err(),
            "{path}"
        );
    }
    let mut bad = snapshot.clone();
    bad["routing"]["windows"]["3"] = snapshot["routing"]["windows"]["2"].clone();
    assert!(serde_json::from_value::<Coordinator>(bad).is_err());
    let mut downgraded = snapshot;
    downgraded.as_object_mut().unwrap().remove("routing");
    assert!(serde_json::from_value::<Coordinator>(downgraded).is_err());
}

#[test]
fn legacy_checkpoint_reconstructs_a_running_family_offer_without_replaying_it() {
    let (mut c, [from, child, ..]) = tree();
    let message = c.send(from, child, text("phase three")).unwrap();
    let task = c.assign(child, text("read")).unwrap();
    c.begin_at(child, task, 1).unwrap();
    let mut legacy = serde_json::to_value(&c).unwrap();
    legacy.as_object_mut().unwrap().remove("routing");
    let mut loaded: Coordinator = serde_json::from_value(legacy).unwrap();
    assert_eq!(loaded.lease(message), Some(task));
    assert_eq!(loaded.next_expiry(), None);
    loaded.disconnect(child, task).unwrap();
    assert!(
        loaded
            .take_events()
            .contains(&EventKind::MessageUnconfirmed { message })
    );
    assert_eq!(restored(&loaded).queued_routes().count(), 0);
}

#[test]
fn active_grants_are_bounded_and_a_closed_peer_cannot_resume_a_route() {
    let (mut c, [from, _, peer, ..]) = tree();
    let profile = ProfileId::new("local").unwrap();
    let mut sessions = vec![from, peer];
    for _ in 0..10 {
        sessions.push(c.create(profile.clone(), None).unwrap());
    }
    let pairs: Vec<_> = sessions
        .iter()
        .flat_map(|&a| {
            sessions
                .iter()
                .filter(move |&&b| b != a)
                .map(move |&b| (a, b))
        })
        .collect();
    for &(a, b) in &pairs[..MAX_GRANTS] {
        c.grant(a, b, false, 0, 100).unwrap();
    }
    let (a, b) = pairs[MAX_GRANTS];
    assert_eq!(
        c.grant(a, b, false, 0, 100),
        Err(Error::Limit("peer grants"))
    );
    c.grant(from, peer, false, 1, 50).unwrap();
    assert_eq!(c.grants().len(), MAX_GRANTS);
    let copy = c.broadcast(from, &[peer], text("queued"), 1, 20).unwrap()[0];
    c.cancel(from).unwrap();
    assert!(c.take_events().contains(&EventKind::MessageEvicted {
        message: copy,
        reason: EvictionReason::Revoked
    }));
    assert!(c.grants().iter().all(|g| g.from != from && g.to != from));
    assert_eq!(
        restored(&c).authorize(from, peer, 2),
        Err(Error::Closed(from))
    );
    c.grant(a, b, false, 2, 5).unwrap();
}

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x514E_4342),
        ..ProptestConfig::default()
    })]

    #[test]
    fn broadcast_authorizes_every_distinct_copy_or_changes_nothing(
        allow_peer in any::<bool>(), allow_foreign in any::<bool>(),
        at in 0..8u64, recipients in prop::collection::vec(0..4usize, 0..7)
    ) {
        let (mut c, ids @ [from, _, peer, foreign]) = tree();
        if allow_peer { c.grant(from, peer, false, 0, 4).unwrap(); }
        if allow_foreign { c.grant(from, foreign, true, 0, 6).unwrap(); }
        let before = serde_json::to_value(&c).unwrap();
        let targets: Vec<_> = recipients.iter().map(|&index| ids[index]).collect();
        let valid = !targets.is_empty() && recipients.iter().enumerate().all(|(n, &index)| {
            !recipients[..n].contains(&index) && match index {
                1 => true,
                2 => allow_peer && at < 4,
                3 => allow_foreign && at < 6,
                _ => false,
            }
        });
        let sent = c.broadcast(from, &targets, text("scoped"), at, 10);
        prop_assert_eq!(sent.is_ok(), valid);
        if let Ok(copies) = sent {
            prop_assert_eq!(copies.len(), targets.len());
            for (message, to) in copies.into_iter().zip(targets) {
                prop_assert!(c.queued_routes().any(|route| route == (message, from, to)));
            }
            prop_assert_eq!(restored(&c).queued_routes().count(), recipients.len());
        } else {
            prop_assert_eq!(serde_json::to_value(&c).unwrap(), before);
            prop_assert!(c.take_events().is_empty());
        }
    }

    #[test]
    fn interleaved_sends_and_receipts_keep_the_unaccepted_suffix_in_fifo_order(
        offer in 0..=INBOX_LIMIT, late in 0..=INBOX_LIMIT, receipt in 0..=INBOX_LIMIT
    ) {
        let (mut c, [from, child, ..]) = tree();
        let mut all = Vec::new();
        for _ in 0..offer { all.push(c.send(from, child, text("offer")).unwrap()); }
        let task = c.assign(child, text("report")).unwrap();
        c.begin_at(child, task, 0).unwrap();
        for _ in 0..late {
            let next = c.send(from, child, text("late"));
            if all.len() == INBOX_LIMIT {
                prop_assert_eq!(next, Err(Error::InboxFull));
            } else {
                let id = next.unwrap();
                prop_assert_eq!(c.lease(id), None);
                all.push(id);
            }
        }
        let mut c = restored(&c);
        let accepted = receipt.min(offer);
        let through = accepted.checked_sub(1).map(|i| all[i]);
        c.resolve(child, task, result(through)).unwrap();
        let remaining: Vec<_> = c.queued_routes().map(|(m, _, _)| m).collect();
        prop_assert_eq!(&remaining, &all[accepted..]);
        prop_assert!(all.iter().all(|&id| c.lease(id).is_none()));
    }
}
