# Kadr in Rust

One program for Windows, macOS and Linux that will replace both current versions (`src/`, C# for Windows,
and `qt/`, Python + Qt for macOS and Linux) once it can do everything they do. Until then they keep shipping.

Stage 1 (done): tray icon and menu, the screenshot hotkey from settings.json, a frozen picture of every monitor,
the selection overlay (dimming, grips, window under the cursor, magnifier, action bar, arrow keys), copy, save
(PNG/JPG), upload (Catbox, ImgBB, Imgur, your own ShareX-style services), notices, the 7 languages of
`qt/kadr/lang.json`, the same settings.json as the other versions.

Stage 2 (done): drawing tools beside the selection (pen, line, arrow, rectangle, oval, highlighter, text, numbered
steps, pixelate, blur; colour palette, size with the mouse wheel, Ctrl+Z, tool letters P L A R E M T N B U), one
copy at a time (a second launch asks the running one for a screenshot), the settings and upload history windows
(egui, their own process: `kadr --settings`, `kadr --history`; same history.json as the other versions), start
with the system, and Linux capture in pure Rust: X11 directly, Wayland through the desktop's screenshot portal.

Stage 3: self-update from GitHub Releases (src/updater.rs; the same file names and install methods as the other
versions, so their installed copies update into this one), uploading files given on the command line ("Send to"),
icon and version details in Kadr.exe, packages built in CI (packaging/: Windows installer from
installer/windows/kadr.iss, Kadr.app + .dmg, .deb/.rpm/AppImage), and video on Windows (src/video_win.rs: DXGI
duplication or GDI, unchanged frames skipped, Media Foundation H.264/AAC MP4, WASAPI computer sound + microphone;
src/rec_ui.rs: the red frame and the pause/stop/delete panel, kept out of the video; Shift+PageDown, the video
section in settings). Left: video on macOS and Linux, then the releases switch over.

## Build

    cargo build --release        # target/release/kadr(.exe), about 7.5 MB on Windows

Windows with the GNU toolchain (no Visual Studio): put MSYS2's `mingw-w64-x86_64-binutils` on PATH and pass its
dlltool, e.g. `RUSTFLAGS="-C dlltool=C:\path\to\dlltool.exe"`; the trimmed one in rustup lacks an assembler and
programs built with it crash at start. GitHub builds use MSVC and need nothing extra.

Linux needs: pkg-config, libssl, libwayland, libxkbcommon (see the workflow). Builds on Ubuntu 22.04 run on newer systems too.

Checks: `kadr --upload-test file.png Catbox` prints the link; `kadr --capture-test shot.png` grabs the screens and
saves the first; `kadr --record-test out.mp4 3 [x y w h] [sys] [mic]` records and `kadr --video-check out.mp4`
decodes it and reports frames, length, sound and brightness (Windows); `KADR_SELFTEST=dir` opens the overlay once.
