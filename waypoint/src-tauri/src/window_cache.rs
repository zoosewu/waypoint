use std::collections::{HashSet, VecDeque};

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
        while self.hidden.len() > 8 || self.hidden.iter().map(|(_, ctx)| ctx).collect::<HashSet<_>>().len() > 2 {
            let (id, _) = self.hidden.pop_front().unwrap();
            self.evicting.insert(id.clone());
            evictions.push(id);
        }
        evictions
    }

    pub fn planned_evictions(&self, targets: &std::collections::BTreeMap<String, String>) -> Vec<String> {
        let mut plan = self.clone();
        targets.iter().flat_map(|(id, ctx)| plan.suspend(id.clone(), ctx.clone())).collect()
    }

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
}
