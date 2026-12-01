use std::collections::HashMap;

/// Normalize a raw process name to a canonical context id.
/// Rules: strip .exe suffix (case-insensitive), lowercase all.
pub fn normalize_process_name(raw: &str) -> String {
    let mut lower = raw.to_lowercase();
    if lower.ends_with(".exe") { lower.truncate(lower.len() - 4); }
    lower
}

/// Resolve a normalized context id through the alias map.
pub fn resolve_alias<'a>(context_id: &'a str, aliases: &'a HashMap<String, String>) -> &'a str {
    let mut visited = std::collections::HashSet::new();
    let mut current = context_id;
    while let Some(next) = aliases.get(current) {
        if !visited.insert(current) { return context_id; } // Invalid legacy files cannot loop forever.
        current = next;
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_exe_suffix() {
        assert_eq!(normalize_process_name("steam.exe"), "steam");
        assert_eq!(normalize_process_name("Steam.EXE"), "steam");
    }

    #[test]
    fn lowercases_without_exe() {
        assert_eq!(normalize_process_name("Steam"), "steam");
        assert_eq!(normalize_process_name("Firefox"), "firefox");
    }

    #[test]
    fn already_normalized_unchanged() {
        assert_eq!(normalize_process_name("steam"), "steam");
    }

    #[test]
    fn resolve_alias_returns_canonical() {
        let mut aliases = HashMap::new();
        aliases.insert("mygame_win".to_string(), "mygame".to_string());
        assert_eq!(resolve_alias("mygame_win", &aliases), "mygame");
    }

    #[test]
    fn resolve_alias_passthrough_when_no_match() {
        let aliases = HashMap::new();
        assert_eq!(resolve_alias("steam", &aliases), "steam");
    }

    #[test]
    fn resolves_chains_and_bounds_invalid_legacy_cycles() {
        let mut aliases = HashMap::from([("a".into(), "b".into()), ("b".into(), "c".into())]);
        assert_eq!(resolve_alias("a", &aliases), "c");
        aliases.insert("c".into(), "a".into());
        assert_eq!(resolve_alias("a", &aliases), "a");
        assert_eq!(resolve_alias("b", &aliases), "b");
    }
}
