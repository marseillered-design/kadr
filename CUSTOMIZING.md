## In the code

Kadr has two versions with the same features:

- `rust/` — Windows (Rust). Build with `cargo build --release` in `rust/` (see [rust/README.md](rust/README.md)).
- `qt/kadr/` — macOS and Linux (Python + Qt, PySide6). Run from source with `python -m kadr` in `qt/`.

| You want to change | Windows (`rust/src/`) | macOS / Linux (`qt/kadr/`) |
|---|---|---|
| Built-in colours | `settings.rs` → `palette()` | `overlay.py` → `COLORS` |
| Default hotkey | `settings.rs` → `Settings::default()` | `settings.py` → `default_hotkey()` |
| Tool letters (P, L, A…) | `overlay.rs` → `key()` | `overlay.py` → `key()` |
| How a tool draws / a new tool | `shapes.rs` | `shapes.py` |
| Toolbar buttons and icons | `overlay.rs` → `layout()`, `paint()`; `gfx.rs` → `icon()` | `overlay.py` → `layout()`, `draw_icon()` |
| Built-in upload services | `upload.rs` | `uploader.py` |
| Notices in the corner | `toast.rs` | `toast.py` |
| Settings and history windows | `ui.rs` | `dialogs.py` |
| Texts in 7 languages | `qt/kadr/lang.json` (shared; Rust-only texts in `rust/lang-extra.json`) | `lang.json`; Mac/Linux-only texts in `i18n.py` |
| App icon | `qt/tools/draw_icon.py` draws every size into `icons/` | same |

Checks you can run after a change:

- Windows: `kadr --capture-test shot.png`, `kadr --record-test out.mp4 3` and `kadr --video-check out.mp4`, `kadr --upload-test picture.png Catbox`.
- macOS / Linux: `python -m kadr --render-test out` (pictures) and `python -m kadr --paint-check` (simulates the mouse and makes sure nothing is left behind on screen).

## Your own installers

Fork the repository on GitHub. Every push builds everything on GitHub’s servers (`.github/workflows/build.yml`); pushing a tag such as `v2.1.0` publishes the Windows installer, the macOS `.dmg` files and the Linux `.deb`, `.rpm` and AppImage on your fork’s Releases page.

## Releasing a fix

Commit the fix and push a new tag, e.g. `git tag -a v2.0.1 -m "…" && git push origin v2.0.1`. GitHub builds and publishes the release; installed copies of Kadr find it within 6 hours (or at the next start) and update themselves. Builds made anywhere else are version `0.0.0-dev` and never update themselves.

## Sharing changes back

Improvements are welcome: open an issue or a pull request. Please keep both versions in step and add the texts for all 7 languages.
