use openidea_plugin::host;
use serde::Deserialize;
use serde_json::Value;

use crate::settings::Settings;
use crate::types::{MemeAssetCategory, UserEvent, UserEventCategory, UserEventType};

pub const HOOK_EVENT_FILE: &str = "hook_event.json";
pub const HOOK_SCRIPT_SH_FILE: &str = "amii-hook.sh";
pub const HOOK_SCRIPT_PS1_FILE: &str = "amii-hook.ps1";
pub const HOOK_SCRIPT_SH_SOURCE: &str = include_str!("../scripts/amii-hook.sh");
pub const HOOK_SCRIPT_PS1_SOURCE: &str = include_str!("../scripts/amii-hook.ps1");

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

pub fn is_windows_path(path: &str) -> bool {
    path.contains('\\') || is_windows_drive_path(path)
}

pub fn hook_file_path(plugin_dir: &str) -> String {
    join_path(plugin_dir, HOOK_EVENT_FILE)
}

pub fn hook_script_sh_path(plugin_dir: &str) -> String {
    join_path(plugin_dir, HOOK_SCRIPT_SH_FILE)
}

pub fn hook_script_ps1_path(plugin_dir: &str) -> String {
    join_path(plugin_dir, HOOK_SCRIPT_PS1_FILE)
}

pub fn hook_script_path(plugin_dir: &str) -> String {
    if is_windows_path(plugin_dir) {
        hook_script_ps1_path(plugin_dir)
    } else {
        hook_script_sh_path(plugin_dir)
    }
}

/// Ensures `<plugin_dir>/hook_event.json`, `<plugin_dir>/amii-hook.sh`, and
/// `<plugin_dir>/amii-hook.ps1` exist on disk. Returns the path to `hook_event.json`
/// if ready to watch.
pub fn ensure_hook_files(plugin_dir: &str) -> Option<String> {
    let event_path = hook_file_path(plugin_dir);
    if host::fs::stat(&event_path).is_err() && host::fs::write_file(&event_path, "").is_err() {
        return None;
    }

    sync_script_file(&hook_script_sh_path(plugin_dir), HOOK_SCRIPT_SH_SOURCE);
    sync_script_file(&hook_script_ps1_path(plugin_dir), HOOK_SCRIPT_PS1_SOURCE);

    Some(event_path)
}

fn sync_script_file(path: &str, expected: &str) {
    let needs_write = match host::fs::read_file(path) {
        Ok(existing) => existing != expected,
        Err(_) => true,
    };
    if needs_write {
        let _ = host::fs::write_file(path, expected);
    }
}

pub fn read_hook_payloads(plugin_dir: &str) -> Vec<HookEventPayload> {
    let path = hook_file_path(plugin_dir);
    let Ok(raw) = host::fs::read_file(&path) else {
        return Vec::new();
    };
    parse_hook_payloads(&raw)
}

pub fn parse_hook_payloads(raw: &str) -> Vec<HookEventPayload> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return Vec::new();
    }

    if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(trimmed) {
        return items
            .into_iter()
            .filter_map(normalize_json_value)
            .collect();
    }

    if let Ok(val @ Value::Object(_)) = serde_json::from_str::<Value>(trimmed) {
        return normalize_json_value(val).into_iter().collect();
    }

    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line == "{}" {
            continue;
        }
        if let Ok(val @ Value::Object(_)) = serde_json::from_str::<Value>(line) {
            if let Some(payload) = normalize_json_value(val) {
                out.push(payload);
            }
        }
    }
    out
}

fn normalize_json_value(value: Value) -> Option<HookEventPayload> {
    let obj = value.as_object()?;
    let is_envelope = obj.contains_key("_amiiId")
        || obj.contains_key("_amiiRaw")
        || obj.contains_key("_amiiEvent")
        || obj.contains_key("_amiiCommand")
        || obj.contains_key("_amiiSource")
        || obj.contains_key("_amiiExitCode")
        || obj.contains_key("_amiiOutcome")
        || obj.contains_key("_amiiCategory")
        || obj.contains_key("_amiiTitle")
        || obj.contains_key("_amiiCwd");

    if is_envelope {
        let mut out = obj
            .get("_amiiRaw")
            .and_then(|raw| normalize_raw_tool_or_direct(raw.clone()))
            .or_else(|| normalize_raw_tool_or_direct(value.clone()))
            .unwrap_or_default();

        if let Some(id) = get_nonempty_str(obj.get("_amiiId")) {
            out.id = Some(id);
        }
        if let Some(source) = get_nonempty_str(obj.get("_amiiSource")) {
            out.source = Some(source);
        }
        if let Some(event) = get_nonempty_str(obj.get("_amiiEvent")) {
            out.event = Some(event);
        }
        if let Some(cmd) = get_nonempty_str(obj.get("_amiiCommand")) {
            out.command = Some(cmd);
            if out.event.is_none() {
                out.event = Some("command".to_owned());
            }
        }
        if let Some(code) = obj.get("_amiiExitCode").and_then(Value::as_i64) {
            if let Ok(code32) = i32::try_from(code) {
                out.exit_code = Some(code32);
                out.passed = Some(code32 == 0);
            }
        }
        if let Some(outcome) = get_nonempty_str(obj.get("_amiiOutcome")) {
            if out.passed.is_none() {
                out.passed = Some(outcome.eq_ignore_ascii_case("positive"));
            }
            out.outcome = Some(outcome);
        }
        if let Some(cat) = get_nonempty_str(obj.get("_amiiCategory")) {
            out.category = Some(cat);
        }
        if let Some(title) = get_nonempty_str(obj.get("_amiiTitle")) {
            out.title = Some(title);
        }
        if let Some(cwd) = get_nonempty_str(obj.get("_amiiCwd")) {
            out.cwd = Some(cwd);
        }
        if out.source.is_none() {
            out.source = Some("cli".to_owned());
        }
        if is_empty_payload(&out) {
            None
        } else {
            Some(out)
        }
    } else {
        normalize_raw_tool_or_direct(value)
    }
}

fn normalize_raw_tool_or_direct(value: Value) -> Option<HookEventPayload> {
    let obj = value.as_object()?;

    // 1. Antigravity (agy) camelCase contract
    if obj.contains_key("hookEventName")
        || obj.contains_key("toolCall")
        || obj.contains_key("terminationReason")
    {
        let mut out = HookEventPayload {
            source: Some("agy".to_owned()),
            cwd: get_nonempty_str(obj.get("cwd")).or_else(|| first_workspace_path(obj)),
            ..Default::default()
        };
        let hook_name = get_str(obj.get("hookEventName")).unwrap_or_default();

        if hook_name == "PostToolUse" || obj.contains_key("toolCall") {
            let tool_call = obj.get("toolCall").and_then(Value::as_object);
            let tool_args = tool_call
                .and_then(|tc| tc.get("args"))
                .and_then(Value::as_object);
            let cmd = tool_args
                .and_then(|a| {
                    first_nonempty_key(a, &["CommandLine", "commandLine", "command", "cmd"])
                })
                .unwrap_or_default();
            let tool_name = tool_call
                .and_then(|tc| get_nonempty_str(tc.get("name")))
                .unwrap_or_else(|| "agy command".to_owned());

            let explicit_exit = obj.get("exitCode").and_then(Value::as_i64);
            let mut failed = obj.get("error").is_some_and(is_truthy_value);
            if let Some(code) = explicit_exit {
                if code != 0 {
                    failed = true;
                }
            } else if !failed {
                for key in ["toolResponse", "toolResult", "result", "output"] {
                    if let Some(sub) = obj.get(key) {
                        if value_indicates_failure(sub) {
                            failed = true;
                            break;
                        }
                    }
                }
            }
            // Even if top-level exitCode == 0, respect explicit error objects in toolResponse/toolResult/result.
            if !failed && explicit_exit == Some(0) {
                for key in ["toolResponse", "toolResult", "result"] {
                    if let Some(Value::Object(sub_obj)) = obj.get(key) {
                        if first_nonempty_key_is_nonzero_or_error(sub_obj) {
                            failed = true;
                            break;
                        }
                    }
                }
            }

            out.event = Some("command".to_owned());
            if !cmd.is_empty() {
                out.command = Some(cmd);
            }
            if let Some(code) = explicit_exit.and_then(|c| i32::try_from(c).ok()) {
                out.exit_code = Some(code);
            }
            out.passed = Some(!failed);
            out.title = Some(tool_name);
        } else if hook_name == "Stop" || obj.contains_key("terminationReason") {
            let reason = get_str(obj.get("terminationReason"))
                .unwrap_or_default()
                .to_ascii_uppercase();
            let err = obj.get("error").is_some_and(is_truthy_value);
            if reason == "USER_CANCELED" {
                out.event = Some("agent-cancel".to_owned());
            } else if err || reason == "ERROR" || reason.starts_with("MAX_") {
                out.event = Some("agent-error".to_owned());
            } else {
                out.event = Some("agent-stop".to_owned());
            }
            out.title = Some(if reason.is_empty() {
                "agy stop".to_owned()
            } else {
                reason
            });
        } else if hook_name == "SessionStart" {
            out.event = Some("session-start".to_owned());
            out.title = Some("Session started".to_owned());
        } else if hook_name == "Notification" {
            out.event = Some("agent-waiting".to_owned());
            out.title = Some("Agent waiting".to_owned());
        } else {
            out.event = Some(if hook_name.is_empty() {
                "agent-stop".to_owned()
            } else {
                hook_name.to_ascii_lowercase()
            });
        }

        return Some(out);
    }

    // 2. Claude Code / Codex CLI snake_case hooks
    if obj.contains_key("hook_event_name") {
        let hook_name = get_str(obj.get("hook_event_name")).unwrap_or_default();
        let transcript = get_str(obj.get("transcript_path")).unwrap_or_default();
        let is_codex = hook_name.to_ascii_lowercase().contains("codex")
            || transcript.to_ascii_lowercase().contains("codex")
            || obj.contains_key("turn_id");

        let mut out = HookEventPayload {
            source: Some(if is_codex { "codex" } else { "claude" }.to_owned()),
            cwd: get_nonempty_str(obj.get("cwd")),
            ..Default::default()
        };

        let tool_input = obj.get("tool_input").and_then(Value::as_object);
        let cmd = tool_input
            .and_then(|ti| first_nonempty_key(ti, &["command", "cmd"]))
            .unwrap_or_default();
        let tool_name = get_nonempty_str(obj.get("tool_name"));

        match hook_name.as_str() {
            "PostToolUseFailure" => {
                out.event = Some("command".to_owned());
                if !cmd.is_empty() {
                    out.command = Some(cmd);
                }
                out.passed = Some(false);
                out.title = Some(tool_name.unwrap_or_else(|| "command failed".to_owned()));
            }
            "PostToolUse" => {
                let resp = obj
                    .get("tool_response")
                    .or_else(|| obj.get("response"))
                    .or_else(|| obj.get("result"))
                    .or_else(|| obj.get("error"));
                let failed = resp.is_some_and(value_indicates_failure);
                out.event = Some("command".to_owned());
                if !cmd.is_empty() {
                    out.command = Some(cmd);
                }
                out.passed = Some(!failed);
                out.title = Some(tool_name.unwrap_or_else(|| "command".to_owned()));
            }
            "Stop" | "SubagentStop" => {
                out.event = Some("agent-stop".to_owned());
                out.title = Some("Agent finished".to_owned());
            }
            "Notification" => {
                out.event = Some("agent-waiting".to_owned());
                out.title = Some(
                    get_nonempty_str(obj.get("message"))
                        .unwrap_or_else(|| "Agent waiting".to_owned()),
                );
            }
            "SessionStart" => {
                out.event = Some("session-start".to_owned());
                out.title = Some("Session started".to_owned());
            }
            other => {
                out.event = Some(if other.is_empty() {
                    "agent-stop".to_owned()
                } else {
                    other.to_ascii_lowercase()
                });
            }
        }

        return Some(out);
    }

    // 3. Codex CLI `notify` payload (`type == "agent-turn-complete"`)
    if obj.get("type").and_then(Value::as_str) == Some("agent-turn-complete") {
        return Some(HookEventPayload {
            source: Some("codex".to_owned()),
            event: Some("agent-stop".to_owned()),
            cwd: get_nonempty_str(obj.get("cwd")),
            title: Some("Codex turn complete".to_owned()),
            ..Default::default()
        });
    }

    // 4. Direct / pre-normalized HookEventPayload JSON
    let direct: HookEventPayload = serde_json::from_value(value).ok()?;
    if is_empty_payload(&direct) {
        None
    } else {
        Some(direct)
    }
}

fn first_nonempty_key_is_nonzero_or_error(obj: &serde_json::Map<String, Value>) -> bool {
    for key in ["exit_code", "exitCode", "returnCode", "returncode", "code"] {
        if let Some(code) = obj.get(key).and_then(Value::as_i64) {
            return code != 0;
        }
    }
    ["is_error", "isError", "error"]
        .iter()
        .any(|k| obj.get(*k).is_some_and(is_truthy_value))
}

fn value_indicates_failure(val: &Value) -> bool {
    match val {
        Value::Object(map) => {
            for key in ["exit_code", "exitCode", "returnCode", "returncode", "code"] {
                if let Some(code) = map.get(key).and_then(Value::as_i64) {
                    return code != 0;
                }
            }
            if ["is_error", "isError", "error"]
                .iter()
                .any(|k| map.get(*k).is_some_and(is_truthy_value))
            {
                return true;
            }
            for text_key in ["stderr", "output", "stdout", "text", "message"] {
                if let Some(sub) = map.get(text_key) {
                    if value_indicates_failure(sub) {
                        return true;
                    }
                }
            }
            false
        }
        Value::String(s) => text_contains_nonzero_exit_code(s),
        _ => false,
    }
}

fn text_contains_nonzero_exit_code(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    const PREFIXES: &[&str] = &[
        "exited with code",
        "exited code",
        "exit code",
        "return code",
        "returncode",
        "exit status",
    ];

    for prefix in PREFIXES {
        let p_bytes = prefix.as_bytes();
        let mut pos = 0;
        while let Some(found) = lower[pos..].find(prefix) {
            let mut idx = pos + found + p_bytes.len();
            while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            if idx < bytes.len() && (bytes[idx] == b':' || bytes[idx] == b'=') {
                idx += 1;
            }
            while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            let num_start = idx;
            if idx < bytes.len() && bytes[idx] == b'-' {
                idx += 1;
            }
            let digit_start = idx;
            while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                idx += 1;
            }
            if idx > digit_start {
                if let Ok(code) = lower[num_start..idx].parse::<i64>() {
                    if code != 0 {
                        return true;
                    }
                }
            }
            pos = pos + found + p_bytes.len();
        }
    }
    false
}

fn is_truthy_value(val: &Value) -> bool {
    match val {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().map(|v| v != 0).unwrap_or_else(|| {
            n.as_f64().is_some_and(|v| v != 0.0)
        }),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn get_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str).map(ToOwned::to_owned)
}

fn get_nonempty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn first_nonempty_key(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| get_nonempty_str(map.get(*k)))
}

fn first_workspace_path(obj: &serde_json::Map<String, Value>) -> Option<String> {
    obj.get("workspacePaths")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|v| get_nonempty_str(Some(v)))
}

fn is_empty_payload(payload: &HookEventPayload) -> bool {
    payload.id.is_none()
        && payload.source.is_none()
        && payload.event.is_none()
        && payload.command.is_none()
        && payload.passed.is_none()
        && payload.exit_code.is_none()
        && payload.outcome.is_none()
        && payload.category.is_none()
        && payload.title.is_none()
        && payload.cwd.is_none()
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
                Some("positive") => UserEventCategory::Positive,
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
        || (root == "/" && cwd.starts_with('/'))
        || cwd
            .strip_prefix(&root)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn normalize_path(path: &str) -> String {
    let replaced = path.trim().replace('\\', "/");
    let trimmed = replaced.trim_end_matches('/');
    let mut norm = if trimmed.is_empty() && replaced.starts_with('/') {
        "/".to_owned()
    } else {
        trimmed.to_owned()
    };

    if is_windows_drive_path(&norm) {
        norm.make_ascii_lowercase();
    } else if let Some(rest) = norm.strip_prefix("/private") {
        if rest == "/var"
            || rest.starts_with("/var/")
            || rest == "/tmp"
            || rest.starts_with("/tmp/")
        {
            return rest.to_owned();
        }
    }

    norm
}

fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'/')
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
    } else if dir.contains('\\') {
        format!("{dir}\\{name}")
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
        assert_eq!(res_custom.user_event.category, UserEventCategory::Positive);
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

    #[test]
    fn workspace_matches_rejects_ancestors_and_normalizes_platform_paths() {
        // Ancestor directory (e.g. $HOME) must not match a workspace beneath it
        assert!(!workspace_matches(
            Some("/Users/alice"),
            Some("/Users/alice/projects/app")
        ));
        assert!(!workspace_matches(Some("/work"), Some("/work/my-repo")));
        assert!(!workspace_matches(
            Some("/work/my-repo2"),
            Some("/work/my-repo")
        ));

        // Windows drive letters and case-insensitivity
        assert!(workspace_matches(
            Some(r"C:\Users\Alice\Repo"),
            Some("c:/users/alice/repo")
        ));
        assert!(workspace_matches(
            Some(r"D:\Work\MyRepo\SubDir"),
            Some(r"d:\work\myrepo")
        ));
        assert!(!workspace_matches(
            Some(r"C:\Users\Alice"),
            Some(r"c:\users\alice\repo")
        ));
        assert!(!workspace_matches(
            Some(r"C:\Users\Alice\Repo2"),
            Some(r"C:\Users\Alice\Repo")
        ));

        // macOS /private prefix normalization for /var and /tmp
        assert!(workspace_matches(
            Some("/private/var/folders/xx/repo/sub"),
            Some("/var/folders/xx/repo")
        ));
        assert!(workspace_matches(
            Some("/var/folders/xx/repo"),
            Some("/private/var/folders/xx/repo")
        ));
        assert!(workspace_matches(
            Some("/private/tmp/demo"),
            Some("/tmp/demo")
        ));
        assert!(workspace_matches(Some("/private/tmp"), Some("/tmp")));
        assert!(!workspace_matches(
            Some("/private/varnish/app"),
            Some("/varnish/app")
        ));
    }

    #[test]
    fn parse_hook_payloads_supports_arrays_legacy_objects_and_empties() {
        assert!(parse_hook_payloads("").is_empty());
        assert!(parse_hook_payloads("   ").is_empty());
        assert!(parse_hook_payloads("{}").is_empty());
        assert!(parse_hook_payloads("[{}]").is_empty());
        assert!(parse_hook_payloads("[]").is_empty());
        assert!(parse_hook_payloads("not valid json").is_empty());

        let legacy = r#"{"id":"1","source":"claude","event":"test-pass"}"#;
        let legacy_parsed = parse_hook_payloads(legacy);
        assert_eq!(legacy_parsed.len(), 1);
        assert_eq!(legacy_parsed[0].id.as_deref(), Some("1"));
        assert_eq!(legacy_parsed[0].event.as_deref(), Some("test-pass"));

        let array = r#"[
            {"id":"10","source":"claude","event":"command","command":"cargo test","passed":true},
            {"id":"11","source":"claude","event":"agent-stop"}
        ]"#;
        let array_parsed = parse_hook_payloads(array);
        assert_eq!(array_parsed.len(), 2);
        assert_eq!(array_parsed[0].id.as_deref(), Some("10"));
        assert_eq!(array_parsed[1].id.as_deref(), Some("11"));
        assert_eq!(array_parsed[1].event.as_deref(), Some("agent-stop"));
    }

    #[test]
    fn hook_script_path_picks_sh_or_ps1_by_platform() {
        assert_eq!(
            hook_script_path("/Users/alice/Library/Application Support/amii"),
            "/Users/alice/Library/Application Support/amii/amii-hook.sh"
        );
        assert_eq!(
            hook_script_path(r"C:\Users\Alice\AppData\Roaming\amii"),
            r"C:\Users\Alice\AppData\Roaming\amii\amii-hook.ps1"
        );
        assert_eq!(
            hook_script_path("D:/Plugins/amii"),
            "D:/Plugins/amii/amii-hook.ps1"
        );
    }

    #[test]
    fn ensure_hook_files_writes_sh_and_ps1_scripts() {
        let _mock = openidea_plugin::mock::MockHost::install()
            .with_capabilities(&["storage", "events", "project.read"]);
        let dir = host::fs::plugin_dir().unwrap();
        let event_path = ensure_hook_files(&dir).unwrap();
        assert!(host::fs::stat(&event_path).is_ok());
        let sh = host::fs::read_file(&hook_script_sh_path(&dir)).unwrap();
        let ps1 = host::fs::read_file(&hook_script_ps1_path(&dir)).unwrap();
        assert_eq!(sh, HOOK_SCRIPT_SH_SOURCE);
        assert_eq!(ps1, HOOK_SCRIPT_PS1_SOURCE);
    }

    #[test]
    fn parse_hook_payloads_supports_jsonl_and_skips_invalid_lines() {
        let jsonl = concat!(
            "{}\n",
            "corrupt json line\n",
            r#"{"_amiiId":"1","source":"claude","event":"command","command":"cargo test","passed":true}"#,
            "\n",
            r#"{"_amiiId":"2","_amiiRaw":{"hook_event_name":"Stop","cwd":"/repo"}}"#,
            "\n"
        );
        let parsed = parse_hook_payloads(jsonl);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id.as_deref(), Some("1"));
        assert_eq!(parsed[0].command.as_deref(), Some("cargo test"));
        assert_eq!(parsed[0].passed, Some(true));
        assert_eq!(parsed[1].id.as_deref(), Some("2"));
        assert_eq!(parsed[1].source.as_deref(), Some("claude"));
        assert_eq!(parsed[1].event.as_deref(), Some("agent-stop"));
        assert_eq!(parsed[1].cwd.as_deref(), Some("/repo"));
    }

    #[test]
    fn rust_normalizer_handles_agy_claude_codex_and_cli_envelopes() {
        let raw_agy_pass = r#"{"_amiiId":"a1","_amiiRaw":{"hookEventName":"PostToolUse","workspacePaths":["/repo"],"toolCall":{"name":"run_command","args":{"CommandLine":"cargo test"}},"exitCode":0,"toolResponse":{"stdout":"test result: ok; exit code 1 test"}}}"#;
        let p = &parse_hook_payloads(raw_agy_pass)[0];
        assert_eq!(p.id.as_deref(), Some("a1"));
        assert_eq!(p.source.as_deref(), Some("agy"));
        assert_eq!(p.command.as_deref(), Some("cargo test"));
        assert_eq!(p.passed, Some(true));
        assert_eq!(p.cwd.as_deref(), Some("/repo"));

        let raw_agy_exit_fail = r#"{"_amiiId":"a2","_amiiRaw":{"hookEventName":"PostToolUse","cwd":"/repo","toolCall":{"name":"run_command","args":{"CommandLine":"cargo test"}},"exitCode":1}}"#;
        let p = &parse_hook_payloads(raw_agy_exit_fail)[0];
        assert_eq!(p.passed, Some(false));

        let raw_agy_resp_fail = r#"{"_amiiId":"a3","_amiiRaw":{"hookEventName":"PostToolUse","cwd":"/repo","toolCall":{"name":"run_command","args":{"CommandLine":"cargo test"}},"toolResponse":{"stderr":"exited with code 101"}}}"#;
        let p = &parse_hook_payloads(raw_agy_resp_fail)[0];
        assert_eq!(p.passed, Some(false));

        let raw_claude_zero_with_text = r#"{"_amiiId":"c1","_amiiRaw":{"hook_event_name":"PostToolUse","tool_name":"Bash","cwd":"/repo","tool_input":{"command":"cargo test"},"tool_response":{"exit_code":0,"stdout":"exited with code 1 in unit test"}}}"#;
        let p = &parse_hook_payloads(raw_claude_zero_with_text)[0];
        assert_eq!(p.source.as_deref(), Some("claude"));
        assert_eq!(p.passed, Some(true));

        let raw_claude_fail = r#"{"_amiiId":"c2","_amiiRaw":{"hook_event_name":"PostToolUseFailure","tool_name":"Bash","cwd":"/repo","tool_input":{"command":"pytest"}}}"#;
        let p = &parse_hook_payloads(raw_claude_fail)[0];
        assert_eq!(p.passed, Some(false));

        let raw_codex = r#"{"_amiiId":"x1","_amiiRaw":{"type":"agent-turn-complete","cwd":"/repo"}}"#;
        let p = &parse_hook_payloads(raw_codex)[0];
        assert_eq!(p.source.as_deref(), Some("codex"));
        assert_eq!(p.event.as_deref(), Some("agent-stop"));

        let cli = r#"{"_amiiId":"k1","_amiiEvent":"deploy","_amiiOutcome":"positive","_amiiCategory":"smug","_amiiTitle":"Shipped"}"#;
        let p = &parse_hook_payloads(cli)[0];
        let mut settings = Settings::default();
        settings.hook_event_whitelist.push("deploy".into());
        let resolved = evaluate_hook_event(p, &settings, None).unwrap();
        assert_eq!(resolved.user_event.category, UserEventCategory::Positive);
        assert_eq!(resolved.explicit_category, Some(MemeAssetCategory::Smug));
    }
}
