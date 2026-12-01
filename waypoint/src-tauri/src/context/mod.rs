pub mod detector;
pub mod normalizer;

use crate::storage::app_config::{AppConfig, MatchBy};
use detector::FocusedWindowInfo;
use normalizer::{normalize_process_name, resolve_alias};

/// Derive the canonical context_id from a FocusedWindowInfo,
/// applying normalization, per-context matchBy config, and aliases.
pub fn derive_context_id(info: &FocusedWindowInfo, config: &AppConfig) -> String {
    let process = normalize_process_name(&info.process_name);
    let canonical = resolve_alias(&process, &config.context_aliases);
    let rule = config.contexts.get(&process).or_else(|| config.contexts.get(canonical));
    if rule.is_some_and(|rule| rule.match_by == MatchBy::Title) {
        let title = normalize_process_name(&info.window_title);
        return resolve_alias(&title, &config.context_aliases).to_owned();
    }
    if canonical == process { process } else { canonical.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::app_config::{AppConfig, ContextConfig, MatchBy};

    fn make_info(process: &str, title: &str) -> FocusedWindowInfo {
        FocusedWindowInfo {
            process_name: process.to_string(),
            window_title: title.to_string(),
            pid: None,
        }
    }

    #[test]
    fn derives_context_from_process_by_default() {
        let config = AppConfig::default();
        let info = make_info("Steam.exe", "Steam");
        assert_eq!(derive_context_id(&info, &config), "steam");
    }

    #[test]
    fn uses_window_title_when_configured() {
        let mut config = AppConfig::default();
        config.contexts.insert("steam".to_string(), ContextConfig { match_by: MatchBy::Title, extra: Default::default() });
        let info = make_info("steam", "Counter-Strike 2");
        assert_eq!(derive_context_id(&info, &config), "counter-strike 2");
    }

    #[test]
    fn applies_alias_after_normalization() {
        let mut config = AppConfig::default();
        config.context_aliases.insert("mygame_win".to_string(), "mygame".to_string());
        let info = make_info("mygame_win.exe", "My Game");
        assert_eq!(derive_context_id(&info, &config), "mygame");
    }

    #[test]
    fn title_rule_on_alias_uses_normalized_title_and_direct_rule_takes_priority() {
        let mut config = AppConfig::default();
        config.context_aliases.insert("launcher".into(), "game".into());
        config.context_aliases.insert("關卡 a".into(), "level".into());
        config.contexts.insert("game".into(), ContextConfig { match_by: MatchBy::Title, extra: Default::default() });
        let info = make_info("Launcher.EXE", "關卡 A.EXE");
        assert_eq!(derive_context_id(&info, &config), "level");
        config.contexts.insert("launcher".into(), ContextConfig { match_by: MatchBy::Process, extra: Default::default() });
        assert_eq!(derive_context_id(&info, &config), "game");
    }
}
