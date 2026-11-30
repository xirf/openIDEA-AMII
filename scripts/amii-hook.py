#!/usr/bin/env python3
"""Normalizes AI tool hooks (Antigravity agy, Claude Code, OpenAI Codex CLI) and generic CLI
events into atomic JSON writes for OpenIDEA AMII (`hook_event.json`)."""

import argparse
import json
import os
import re
import sys
import time

EXIT_CODE_RE = re.compile(
    r"(?:exit(?:ed)?(?:\s+with)?\s+code|return\s*code|exit\s*status)\s*[:=]?\s*(-?\d+)",
    re.IGNORECASE,
)


def read_input_payload(positional: str | None) -> dict | None:
    if positional and positional.lstrip().startswith("{"):
        try:
            data = json.loads(positional)
            if isinstance(data, dict):
                return data
        except Exception:
            pass
    try:
        if not sys.stdin.isatty():
            raw = sys.stdin.read().strip()
            if raw.startswith("{"):
                data = json.loads(raw)
                if isinstance(data, dict):
                    return data
    except Exception:
        pass
    return None


def response_indicates_failure(resp: object) -> bool:
    if resp is None:
        return False
    if isinstance(resp, dict):
        for key in ("exit_code", "exitCode", "returnCode", "returncode", "code"):
            val = resp.get(key)
            if isinstance(val, int) and val != 0:
                return True
        if resp.get("is_error") or resp.get("isError") or resp.get("error"):
            return True
        for text_key in ("stderr", "output", "stdout", "text", "message"):
            val = resp.get(text_key)
            if isinstance(val, str) and response_indicates_failure(val):
                return True
        return False
    if isinstance(resp, str):
        for m in EXIT_CODE_RE.finditer(resp):
            try:
                if int(m.group(1)) != 0:
                    return True
            except ValueError:
                pass
    return False


def first_workspace(payload: dict) -> str | None:
    paths = payload.get("workspacePaths")
    if isinstance(paths, list) and paths and isinstance(paths[0], str):
        return paths[0]
    return None


def normalize_payload(args: argparse.Namespace, payload: dict | None) -> tuple[dict, bool]:
    is_agy = False
    out: dict[str, object] = {
        "id": f"{int(time.time() * 1000)}-{os.getpid()}",
        "source": args.source or "cli",
        "event": args.event or "command",
    }

    if payload is not None:
        # 1. Antigravity (agy) camelCase contract
        if "hookEventName" in payload or "toolCall" in payload or "terminationReason" in payload:
            is_agy = True
            if not args.source:
                out["source"] = "agy"
            hook_name = str(payload.get("hookEventName") or "")
            cwd = payload.get("cwd") or first_workspace(payload)
            if isinstance(cwd, str) and cwd:
                out["cwd"] = cwd

            if hook_name == "PostToolUse" or "toolCall" in payload:
                tool_call = payload.get("toolCall") if isinstance(payload.get("toolCall"), dict) else {}
                tool_args = tool_call.get("args") if isinstance(tool_call.get("args"), dict) else {}
                cmd = (
                    tool_args.get("CommandLine")
                    or tool_args.get("commandLine")
                    or tool_args.get("command")
                    or tool_args.get("cmd")
                    or ""
                )
                err = payload.get("error")
                out["event"] = "command"
                out["command"] = str(cmd)
                out["passed"] = not bool(err)
                out["title"] = str(tool_call.get("name") or "agy command")
            elif hook_name == "Stop" or "terminationReason" in payload:
                reason = str(payload.get("terminationReason") or "").upper()
                err = payload.get("error")
                if reason == "USER_CANCELED":
                    out["event"] = "agent-cancel"
                elif err or reason == "ERROR" or reason.startswith("MAX_"):
                    out["event"] = "agent-error"
                else:
                    out["event"] = "agent-stop"
                out["title"] = f"Antigravity {reason or 'Stop'}"
            elif hook_name == "SessionStart":
                out["event"] = "session-start"
                out["title"] = "Antigravity Session"
            else:
                out["event"] = hook_name.lower() or "agent-stop"

        # 2. Codex `notify` JSON payload
        elif payload.get("type") == "agent-turn-complete":
            if not args.source:
                out["source"] = "codex"
            out["event"] = "agent-stop"
            if isinstance(payload.get("cwd"), str) and payload["cwd"]:
                out["cwd"] = payload["cwd"]
            out["title"] = "Codex Turn Complete"

        # 3. Claude Code / Codex CLI snake_case hooks
        else:
            hook_name = str(payload.get("hook_event_name") or "")
            transcript = str(payload.get("transcript_path") or "")
            if not args.source:
                if ".codex" in transcript or os.environ.get("CODEX_HOME") or os.environ.get("CODEX_THREAD_ID"):
                    out["source"] = "codex"
                else:
                    out["source"] = "claude"

            if isinstance(payload.get("cwd"), str) and payload["cwd"]:
                out["cwd"] = payload["cwd"]

            tool_input = payload.get("tool_input") if isinstance(payload.get("tool_input"), dict) else {}
            cmd = (
                tool_input.get("command")
                or tool_input.get("CommandLine")
                or tool_input.get("cmd")
                or ""
            )

            if hook_name == "PostToolUse":
                out["event"] = "command"
                out["command"] = str(cmd)
                failed = bool(payload.get("error")) or response_indicates_failure(payload.get("tool_response"))
                out["passed"] = not failed
                out["title"] = str(payload.get("tool_name") or "Bash")
            elif hook_name == "PostToolUseFailure":
                out["event"] = "command"
                out["command"] = str(cmd)
                out["passed"] = False
                out["title"] = str(payload.get("tool_name") or "Bash")
            elif hook_name in ("Stop", "SubagentStop"):
                out["event"] = "agent-stop"
                out["title"] = hook_name
            elif hook_name in ("Notification", "PermissionRequest"):
                out["event"] = "agent-waiting"
                out["title"] = hook_name
            elif hook_name == "SessionStart":
                out["event"] = "session-start"
                out["title"] = "Session Start"
            elif hook_name:
                out["event"] = hook_name.lower()

    # Explicit CLI overrides always take precedence
    if args.source:
        out["source"] = args.source
    if args.event:
        out["event"] = args.event
    if args.cmd is not None:
        out["command"] = args.cmd
        if not args.event:
            out["event"] = "command"
    if args.exit is not None:
        out["exitCode"] = args.exit
        out["passed"] = args.exit == 0
    if args.outcome:
        out["outcome"] = args.outcome
        if "passed" not in out:
            out["passed"] = args.outcome.lower() == "positive"
    if args.category:
        out["category"] = args.category
    if args.title:
        out["title"] = args.title
    if args.cwd:
        out["cwd"] = args.cwd

    return out, (is_agy or args.json_stdout)


def main() -> int:
    parser = argparse.ArgumentParser(description="Emit an OpenIDEA AMII hook event.")
    parser.add_argument("payload", nargs="?", help="Optional raw JSON payload (e.g. from Codex notify)")
    parser.add_argument("--source", help="Tool source name (agy, claude, codex, cli)")
    parser.add_argument("--event", help="Event name (command, test-pass, agent-stop, or custom)")
    parser.add_argument("--cmd", help="Shell command string")
    parser.add_argument("--exit", type=int, help="Command exit code")
    parser.add_argument("--outcome", choices=["positive", "negative", "neutral"], help="Explicit outcome")
    parser.add_argument("--category", help="Explicit AMII meme category (e.g. celebration, smug, alert)")
    parser.add_argument("--title", help="Short event title")
    parser.add_argument("--cwd", help="Working directory to match against the OpenIDEA workspace")
    parser.add_argument("--out", help="Output hook JSON file path")
    parser.add_argument("--json-stdout", action="store_true", help="Print {} to stdout")

    args = parser.parse_args()
    default_out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "hook_event.json")
    out_path = os.path.expanduser(args.out or default_out)

    payload = read_input_payload(args.payload)
    record, print_json = normalize_payload(args, payload)

    parent = os.path.dirname(out_path)
    if parent:
        os.makedirs(parent, exist_ok=True)
    tmp_path = f"{out_path}.tmp.{os.getpid()}"
    with open(tmp_path, "w", encoding="utf-8") as fh:
        json.dump(record, fh)
    os.replace(tmp_path, out_path)

    if print_json:
        sys.stdout.write("{}\n")
        sys.stdout.flush()

    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception:
        raise SystemExit(0)
