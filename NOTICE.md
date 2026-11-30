# Third-Party Notices and Attribution

This project (**AMII — Anime Meme IDE Integration for OpenIDEA**) is an OpenIDEA port
inspired by and derived from:

1. **[ani-memes/AMII](https://github.com/ani-memes/AMII)** (Apache License 2.0)
   Created and maintained by **[Unthrottled](https://github.com/Unthrottled)** and the
   `ani-memes` team — original JetBrains plugin concept, MIKU personality state machine
   design, meme asset categories, and the public AMII asset catalog
   (`amii.api.unthrottled.io` / `amii.assets.unthrottled.io`).

2. **[xirf/amii-vscode](https://github.com/xirf/amii-vscode)** (MIT License)
   VS Code port by **xirf** — TypeScript MIKU emotion core, sidebar/dashboard UI design,
   overlay anchor & dismissal behavior, and cat-ear mascot icon artwork.

## Assets & Implementation

- The SVG icons in `icons/icon.svg`, `icons/icon_dark.svg`, and `icons/amii-toolwindow.svg`
  are adapted from `xirf/amii-vscode/media/amii-sidebar.svg` with explicit inline colors
  for OpenIDEA's SVG sanitizer.
- The Rust / WebAssembly plugin source under `src/` and the sandboxed web views under `web/`
  are an original port targeting the OpenIDEA Plugin API (`openidea:plugin@1.18.0`).
