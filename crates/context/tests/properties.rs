#![cfg(test)]
#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use proptest::prelude::*;
use superquinch_context::{Budget, Candidate, Kind, Packet, compact, pack, terms};
use superquinch_core::{Text, sensitive};

fn facts(items: &[(u8, u8, u32)]) -> Vec<Candidate> {
    items
        .iter()
        .enumerate()
        .map(|(index, &(kind, text, stamp))| {
            let kind = [
                Kind::Contract,
                Kind::Decision,
                Kind::Preference,
                Kind::Question,
            ][usize::from(kind)];
            Candidate {
                id: format!("fact-{index}"),
                source: format!("revision-{stamp}"),
                created_at: u64::from(stamp),
                body: Text::new(format!("fact number {text} ✳")).unwrap(),
                kind,
            }
        })
        .collect()
}

fn exact_subset(packet: &Packet, candidates: &[Candidate], room: usize) {
    assert!(packet.text.len() <= room.min(4096));
    assert_eq!(packet.text.len(), packet.estimated_tokens as usize);
    assert_eq!(packet.omitted, packet.duplicates + packet.over_budget);
    assert_eq!(packet.ids.len() + packet.omitted, candidates.len());
    assert_eq!(packet.ids.is_empty(), packet.text.is_empty());
    let mut used = BTreeSet::new();
    let rows: Vec<_> = packet.text.lines().skip(1).collect();
    assert_eq!(packet.ids.len(), rows.len());
    for (line, id) in rows.iter().zip(&packet.ids) {
        let decoded: Candidate = serde_json::from_str(line).unwrap();
        assert_eq!(id, &decoded.id);
        assert!(candidates.contains(&decoded));
        assert!(used.insert((decoded.kind, decoded.body.as_str().to_owned())));
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x514e4358),
        ..ProptestConfig::default()
    })]

    #[test]
    fn arbitrary_unicode_is_either_excluded_or_preserved_exactly(
        chars in prop::collection::vec(any::<char>(), 1..=128),
        room in 1usize..=1024
    ) {
        let mut input = facts(&[(0, 0, 1)]);
        let body = format!("fact {}", chars.iter().collect::<String>());
        prop_assume!(!sensitive(&body));
        input[0].body = Text::new(body).unwrap();
        let packet = compact(input.clone(), room).unwrap();
        exact_subset(&packet, &input, room);
        let all = compact(input.clone(), 4096).unwrap();
        exact_subset(&all, &input, 4096);
        prop_assert_eq!(all.ids.len(), 1);
        prop_assert_eq!(packet.ids.is_empty(), all.text.len() > room);
    }

    #[test]
    fn input_order_does_not_change_dedup_provenance_or_the_budget(
        items in prop::collection::vec((0u8..4, 0u8..6, any::<u32>()), 1..=16),
        room in 1u32..=4096
    ) {
        let mut input = facts(&items);
        let budget = Budget { window: room + 2560, ..Budget::default() };
        let query = terms("fact 1").unwrap();
        let ranked = pack(input.clone(), &query, budget).unwrap();
        let summary = compact(input.clone(), room as usize).unwrap();
        exact_subset(&ranked, &input, room as usize);
        exact_subset(&summary, &input, room as usize);
        input.reverse();
        prop_assert_eq!(pack(input.clone(), &query, budget).unwrap(), ranked);
        prop_assert_eq!(compact(input, room as usize).unwrap(), summary);
    }

    #[test]
    fn reservation_arithmetic_is_checked_even_at_u32_boundaries(
        window in any::<u32>(), policy in any::<u32>(), objective in any::<u32>(),
        tools in any::<u32>(), response in any::<u32>()
    ) {
        let reserves: u64 = [policy, objective, tools, response].into_iter().map(u64::from).sum();
        let budget = Budget { window, policy, objective, tools, response };
        let result = pack(Vec::new(), &[], budget);
        prop_assert_eq!(result.is_ok(), window != 0 && reserves <= u64::from(window));
    }
}
