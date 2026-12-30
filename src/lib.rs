pub mod advice;
#[cfg(all(windows, feature = "windows-mimalloc"))]
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
pub mod assist;
pub(crate) use scene_development_dsl::axes;
pub mod channel;
pub mod command;
pub mod constraints;
pub mod context;
pub mod direct;
pub mod environment;
pub mod explore;
pub mod foreground;
mod free_language;
pub mod generation;
mod incremental;
pub mod intent;
mod isolation;
pub mod judgment;
mod judgment_flow;
pub mod mission;
mod mission_exec;
mod observations;
pub mod runtime;
mod selection;
pub mod semantic;
pub mod speech;
pub mod work;
mod work_graph;
pub mod workspace;

pub mod memory;
pub mod policy;
pub mod profile;
#[cfg(feature = "vision-native")]
pub mod vision;
use policy::{Density, Generation, Policy, Strategy};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

pub type Id = u64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: Id,
    pub parent: Option<Id>,
    pub role: u32,
    pub bounds: [i32; 4],
    pub flags: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Upsert(Node),
    Remove(Id),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub seq: u64,
    pub change: Change,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Read<'a> {
    Events(Vec<&'a Event>),
    ResyncRequired,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    Duplicate,
    MissingParent,
    Cycle,
    ScopeCollision,
    TopologyChanged,
}
pub struct Scene {
    nodes: HashMap<Id, Node>,
    scopes: HashMap<Id, HashSet<Id>>,
    ring: VecDeque<Event>,
    capacity: usize,
    seq: u64,
    changed_at: HashMap<Id, u64>,
    strategies: HashMap<Id, Strategy>,
    clock: Instant,
    last_ms: u64,
    last_density: Option<Density>,
    last_strategy: Strategy,
    scratch: HashSet<Id>,
    changed: Vec<Node>,
    captured: Option<Vec<Event>>,
}
impl Scene {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0);
        Self {
            nodes: HashMap::new(),
            scopes: HashMap::new(),
            ring: VecDeque::with_capacity(capacity),
            capacity,
            seq: 0,
            changed_at: HashMap::new(),
            strategies: HashMap::new(),
            clock: Instant::now(),
            last_ms: 0,
            last_density: None,
            last_strategy: Strategy::Idle,
            scratch: HashSet::new(),
            changed: Vec::new(),
            captured: None,
        }
    }
    /// Opt-in lossless batch capture independent of ring retention (FS-07).
    pub fn enable_capture(&mut self) {
        self.captured.get_or_insert_with(Vec::new);
    }
    pub fn take_captured(&mut self) -> Vec<Event> {
        self.captured
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }
    pub fn revision(&self) -> u64 {
        self.seq
    }
    pub fn nodes(&self) -> &HashMap<Id, Node> {
        &self.nodes
    }
    pub fn retained(&self) -> usize {
        self.ring.len()
    }
    // Allocation-free retained delta iterator; callers must handle a gap explicitly.
    pub(crate) fn events_after(&self, seq: u64) -> Option<impl Iterator<Item = &Event>> {
        if seq > self.seq || self.ring.front().is_some_and(|e| seq < e.seq - 1) {
            return None;
        }
        let offset = self.ring.front().map_or(0, |e| {
            seq.saturating_sub(e.seq)
                .saturating_add(u64::from(seq >= e.seq))
        });
        Some(self.ring.iter().skip(offset as usize))
    }
    pub fn since(&self, seq: u64) -> Read<'_> {
        self.events_after(seq)
            .map_or(Read::ResyncRequired, |events| {
                Read::Events(events.collect())
            })
    }
    pub fn last_density(&self) -> Option<Density> {
        self.last_density
    }
    pub fn last_strategy(&self) -> Strategy {
        self.last_strategy
    }
    pub fn generation_at(&self, id: Id, now_ms: u64) -> Option<Generation> {
        self.changed_at
            .get(&id)
            .map(|t| policy::generation(now_ms.saturating_sub(*t)))
    }
    pub fn elapsed_ms(&self) -> u64 {
        self.clock.elapsed().as_millis().min(u64::MAX as u128) as u64
    }
    fn emit(&mut self, change: Change) {
        match change {
            Change::Upsert(n) => {
                self.changed_at.insert(n.id, self.last_ms);
            }
            Change::Remove(id) => {
                self.changed_at.remove(&id);
            }
        }
        self.seq = self.seq.checked_add(1).expect("sequence exhausted");
        if self.ring.len() == self.capacity {
            self.ring.pop_front();
        }
        let event = Event {
            seq: self.seq,
            change,
        };
        self.ring.push_back(event);
        if let Some(batch) = &mut self.captured {
            batch.push(event);
        }
    }
    // Scope snapshots are authoritative only after complete enumeration;
    // parent may be in the scope or an existing external scope.
    pub fn replace(&mut self, scope: Id, incoming: &[Node]) -> Result<usize, Invalid> {
        self.replace_at(scope, incoming, self.elapsed_ms())
    }
    pub fn replace_at(
        &mut self,
        scope: Id,
        incoming: &[Node],
        now_ms: u64,
    ) -> Result<usize, Invalid> {
        self.last_ms = self.last_ms.max(now_ms);
        self.changed.clear();
        self.scratch.clear();
        let old_count = self.scopes.get(&scope).map_or(0, HashSet::len);
        // Existing topology is already valid. A same-membership/same-parent snapshot
        // needs only membership, uniqueness and property comparison, not cycle walks.
        let mut same = old_count == incoming.len();
        if same {
            let old = self.scopes.get(&scope);
            for n in incoming {
                if !self.scratch.insert(n.id) {
                    return Err(Invalid::Duplicate);
                }
                if !old.is_some_and(|ids| ids.contains(&n.id)) {
                    same = false;
                    break;
                }
                let previous = self.nodes.get(&n.id).expect("scope membership invariant");
                if previous.parent != n.parent {
                    same = false;
                    break;
                }
                if previous != n {
                    self.changed.push(*n);
                }
            }
        }
        if same {
            let count = self.changed.len();
            let density = Density::new(count as u64, old_count as u64).expect("density invariant");
            let prior = self
                .strategies
                .get(&scope)
                .copied()
                .unwrap_or(Strategy::Idle);
            let strategy = Policy::default().choose(density, prior, false);
            self.last_density = Some(density);
            self.last_strategy = strategy;
            // Keep last non-idle strategy for hysteresis.
            if strategy != Strategy::Idle {
                self.strategies.insert(scope, strategy);
            }
            for i in 0..count {
                let n = self.changed[i];
                self.nodes.insert(n.id, n);
                self.emit(Change::Upsert(n));
            }
            return Ok(count);
        }
        let result = self.replace_full_inner(scope, incoming);
        if let Ok(changes) = result {
            // Structural changes bypass density thresholds; exact density is unavailable here.
            self.last_strategy = Strategy::Structural;
            self.last_density = None;
            if incoming.is_empty() {
                self.strategies.remove(&scope);
            } else {
                self.strategies.insert(scope, Strategy::Structural);
            }
            return Ok(changes);
        }
        result
    }
    /// Partial metadata update: membership and parent must match the authoritative graph.
    pub fn patch(&mut self, scope: Id, incoming: &[Node]) -> Result<usize, Invalid> {
        self.patch_at(scope, incoming, self.elapsed_ms())
    }
    pub fn patch_at(
        &mut self,
        scope: Id,
        incoming: &[Node],
        now_ms: u64,
    ) -> Result<usize, Invalid> {
        let old = self.scopes.get(&scope).ok_or(Invalid::TopologyChanged)?;
        let total = old.len();
        self.scratch.clear();
        self.changed.clear();
        for n in incoming {
            if !self.scratch.insert(n.id) {
                return Err(Invalid::Duplicate);
            }
            if !old.contains(&n.id) {
                return Err(Invalid::TopologyChanged);
            }
            let previous = self.nodes.get(&n.id).ok_or(Invalid::TopologyChanged)?;
            if previous.parent != n.parent || previous.role != n.role {
                return Err(Invalid::TopologyChanged);
            }
            if previous != n {
                self.changed.push(*n);
            }
        }
        self.last_ms = self.last_ms.max(now_ms);
        let count = self.changed.len();
        let density = Density::new(count as u64, total as u64).expect("density invariant");
        let prior = self
            .strategies
            .get(&scope)
            .copied()
            .unwrap_or(Strategy::Idle);
        self.last_strategy = Policy::default().choose(density, prior, false);
        self.last_density = Some(density);
        if self.last_strategy != Strategy::Idle {
            self.strategies.insert(scope, self.last_strategy);
        }
        for i in 0..count {
            let n = self.changed[i];
            self.nodes.insert(n.id, n);
            self.emit(Change::Upsert(n));
        }
        Ok(count)
    }
    /// Reference path for controlled benchmarks. Identical graph contract.
    pub fn replace_reference(&mut self, scope: Id, incoming: &[Node]) -> Result<usize, Invalid> {
        self.last_ms = self.last_ms.max(self.elapsed_ms());
        self.replace_full_inner(scope, incoming)
    }
    fn replace_full_inner(&mut self, scope: Id, incoming: &[Node]) -> Result<usize, Invalid> {
        let mut next = HashMap::with_capacity(incoming.len());
        let old = self.scopes.get(&scope);
        for n in incoming {
            if next.insert(n.id, *n).is_some() {
                return Err(Invalid::Duplicate);
            }
            if self.nodes.contains_key(&n.id) && !old.is_some_and(|s| s.contains(&n.id)) {
                return Err(Invalid::ScopeCollision);
            }
        }
        // Validate the proposed graph: every parent exists and all chains terminate.
        // Never mutate state on rejected input.
        for n in incoming {
            let mut cur = n.parent;
            let mut seen = HashSet::from([n.id]);
            while let Some(id) = cur {
                if !seen.insert(id) {
                    return Err(Invalid::Cycle);
                }
                cur = if let Some(parent) = next.get(&id) {
                    parent.parent
                } else if !old.is_some_and(|s| s.contains(&id)) {
                    self.nodes.get(&id).ok_or(Invalid::MissingParent)?.parent
                } else {
                    return Err(Invalid::MissingParent);
                };
            }
        }
        let removed: Vec<_> = old
            .into_iter()
            .flatten()
            .filter(|id| !next.contains_key(id))
            .copied()
            .collect();
        let removed_set: HashSet<_> = removed.iter().copied().collect();
        if !removed_set.is_empty()
            && self.nodes.values().any(|n| {
                !old.is_some_and(|s| s.contains(&n.id))
                    && n.parent.is_some_and(|p| removed_set.contains(&p))
            })
        {
            return Err(Invalid::MissingParent);
        }
        let start = self.seq;
        // Snapshot consumers read only after this atomic owner operation.
        for id in removed {
            self.nodes.remove(&id);
            self.emit(Change::Remove(id));
        }
        for n in incoming {
            if self.nodes.get(&n.id) != Some(n) {
                self.nodes.insert(n.id, *n);
                self.emit(Change::Upsert(*n));
            }
        }
        if next.is_empty() {
            self.scopes.remove(&scope);
        } else {
            self.scopes.insert(scope, next.into_keys().collect());
        }
        Ok((self.seq - start) as usize)
    }
}
#[derive(Debug)]
pub struct ScopeUpdate {
    pub scope: Id,
    pub nodes: Vec<Node>,
    pub partial: bool,
}
/// Adapters emit authoritative snapshots or validated metadata-only patches, not raw handles.
pub trait Adapter {
    type Error;
    fn next_scope(&mut self) -> Result<Option<ScopeUpdate>, Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::*;
    fn n(id: Id, parent: Option<Id>, role: u32) -> Node {
        Node {
            id,
            parent,
            role,
            bounds: [0; 4],
            flags: 0,
        }
    }
    #[test]
    fn patches_preserve_topology_and_lazy_generation() {
        let mut s = Scene::new(8);
        s.replace_at(1, &[n(1, None, 1), n(2, Some(1), 2)], 10)
            .unwrap();
        let before = s.revision();
        assert_eq!(s.generation_at(2, 30010), Some(Generation::Stable));
        let mut change = n(2, Some(1), 2);
        change.flags = 1;
        assert_eq!(s.patch_at(1, &[change], 30011), Ok(1));
        assert_eq!(s.generation_at(2, 30011), Some(Generation::Hot));
        assert_eq!(s.generation_at(1, 30011), Some(Generation::Stable));
        assert_eq!(
            s.patch_at(1, &[n(2, None, 2)], 30012),
            Err(Invalid::TopologyChanged)
        );
        assert_eq!(s.revision(), before + 1);
        assert_eq!(s.nodes()[&2], change);
        assert_eq!(s.replace_at(1, &[n(1, None, 1)], 30013), Ok(1));
        assert_eq!(s.generation_at(2, 30013), None);
    }
    #[test]
    fn adaptive_matches_reference_over_mixed_inputs() {
        let mut a = Scene::new(4096);
        let mut b = Scene::new(4096);
        for t in 0..500 {
            let mut input: Vec<_> = (1..=64)
                .map(|i| n(i, if i == 1 { None } else { Some(1) }, i as u32))
                .collect();
            for node in input.iter_mut().take(t % 64) {
                node.flags = t as u32;
            }
            if t % 5 == 0 {
                input.pop();
            }
            if t % 11 == 0 {
                input.push(input[0]);
            }
            assert_eq!(a.replace(1, &input), b.replace_reference(1, &input));
            assert_eq!(a.nodes(), b.nodes());
            assert_eq!(a.revision(), b.revision());
        }
    }
    #[test]
    fn diff_and_overflow() {
        let mut s = Scene::new(2);
        assert_eq!(s.replace(1, &[n(1, None, 1), n(2, Some(1), 2)]), Ok(2));
        assert_eq!(s.replace(1, &[n(1, None, 1), n(2, Some(1), 2)]), Ok(0));
        assert_eq!(s.replace(1, &[n(1, None, 1), n(2, Some(1), 3)]), Ok(1));
        assert_eq!(s.since(0), Read::ResyncRequired);
        assert_eq!(
            s.since(2),
            Read::Events(vec![&Event {
                seq: 3,
                change: Change::Upsert(n(2, Some(1), 3))
            }])
        );
        assert_eq!(s.replace(1, &[n(1, None, 1)]), Ok(1));
        assert_eq!(s.nodes().len(), 1);
    }
    #[test]
    fn invalid_is_atomic() {
        let mut s = Scene::new(4);
        s.replace(1, &[n(1, None, 1)]).unwrap();
        assert_eq!(
            s.replace(1, &[n(1, Some(2), 1), n(2, Some(1), 2)]),
            Err(Invalid::Cycle)
        );
        assert_eq!(
            s.replace(1, &[n(2, Some(99), 1)]),
            Err(Invalid::MissingParent)
        );
        assert_eq!(
            s.replace(1, &[n(1, None, 1), n(1, None, 1)]),
            Err(Invalid::Duplicate)
        );
        assert_eq!(s.replace(2, &[n(1, None, 1)]), Err(Invalid::ScopeCollision));
        assert_eq!(s.revision(), 1);
        assert_eq!(s.nodes()[&1], n(1, None, 1));
    }
    #[test]
    fn many_updates_match_independent_expected_state() {
        let mut s = Scene::new(32);
        let mut expected = HashMap::new();
        for i in 1..1000 {
            let id = i % 21 + 1;
            let node = n(id, None, i as u32);
            s.replace(id, &[node]).unwrap();
            expected.insert(id, node);
            if i % 3 == 0 {
                let removed = (id + 4) % 21 + 1;
                s.replace(removed, &[]).unwrap();
                expected.remove(&removed);
            }
            assert_eq!(s.nodes(), &expected);
        }
    }
}
