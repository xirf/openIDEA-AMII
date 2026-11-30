# OpenIDEA AMII

AMII (Anime Meme IDE Integration) for OpenIDEA — MIKU emotional reactions, floating meme overlays, and AI tool hooks packaged as a sandboxed Rust/WASM plugin.

## Language

**Session**:
Single-turn stateful coordinator owning MIKU's mood, persisted overrides, timers, active overlay state, and hook watch lifecycle behind one transactional load-handle-save seam.
_Avoid_: Store, MikuController, runtime bag

**MIKU**:
The emotional state machine that derives a Mood from IDE, diagnostic, VCS, idle, and hook events.
_Avoid_: personality engine, mood manager

**Mood**:
One of 14 discrete emotional states displayed in the status bar and used to select meme categories.
_Avoid_: emotion state, status

**Meme**:
A visual image or GIF, optionally paired with audio, from the AMII public catalog or custom local storage shown to the user.
_Avoid_: asset, gif, visual

**Overlay Stage**:
The non-focusing floating web frame (`stage`) anchored at one of 9 screen positions while `plugin.xirf.amii.showing` holds.
_Avoid_: popup, banner, widget

**Hook Event**:
A normalized external event written to `hook_event.json` by an AI tool (`agy`, `claude`, `codex`) or CLI script and evaluated against the event and command whitelists.
_Avoid_: webhook, notification payload

**Discreet Mode**:
Mutes automatic meme popups while continuing to track and persist MIKU's mood and timestamps; explicit manual actions (`Show Random`, `Show Previous`, `Preview`, `Test Hook`) still display.
_Avoid_: silent mode, snooze

**Minimal Mode**:
Replaces automatic floating overlays with lightweight IDE notification balloons while preserving mood tracking.
_Avoid_: compact mode
