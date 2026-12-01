# Kadr — the code

Kadr for Windows since 2.0 (earlier Windows versions were C# and update themselves into this one: same file names,
same settings.json and history.json). It also builds and runs on macOS and Linux and is checked there on every push,
but those releases come from the Python + Qt version in `../qt`.

- `src/main.rs` — the tray app: hotkeys, the tray menu, notices, uploads, updates, recording.
- `src/overlay.rs`, `src/shapes.rs` — the capture window: selection, window snapping, magnifier, drawing tools.
- `src/capture_win.rs`, `src/capture_linux.rs` (X11, Wayland portal), `src/capture.rs` (macOS via xcap).
- `src/video_win.rs` (DXGI + Media Foundation + WASAPI), `src/video_mac.rs` (screencapture),
  `src/video_linux.rs` + `rec/` (kadr-rec, GStreamer, its own program so Kadr needs no video libraries),
  `src/rec_ui.rs` (the frame and the panel, kept out of the video).
- `src/ui.rs` — the settings and history windows (egui), run as `kadr --settings` / `kadr --history`.
- `src/upload.rs` (Catbox, ImgBB, Imgur, your own services, proxy), `src/updater.rs` (GitHub Releases, SHA-256),
  `src/instance.rs` (one copy at a time), `src/settings.rs`, `src/history.rs`, `src/i18n.rs` (texts from
  `../qt/kadr/lang.json` and `lang-extra.json`).
- `packaging/` — Kadr.app + .dmg, .deb/.rpm/AppImage; the Windows installer is `../installer/windows/kadr.iss`.

## Build

    cargo build --release --workspace     # target/release/kadr(.exe) and kadr-rec

Windows with the GNU toolchain (no Visual Studio): put MSYS2's `mingw-w64-x86_64-binutils` on PATH and pass its
dlltool, e.g. `RUSTFLAGS="-C dlltool=C:\path\to\dlltool.exe"`; the trimmed one in rustup lacks an assembler and
programs built with it crash at start. The icon in Kadr.exe needs a resource compiler (MSVC's rc, or windres with
gcc). GitHub builds use MSVC and need nothing extra.

Linux needs pkg-config, libssl, libwayland, libxkbcommon and libgstreamer1.0-dev (see the workflow). Builds on
Ubuntu 22.04 run on newer systems too.

## Checks

- `kadr --upload-test file.png Catbox` uploads one file and prints the link;
- `kadr --capture-test shot.png` grabs the screens and saves the first;
- `kadr --record-test out.mp4 3 [x y w h] [sys] [mic]` records; on Windows `kadr --video-check out.mp4` decodes it
  and reports frames, length, sound and brightness;
- `KADR_SELFTEST=dir` opens the overlay once and exits; `KADR_NO_UPLOAD=1` makes every upload fail (for scripted
  tests on a real desktop); `KADR_UPDATE_TEST=http://127.0.0.1:port` points the updater at a stand-in for GitHub.
