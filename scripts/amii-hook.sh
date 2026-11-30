#!/bin/sh
# Zero-dependency POSIX sh hook forwarder for OpenIDEA AMII.
# Forwards raw AI tool payloads (agy, claude, codex) or CLI flags into JSONL lines
# inside `hook_event.json` for Rust-side normalization in OpenIDEA AMII.

RAW_PAYLOAD=""
ARG_SOURCE=""
ARG_EVENT=""
ARG_CMD=""
ARG_EXIT=""
ARG_OUTCOME=""
ARG_CATEGORY=""
ARG_TITLE=""
ARG_CWD=""
ARG_OUT=""
JSON_STDOUT=0

while [ $# -gt 0 ]; do
  case "$1" in
    --source)
      ARG_SOURCE="${2-}"
      shift 2 2>/dev/null || shift
      ;;
    --event)
      ARG_EVENT="${2-}"
      shift 2 2>/dev/null || shift
      ;;
    --cmd)
      ARG_CMD="${2-}"
      shift 2 2>/dev/null || shift
      ;;
    --exit)
      ARG_EXIT="${2-}"
      shift 2 2>/dev/null || shift
      ;;
    --outcome)
      ARG_OUTCOME="${2-}"
      shift 2 2>/dev/null || shift
      ;;
    --category)
      ARG_CATEGORY="${2-}"
      shift 2 2>/dev/null || shift
      ;;
    --title)
      ARG_TITLE="${2-}"
      shift 2 2>/dev/null || shift
      ;;
    --cwd)
      ARG_CWD="${2-}"
      shift 2 2>/dev/null || shift
      ;;
    --out)
      ARG_OUT="${2-}"
      shift 2 2>/dev/null || shift
      ;;
    --json-stdout)
      JSON_STDOUT=1
      shift
      ;;
    -*)
      shift
      ;;
    *)
      if [ -z "$RAW_PAYLOAD" ]; then
        case "$1" in
          \{*) RAW_PAYLOAD="$1" ;;
        esac
      fi
      shift
      ;;
  esac
done

if [ -z "$RAW_PAYLOAD" ] && [ ! -t 0 ]; then
  RAW_PAYLOAD=$(cat 2>/dev/null || true)
fi

if [ -n "$ARG_OUT" ]; then
  case "$ARG_OUT" in
    "~"|"~/"*)
      OUT_PATH="${HOME}${ARG_OUT#\~}"
      ;;
    *)
      OUT_PATH="$ARG_OUT"
      ;;
  esac
else
  SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" 2>/dev/null && pwd)
  if [ -n "$SCRIPT_DIR" ]; then
    OUT_PATH="$SCRIPT_DIR/hook_event.json"
  else
    OUT_PATH="hook_event.json"
  fi
fi

RAW_FLAT=$(printf '%s' "$RAW_PAYLOAD" | tr '\r\n' '  ' | sed 's/^[[:space:]]*//; s/[[:space:]]*$//')

PRINT_JSON=$JSON_STDOUT
if [ "$PRINT_JSON" -eq 0 ] && [ -n "$RAW_FLAT" ]; then
  case "$RAW_FLAT" in
    *'"hookEventName"'*|*'"toolCall"'*|*'"terminationReason"'*)
      PRINT_JSON=1
      ;;
  esac
fi

EVENT_ID="$(date +%s 2>/dev/null || printf '0')-$$"

json_escape() {
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g' | tr '\r\n\t' '   '
}

LINE="{\"_amiiId\":\"$(json_escape "$EVENT_ID")\""

if [ -n "$ARG_SOURCE" ]; then
  LINE="$LINE,\"_amiiSource\":\"$(json_escape "$ARG_SOURCE")\""
fi
if [ -n "$ARG_EVENT" ]; then
  LINE="$LINE,\"_amiiEvent\":\"$(json_escape "$ARG_EVENT")\""
fi
if [ -n "$ARG_CMD" ]; then
  LINE="$LINE,\"_amiiCommand\":\"$(json_escape "$ARG_CMD")\""
fi
if [ -n "$ARG_EXIT" ]; then
  case "$ARG_EXIT" in
    -[0-9]*|[0-9]*)
      case "${ARG_EXIT#-}" in
        ''|*[!0-9]*) ;;
        *) LINE="$LINE,\"_amiiExitCode\":$ARG_EXIT" ;;
      esac
      ;;
  esac
fi
if [ -n "$ARG_OUTCOME" ]; then
  LINE="$LINE,\"_amiiOutcome\":\"$(json_escape "$ARG_OUTCOME")\""
fi
if [ -n "$ARG_CATEGORY" ]; then
  LINE="$LINE,\"_amiiCategory\":\"$(json_escape "$ARG_CATEGORY")\""
fi
if [ -n "$ARG_TITLE" ]; then
  LINE="$LINE,\"_amiiTitle\":\"$(json_escape "$ARG_TITLE")\""
fi
if [ -n "$ARG_CWD" ]; then
  LINE="$LINE,\"_amiiCwd\":\"$(json_escape "$ARG_CWD")\""
fi

case "$RAW_FLAT" in
  \{*\})
    LINE="$LINE,\"_amiiRaw\":$RAW_FLAT"
    ;;
esac

LINE="$LINE}"

OUT_DIR=$(dirname -- "$OUT_PATH")
if [ -n "$OUT_DIR" ] && [ "$OUT_DIR" != "." ]; then
  mkdir -p "$OUT_DIR" 2>/dev/null || true
fi

LOCK_DIR="${OUT_PATH}.lock"
TMP_PATH=""
HAVE_LOCK=0

cleanup() {
  if [ -n "$TMP_PATH" ] && [ -f "$TMP_PATH" ]; then
    rm -f "$TMP_PATH" 2>/dev/null || true
  fi
  if [ "$HAVE_LOCK" -eq 1 ]; then
    rmdir "$LOCK_DIR" 2>/dev/null || true
  fi
}
trap cleanup EXIT HUP INT TERM

ATTEMPTS=0
while [ "$ATTEMPTS" -lt 40 ]; do
  if mkdir "$LOCK_DIR" 2>/dev/null; then
    HAVE_LOCK=1
    break
  fi
  ATTEMPTS=$((ATTEMPTS + 1))
  sleep 0.01 2>/dev/null || break
done

printf '%s\n' "$LINE" >> "$OUT_PATH" 2>/dev/null || true

LINES=$(wc -l < "$OUT_PATH" 2>/dev/null || printf '0')
LINES=$(printf '%s' "$LINES" | tr -dc '0-9')
if [ -n "$LINES" ] && [ "$LINES" -gt 32 ] 2>/dev/null; then
  TMP_PATH="${OUT_PATH}.tmp.$$"
  if tail -n 16 "$OUT_PATH" > "$TMP_PATH" 2>/dev/null; then
    cat "$TMP_PATH" > "$OUT_PATH" 2>/dev/null || true
  fi
  rm -f "$TMP_PATH" 2>/dev/null || true
  TMP_PATH=""
fi

if [ "$PRINT_JSON" -eq 1 ]; then
  printf '{}\n'
fi

exit 0
