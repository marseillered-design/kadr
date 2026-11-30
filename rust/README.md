# Kadr in Rust

One program for Windows, macOS and Linux that will replace both current versions (`src/`, C# for Windows,
and `qt/`, Python + Qt for macOS and Linux) once it can do everything they do. Until then they keep shipping.

Stage 1 (done): tray icon and menu, the screenshot hotkey from settings.json, a frozen picture of every monitor,
the selection overlay (dimming, grips, window under the cursor, magnifier, action bar, arrow keys), copy, save
(PNG/JPG), upload (Catbox, ImgBB, Imgur, your own ShareX-style services), notices, the 7 languages of
`qt/kadr/lang.json`, the same settings.json as the other versions.

Next: drawing tools, settings window, history, single instance, own X11/Wayland capture on Linux (xcap needs
PipeWire 1.x, so the Linux build needs Ubuntu 24.04 or newer for now), installers, self-update, video.

## Build

    cargo build --release        # target/release/kadr(.exe), about 2.6 MB on Windows

Windows with the GNU toolchain (no Visual Studio): put MSYS2's `mingw-w64-x86_64-binutils` on PATH and pass its
dlltool, e.g. `RUSTFLAGS="-C dlltool=C:\path\to\dlltool.exe"`; the trimmed one in rustup lacks an assembler and
programs built with it crash at start. GitHub builds use MSVC and need nothing extra.

Linux needs: pkg-config, libxcb, libxkbcommon, libwayland, libdbus, libssl, libpipewire (see the workflow).

Checks: `kadr --upload-test file.png Catbox` prints the link; `KADR_SELFTEST=dir` opens the overlay once and exits.
