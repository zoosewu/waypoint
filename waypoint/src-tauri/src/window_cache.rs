use std::collections::{BTreeMap, HashSet, VecDeque};

// Keep the newest suffix containing at most eight notes from at most two contexts.
fn eviction_count<S: AsRef<str>>(hidden: &VecDeque<(S, S)>) -> usize {
    let mut contexts = [None, None];
    let mut retained = 0;
    for (_, context) in hidden.iter().rev().take(8) {
        let context = Some(context.as_ref());
        if !contexts.contains(&context) {
            let Some(slot) = contexts.iter_mut().find(|slot| slot.is_none()) else { break };
            *slot = context;
        }
        retained += 1;
    }
    hidden.len() - retained
}

#[derive(Clone, Debug, Default)]
pub struct WindowCache {
    hidden: VecDeque<(String, String)>,
    evicting: HashSet<String>,
}

impl WindowCache {
    pub fn forget(&mut self, id: &str) { self.hidden.retain(|(note, _)| note != id); }
    pub fn is_hidden(&self, id: &str) -> bool { self.hidden.iter().any(|(note, _)| note == id) }
    pub fn rename_context(&mut self, old: &str, new: &str) {
        for (_, context) in &mut self.hidden { if context == old { *context = new.into(); } }
    }

    pub fn suspend(&mut self, id: String, context: String) -> Vec<String> {
        self.forget(&id);
        self.hidden.push_back((id, context));
        let mut evictions = Vec::new();
        let count = eviction_count(&self.hidden);
        for (id, _) in self.hidden.drain(..count) {
            self.evicting.insert(id.clone());
            evictions.push(id);
        }
        evictions
    }

    pub fn planned_evictions(&self, targets: &BTreeMap<String, String>) -> Vec<String> {
        if targets.is_empty() { return Vec::new(); }
        let mut hidden: VecDeque<_> = self.hidden.iter().map(|(id, ctx)| (id.as_str(), ctx.as_str())).collect();
        let mut evictions = Vec::new();
        for (id, context) in targets {
            hidden.retain(|(note, _)| *note != id);
            hidden.push_back((id.as_str(), context.as_str()));
            let count = eviction_count(&hidden);
            evictions.extend(hidden.drain(..count).map(|(id, _)| id.to_owned()));
        }
        evictions
    }

    pub fn mark_eviction(&mut self, id: &str) { self.evicting.insert(id.to_owned()); }

    pub fn closed(&mut self, id: &str) -> bool {
        self.forget(id);
        self.evicting.remove(id)
    }

    pub fn cancel_eviction(&mut self, id: &str, context: String) {
        self.evicting.remove(id);
        self.hidden.push_front((id.to_string(), context));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_two_recent_contexts_and_distinguishes_eviction_from_user_close() {
        let mut cache = WindowCache::default();
        cache.suspend("a1".into(), "a".into());
        cache.suspend("a2".into(), "a".into());
        cache.suspend("b".into(), "b".into());
        assert_eq!(cache.suspend("c".into(), "c".into()), vec!["a1", "a2"]);
        assert!(cache.closed("a1"));
        assert!(!cache.closed("a1"));
        assert!(!cache.closed("b"));
        assert!(cache.is_hidden("c"));
    }

    #[test]
    fn bounds_note_count_and_reopening_removes_cached_entry() {
        let mut cache = WindowCache::default();
        for id in 0..8 { assert!(cache.suspend(id.to_string(), "a".into()).is_empty()); }
        assert_eq!(cache.suspend("8".into(), "a".into()), vec!["0"]);
        cache.forget("1");
        assert!(!cache.is_hidden("1"));
        assert!(cache.suspend("9".into(), "b".into()).is_empty());
    }

    #[test]
    fn planning_flushes_only_entries_that_would_be_evicted_without_mutating_cache() {
        let mut cache = WindowCache::default();
        cache.suspend("old".into(), "a".into());
        cache.suspend("recent".into(), "b".into());
        let targets = [("new".into(), "c".into())].into_iter().collect();
        assert_eq!(cache.planned_evictions(&targets), vec!["old"]);
        assert!(cache.is_hidden("old"));
        assert!(!cache.is_hidden("new"));
    }

    #[test]
    fn planning_matches_fifo_eviction_after_cancelled_evictions_and_resuspension() {
        let mut cache = WindowCache::default();
        for id in 0..8 { cache.suspend(id.to_string(), (id % 2).to_string()); }
        // Failed closes can put notes back at the front, temporarily over both limits.
        cache.cancel_eviction("old", "third".into());
        cache.cancel_eviction("older", "fourth".into());
        let targets = BTreeMap::from([
            ("4".to_owned(), "third".to_owned()),
            ("new".to_owned(), "0".to_owned()),
            ("old".to_owned(), "1".to_owned()),
        ]);
        let mut reference = cache.hidden.clone();
        let mut expected = Vec::new();
        for (id, context) in &targets {
            reference.retain(|(note, _)| note != id);
            reference.push_back((id.clone(), context.clone()));
            while reference.len() > 8 || reference.iter().map(|(_, ctx)| ctx).collect::<HashSet<_>>().len() > 2 {
                expected.push(reference.pop_front().unwrap().0);
            }
        }
        assert!(cache.planned_evictions(&BTreeMap::new()).is_empty());
        assert_eq!(cache.planned_evictions(&targets), expected);
        let actual: Vec<_> = targets.into_iter().flat_map(|(id, ctx)| cache.suspend(id, ctx)).collect();
        assert_eq!(actual, expected);
        assert_eq!(cache.hidden, reference);
    }
}
