use openidea_plugin::host;
use serde::Deserialize;

use crate::settings::Settings;
use crate::types::{MemeAssetCategory, UserEvent, UserEventCategory, UserEventType};

pub const HOOK_EVENT_FILE: &str = "hook_event.json";
pub const HOOK_SCRIPT_FILE: &str = "amii-hook.py";
pub const HOOK_SCRIPT_SOURCE: &str = include_str!("../scripts/amii-hook.py");

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HookEventPayload {
    pub id: Option<String>,
    pub source: Option<String>,
    pub event: Option<String>,
    pub command: Option<String>,
    pub passed: Option<bool>,
    pub exit_code: Option<i32>,
    pub outcome: Option<String>,
    pub category: Option<String>,
    pub title: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedHookAction {
    pub event_name: String,
    pub user_event: UserEvent,
    pub explicit_category: Option<MemeAssetCategory>,
}

pub fn hook_file_path(plugin_dir: &str) -> String {
    join_path(plugin_dir, HOOK_EVENT_FILE)
}

pub fn hook_script_path(plugin_dir: &str) -> String {
    join_path(plugin_dir, HOOK_SCRIPT_FILE)
}

/// Ensures `<plugin_dir>/hook_event.json` and `<plugin_dir>/amii-hook.py` exist on disk.
/// Returns the path to `hook_event.json` if ready to watch.
pub fn ensure_hook_files(plugin_dir: &str) -> Option<String> {
    let event_path = hook_file_path(plugin_dir);
    if host::fs::stat(&event_path).is_err() {
        if host::fs::write_file(&event_path, "{}").is_err() {
            return None;
        }
    }

    let script_path = hook_script_path(plugin_dir);
    let needs_write = match host::fs::read_file(&script_path) {
        Ok(existing) => existing != HOOK_SCRIPT_SOURCE,
        Err(_) => true,
    };
    if needs_write {
        let _ = host::fs::write_file(&script_path, HOOK_SCRIPT_SOURCE);
    }

    Some(event_path)
}

pub fn read_hook_payload(plugin_dir: &str) -> Option<HookEventPayload> {
    let path = hook_file_path(plugin_dir);
    let raw = host::fs::read_file(&path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return None;
    }
    serde_json::from_str::<HookEventPayload>(trimmed).ok()
}

/// Evaluates an incoming hook JSON payload against `settings` (whitelist-first) and optional
/// workspace `project_root`.
pub fn evaluate_hook_event(
    payload: &HookEventPayload,
    settings: &Settings,
    project_root: Option<&str>,
) -> Option<ResolvedHookAction> {
    if !settings.hook_enabled {
        return None;
    }

    if settings.hook_match_workspace
        && !workspace_matches(payload.cwd.as_deref(), project_root)
    {
        return None;
    }

    let raw_event = payload
        .event
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if payload.command.as_deref().is_some_and(|c| !c.trim().is_empty()) {
                "command"
            } else {
                ""
            }
        })
        .to_ascii_lowercase();

    if raw_event.is_empty() {
        return None;
    }

    let event_name = if raw_event == "command" {
        let passed = payload
            .passed
            .unwrap_or_else(|| payload.exit_code == Some(0));
        let is_test = payload
            .command
            .as_deref()
            .is_some_and(|cmd| matches_command_whitelist(cmd, &settings.hook_command_whitelist));
        match (is_test, passed) {
            (true, true) => "test-pass".to_owned(),
            (true, false) => "test-fail".to_owned(),
            (false, true) => "command-pass".to_owned(),
            (false, false) => "command-fail".to_owned(),
        }
    } else {
        raw_event
    };

    let is_whitelisted = settings
        .hook_event_whitelist
        .iter()
        .any(|allowed| allowed.trim().eq_ignore_ascii_case(&event_name));
    if !is_whitelisted {
        return None;
    }

    let source = payload
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("hook");

    let detail = payload
        .command
        .as_deref()
        .or(payload.title.as_deref())
        .map(|s| format!("{source}: {s}"));

    let (category, explicit_category) = match event_name.as_str() {
        "test-pass" | "command-pass" | "agent-stop" => (UserEventCategory::Positive, None),
        "test-fail" | "command-fail" | "agent-error" => (UserEventCategory::Negative, None),
        "agent-cancel" => (
            UserEventCategory::Neutral,
            Some(MemeAssetCategory::Pouting),
        ),
        "agent-waiting" => (UserEventCategory::Neutral, Some(MemeAssetCategory::Alert)),
        "session-start" => (
            UserEventCategory::Neutral,
            Some(MemeAssetCategory::Welcoming),
        ),
        _ => {
            let explicit = payload
                .category
                .as_deref()
                .and_then(MemeAssetCategory::from_folder_name);
            let outcome = match payload
                .outcome
                .as_deref()
                .map(|o| o.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("negative") => UserEventCategory::Negative,
                Some("neutral") => UserEventCategory::Neutral,
                _ => {
                    if explicit.is_some() {
                        UserEventCategory::Neutral
                    } else {
                        UserEventCategory::Positive
                    }
                }
            };
            (outcome, explicit)
        }
    };

    let title = payload
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&event_name);

    Some(ResolvedHookAction {
        event_name: event_name.clone(),
        user_event: UserEvent {
            event_type: UserEventType::Hook,
            category,
            name: format!("Hook ({source}): {title}"),
            detail,
        },
        explicit_category,
    })
}

pub fn workspace_matches(cwd: Option<&str>, project_root: Option<&str>) -> bool {
    let (Some(cwd), Some(root)) = (cwd, project_root) else {
        return true;
    };
    let cwd = normalize_path(cwd);
    let root = normalize_path(root);
    if cwd.is_empty() || root.is_empty() {
        return true;
    }
    cwd == root
        || cwd
            .strip_prefix(&root)
            .is_some_and(|rest| rest.starts_with('/'))
        || root
            .strip_prefix(&cwd)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn normalize_path(path: &str) -> String {
    let replaced = path.trim().replace('\\', "/");
    let trimmed = replaced.trim_end_matches('/');
    if trimmed.is_empty() && replaced.starts_with('/') {
        "/".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Checks whether any shell segment in `command` begins with one of the whitelisted command
/// prefixes, ignoring leading `KEY=VALUE` env assignments and common wrapper commands.
pub fn matches_command_whitelist(command: &str, whitelist: &[String]) -> bool {
    if command.trim().is_empty() || whitelist.is_empty() {
        return false;
    }

    let parsed_patterns: Vec<Vec<String>> = whitelist
        .iter()
        .map(|p| tokenize_segment(p))
        .filter(|t| !t.is_empty())
        .collect();
    if parsed_patterns.is_empty() {
        return false;
    }

    for segment in split_shell_segments(command) {
        let raw_tokens = tokenize_segment(&segment);
        let tokens = strip_env_and_wrappers(&raw_tokens);
        if tokens.is_empty() {
            continue;
        }
        for pat in &parsed_patterns {
            if segment_matches_pattern(tokens, pat) {
                return true;
            }
        }
    }

    false
}

fn segment_matches_pattern(tokens: &[String], pattern: &[String]) -> bool {
    if tokens.len() < pattern.len() {
        return false;
    }
    let first_tok = &tokens[0];
    let first_pat = &pattern[0];
    let first_matches = first_tok.eq_ignore_ascii_case(first_pat)
        || basename(first_tok).eq_ignore_ascii_case(basename(first_pat));
    if !first_matches {
        return false;
    }
    tokens[1..pattern.len()]
        .iter()
        .zip(&pattern[1..])
        .all(|(t, p)| t.eq_ignore_ascii_case(p))
}

fn basename(token: &str) -> &str {
    token.rsplit(['/', '\\']).next().unwrap_or(token)
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit() || c == '-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn strip_env_and_wrappers(tokens: &[String]) -> &[String] {
    let mut i = 0;
    loop {
        while i < tokens.len() && is_env_assignment(&tokens[i]) {
            i += 1;
        }
        if i >= tokens.len() {
            break;
        }
        let head = basename(&tokens[i]).to_ascii_lowercase();
        match head.as_str() {
            "env" | "sudo" | "time" | "command" => {
                i += 1;
                while i < tokens.len() && tokens[i].starts_with('-') {
                    i += 1;
                }
            }
            "npx" | "bunx" => {
                i += 1;
                while i < tokens.len() && tokens[i].starts_with('-') {
                    i += 1;
                }
            }
            "uv" | "poetry" if tokens.get(i + 1).is_some_and(|t| t == "run") => {
                i += 2;
            }
            "bundle" if tokens.get(i + 1).is_some_and(|t| t == "exec") => {
                i += 2;
            }
            _ => break,
        }
    }
    &tokens[i..]
}

fn split_shell_segments(input: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut quote: Option<char> = None;

    while i < chars.len() {
        let ch = chars[i];
        if let Some(q) = quote {
            cur.push(ch);
            if ch == '\\' && q != '\'' && i + 1 < chars.len() {
                i += 1;
                cur.push(chars[i]);
            } else if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }

        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                cur.push(ch);
                i += 1;
            }
            '\\' if i + 1 < chars.len() => {
                cur.push(ch);
                i += 1;
                cur.push(chars[i]);
                i += 1;
            }
            ';' | '\n' | '|' => {
                if !cur.trim().is_empty() {
                    segments.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                if ch == '|' && chars.get(i + 1) == Some(&'|') {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '&' if chars.get(i + 1) == Some(&'&') => {
                if !cur.trim().is_empty() {
                    segments.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
                i += 2;
            }
            _ => {
                cur.push(ch);
                i += 1;
            }
        }
    }

    if !cur.trim().is_empty() {
        segments.push(cur);
    }
    segments
}

fn tokenize_segment(segment: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = segment.chars().collect();
    let mut i = 0;
    let mut quote: Option<char> = None;

    while i < chars.len() {
        let ch = chars[i];
        if let Some(q) = quote {
            if ch == '\\' && q != '\'' && i + 1 < chars.len() {
                i += 1;
                cur.push(chars[i]);
            } else if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
            i += 1;
            continue;
        }

        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                i += 1;
            }
            '\\' if i + 1 < chars.len() => {
                i += 1;
                cur.push(chars[i]);
                i += 1;
            }
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
                i += 1;
            }
            _ => {
                cur.push(ch);
                i += 1;
            }
        }
    }

    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn join_path(dir: &str, name: &str) -> String {
    if dir.ends_with('/') || dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::default_hook_command_whitelist;

    #[test]
    fn command_whitelist_matches_tests_and_rejects_false_positives() {
        let wl = default_hook_command_whitelist();
        assert!(matches_command_whitelist("cargo test", &wl));
        assert!(matches_command_whitelist("RUST_LOG=debug cargo test --lib", &wl));
        assert!(matches_command_whitelist("cargo fmt --check && cargo test --all", &wl));
        assert!(matches_command_whitelist("uv run pytest -q tests/", &wl));
        assert!(matches_command_whitelist("/usr/local/bin/vitest run", &wl));
        assert!(matches_command_whitelist("./gradlew test --info", &wl));

        assert!(!matches_command_whitelist("echo \"cargo test\"", &wl));
        assert!(!matches_command_whitelist("git commit -m \"fix pytest\"", &wl));
        assert!(!matches_command_whitelist("cat pytest.ini", &wl));
        assert!(!matches_command_whitelist("ls -la", &wl));
    }

    #[test]
    fn default_event_whitelist_celebrates_only_passing_tests() {
        let settings = Settings::default();
        assert_eq!(settings.hook_event_whitelist, vec!["test-pass"]);

        let pass_test = HookEventPayload {
            source: Some("claude".into()),
            event: Some("command".into()),
            command: Some("cargo test --lib".into()),
            passed: Some(true),
            cwd: Some("/repo/project".into()),
            ..Default::default()
        };
        let resolved = evaluate_hook_event(&pass_test, &settings, Some("/repo/project")).unwrap();
        assert_eq!(resolved.event_name, "test-pass");
        assert_eq!(resolved.user_event.category, UserEventCategory::Positive);

        let fail_test = HookEventPayload {
            passed: Some(false),
            ..pass_test.clone()
        };
        assert!(evaluate_hook_event(&fail_test, &settings, Some("/repo/project")).is_none());

        let non_test_cmd = HookEventPayload {
            command: Some("ls -la".into()),
            ..pass_test.clone()
        };
        assert!(evaluate_hook_event(&non_test_cmd, &settings, Some("/repo/project")).is_none());

        let agent_stop = HookEventPayload {
            source: Some("agy".into()),
            event: Some("agent-stop".into()),
            ..Default::default()
        };
        assert!(evaluate_hook_event(&agent_stop, &settings, Some("/repo/project")).is_none());
    }

    #[test]
    fn additional_and_custom_whitelisted_events_work() {
        let mut settings = Settings::default();
        settings.hook_event_whitelist = vec![
            "test-pass".into(),
            "test-fail".into(),
            "agent-stop".into(),
            "agent-waiting".into(),
            "deploy".into(),
        ];

        let fail_test = HookEventPayload {
            source: Some("codex".into()),
            event: Some("command".into()),
            command: Some("pytest -q".into()),
            passed: Some(false),
            ..Default::default()
        };
        let res_fail = evaluate_hook_event(&fail_test, &settings, None).unwrap();
        assert_eq!(res_fail.event_name, "test-fail");
        assert_eq!(res_fail.user_event.category, UserEventCategory::Negative);

        let waiting = HookEventPayload {
            source: Some("claude".into()),
            event: Some("agent-waiting".into()),
            ..Default::default()
        };
        let res_wait = evaluate_hook_event(&waiting, &settings, None).unwrap();
        assert_eq!(res_wait.explicit_category, Some(MemeAssetCategory::Alert));

        let custom = HookEventPayload {
            source: Some("cli".into()),
            event: Some("deploy".into()),
            outcome: Some("positive".into()),
            category: Some("smug".into()),
            ..Default::default()
        };
        let res_custom = evaluate_hook_event(&custom, &settings, None).unwrap();
        assert_eq!(res_custom.event_name, "deploy");
        assert_eq!(res_custom.explicit_category, Some(MemeAssetCategory::Smug));
    }

    #[test]
    fn workspace_matching_filters_other_projects() {
        let settings = Settings::default();
        let payload = HookEventPayload {
            source: Some("agy".into()),
            event: Some("test-pass".into()),
            cwd: Some("/work/other-repo".into()),
            ..Default::default()
        };
        assert!(evaluate_hook_event(&payload, &settings, Some("/work/my-repo")).is_none());
        assert!(evaluate_hook_event(&payload, &settings, Some("/work/other-repo")).is_some());

        let subdir_payload = HookEventPayload {
            cwd: Some("/work/my-repo/crates/app".into()),
            ..payload
        };
        assert!(evaluate_hook_event(&subdir_payload, &settings, Some("/work/my-repo")).is_some());
    }
}
