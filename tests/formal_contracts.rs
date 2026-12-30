//! Independent bounded refinement witnesses for formal/SPEC.md. NOT deductive proofs.
use scene_stream::policy::{Density, Generation, Policy, Strategy};
use scene_stream::{Change, Node, Read, Scene};
use std::collections::BTreeMap;

fn node(id: u64, parent: Option<u64>, flags: u32) -> Node {
    Node {
        id,
        parent,
        role: 1,
        bounds: [0; 4],
        flags,
    }
}
fn replay(
    mut state: BTreeMap<u64, Node>,
    events: impl IntoIterator<Item = Change>,
) -> BTreeMap<u64, Node> {
    for e in events {
        match e {
            Change::Upsert(n) => {
                state.insert(n.id, n);
            }
            Change::Remove(id) => {
                state.remove(&id);
            }
        }
    }
    state
}
#[test]
fn fs01_fs02_all_small_journal_histories() {
    // 5 operations, depth 5; 3125 histories for each of three capacities.
    for capacity in [1, 2, 5] {
        for mut history in 0..3125usize {
            let mut scene = Scene::new(capacity);
            let mut model: BTreeMap<u64, Node> = BTreeMap::new();
            let mut snapshots = vec![(0, BTreeMap::new())];
            for step in 1..=5 {
                let op = history % 5;
                history /= 5;
                let next: BTreeMap<_, _> = match op {
                    0 => BTreeMap::new(),
                    1 => [(1, node(1, None, 0))].into(),
                    2 => [(1, node(1, None, 1))].into(),
                    3 => [(1, node(1, None, 0)), (2, node(2, Some(1), 0))].into(),
                    _ => [(1, node(1, None, 0)), (2, node(2, Some(1), 1))].into(),
                };
                let input: Vec<_> = next.values().copied().collect();
                let old_revision = scene.revision();
                let removed = model.keys().filter(|id| !next.contains_key(id)).count();
                let updated = next
                    .iter()
                    .filter(|(id, n)| model.get(*id) != Some(*n))
                    .count();
                assert_eq!(scene.replace_at(1, &input, step), Ok(removed + updated));
                let q = old_revision + (removed + updated) as u64;
                assert_eq!(scene.revision(), q);
                assert_eq!(
                    scene
                        .nodes()
                        .iter()
                        .map(|(&id, &n)| (id, n))
                        .collect::<BTreeMap<_, _>>(),
                    next
                );
                // Independent expected history: removal order is unspecified; compare suffix ids/replay.
                if q - old_revision <= capacity as u64 {
                    if let Read::Events(events) = scene.since(old_revision) {
                        assert_eq!(replay(model.clone(), events.iter().map(|e| e.change)), next);
                    } else {
                        panic!("retained interval rejected")
                    }
                }
                model = next;
                snapshots.push((q, model.clone()));
                assert_eq!(scene.retained(), capacity.min(q as usize));
                for (cursor, prior) in &snapshots {
                    match scene.since(*cursor) {
                        Read::ResyncRequired => assert!(q - *cursor > capacity as u64),
                        Read::Events(events) => {
                            assert!(q - *cursor <= capacity as u64);
                            assert_eq!(
                                events.iter().map(|e| e.seq).collect::<Vec<_>>(),
                                ((*cursor + 1)..=q).collect::<Vec<_>>()
                            );
                            assert_eq!(
                                replay(prior.clone(), events.iter().map(|e| e.change)),
                                model
                            );
                        }
                    }
                }
                assert_eq!(scene.since(q + 1), Read::ResyncRequired);
            }
        }
    }
}
#[test]
fn fs01_rejected_graph_and_patch_atomic() {
    let mut s = Scene::new(16);
    s.replace(1, &[node(1, None, 0)]).unwrap();
    s.replace(2, &[node(2, Some(1), 0)]).unwrap();
    let before = s.nodes().clone();
    let q = s.revision();
    assert!(s.replace(1, &[node(1, Some(2), 0)]).is_err()); // cross-scope cycle
    assert!(s.replace(1, &[]).is_err()); // dangling foreign child
    assert!(s.replace(1, &[node(2, None, 0)]).is_err()); // scope collision
    assert!(s.patch(2, &[node(2, None, 0)]).is_err()); // reparent patch
    assert_eq!(s.nodes(), &before);
    assert_eq!(s.revision(), q);
    assert_eq!(s.since(q), Read::Events(vec![]));
}
#[test]
fn fs03_fs04_scalar_reference() {
    let p = Policy::default();
    for t in 0..=128u64 {
        for c in 0..=t {
            let d = Density::new(c, t).unwrap();
            assert_eq!(
                d.basis_points() as u64,
                (c * 10000).checked_div(t).unwrap_or(0)
            );
            for previous in [
                Strategy::Idle,
                Strategy::Sparse,
                Strategy::Dense,
                Strategy::Structural,
            ] {
                // independent rational comparison, not implementation basis-point division
                let expected = if c == 0 {
                    Strategy::Idle
                } else if (previous == Strategy::Dense && c * 10 >= t * 3)
                    || (previous != Strategy::Dense && c * 2 >= t)
                {
                    Strategy::Dense
                } else {
                    Strategy::Sparse
                };
                assert_eq!(p.choose(d, previous, false), expected);
                assert_eq!(p.choose(d, previous, true), Strategy::Structural);
            }
        }
    }
    for age in 0..=31000 {
        let rank = [250, 2000, 30000].iter().filter(|&&x| x <= age).count();
        assert_eq!(
            scene_stream::policy::generation(age),
            [
                Generation::Hot,
                Generation::Warm,
                Generation::Cold,
                Generation::Stable
            ][rank]
        );
    }
    for c in [0, 1, u64::MAX / 2, u64::MAX] {
        let d = Density::new(c, u64::MAX).unwrap();
        assert!(d.basis_points() <= 10000);
    }
}
