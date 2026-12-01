## In the code

Kadr is one Rust program for Windows, macOS and Linux, in `rust/`. Build it with `cargo build --release --workspace`
(see [rust/README.md](rust/README.md) for what each system needs).

| You want to change | Where (`rust/src/`) |
|---|---|
| Built-in colours | `settings.rs` → `palette()` |
| Default hotkeys | `settings.rs` → `Settings::default()` (screenshot), `video_value()` (video) |
| Tool letters (P, L, A…) | `overlay.rs` → `key()` |
| How a tool draws / a new tool | `shapes.rs` |
| Toolbar buttons and icons | `overlay.rs` → `layout()`, `paint()`; icons in `gfx.rs` → `icon()` and `shapes.rs` → `draw_tool_icon()` |
| Built-in upload services | `upload.rs` |
| Notices in the corner | `toast.rs` |
| Settings and history windows | `ui.rs` (egui) |
| Screen capture | `capture_win.rs`, `capture_linux.rs`, `capture.rs` (macOS) |
| Screen recording | `video_win.rs`, `video_mac.rs`, `video_linux.rs` + `rust/rec/` (the Linux recorder) |
| Texts in 7 languages | `rust/lang.json` and `rust/lang-extra.json` (one row per text, keyed by the Russian text) |
| App icon | `tools/draw_icon.py` draws every size into `icons/` |

Checks you can run after a change:

- `kadr --capture-test shot.png` grabs the screens and saves the first;
- `kadr --record-test out.mp4 3 [x y w h] [sys] [mic]` records three seconds (and on Windows `kadr --video-check out.mp4` decodes it);
- `kadr --upload-test picture.png Catbox` uploads one file and prints the link.

## Your own installers

Fork the repository on GitHub. Every push builds everything on GitHub’s servers (`.github/workflows/build.yml`); pushing a tag such as `v2.1.0` publishes the Windows installer, the macOS `.dmg` files and the Linux `.deb`, `.rpm` and AppImage on your fork’s Releases page.

## Releasing a fix

Commit the fix and push a new tag, e.g. `git tag -a v2.0.1 -m "…" && git push origin v2.0.1`. GitHub builds and publishes the release; installed copies of Kadr find it within 6 hours (or at the next start) and update themselves. Builds made anywhere else are version `0.0.0-dev` and never update themselves.

## Sharing changes back

Improvements are welcome: open an issue or a pull request. Please add the texts for all 7 languages.
