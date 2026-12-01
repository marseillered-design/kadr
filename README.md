<div align="center">

<img src="icons/kadr-256.png" width="112" alt="Kadr">

# Kadr

**Screenshots and screen recordings for Windows, macOS and Linux — and you choose where they go.**<br>
Select an area, mark it up, and the link is on your clipboard a second later. Free, no account, no ads.<br>
One small program written in Rust: a few megabytes, starts at once, takes little memory.

[![download](https://img.shields.io/github/v/release/marseillered-design/kadr?label=download&color=0a84ff)](https://github.com/marseillered-design/kadr/releases/latest)
[![downloads](https://img.shields.io/github/downloads/marseillered-design/kadr/total?label=downloads&color=2ea043)](https://github.com/marseillered-design/kadr/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/marseillered-design/kadr/build.yml?branch=main&label=CI)](https://github.com/marseillered-design/kadr/actions/workflows/build.yml)
[![Windows · macOS · Linux](https://img.shields.io/badge/Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-555)](#download)
[![written in Rust](https://img.shields.io/badge/written%20in-Rust-dea584)](rust)
[![7](https://img.shields.io/badge/languages-7-8957e5)](#how-to-use)
[![MIT](https://img.shields.io/badge/license-MIT-orange)](LICENSE)

<br>

<img src="docs/demo.png" width="860" alt="Kadr: an area selected, with an arrow, a frame, numbered steps, a highlighted line and a pixelated e-mail; the tools on the right, upload / copy / save below, and the &quot;Link copied&quot; notice">

[Download](#download) · [How to use](#how-to-use) · [Make it your own](CUSTOMIZING.md) · [Questions and ideas](https://github.com/marseillered-design/kadr/issues)

</div>

> [!CAUTION]
> ### Kadr is free. Never pay for it.
> Kadr is free and open source, and it always will be. The only official place to get it is the [Releases page](https://github.com/marseillered-design/kadr/releases/latest) of this project.
> If someone sold Kadr to you, you were scammed: ask them for a refund, and report the seller where you bought it.

## What it does

- **Screenshot in one key** — Shift+PageUp (⌘⇧2 on a Mac). Click a window to take exactly that window, or drag an area.
- **Mark it up** — pen, line, arrow, rectangle, oval, highlighter, text, numbered steps, and pixelate / blur to hide private data.
- **Share it** — upload to Catbox or ImgBB (no account needed) or to your own server: the link is copied at once. Or copy, save as PNG/JPG, print.
- **Record the screen** — Shift+PageDown: a video of an area or a window, with your microphone (and the computer's sound on Windows and Linux).
- **Small and private** — no account, no telemetry; history and settings stay on your computer. Updates itself from this page.
- **7 languages** — English, Russian, Ukrainian, German, French, Spanish, Italian.

## Download

| System | Download |
|---|---|
| Windows 10 / 11 | [**Kadr-Setup-Windows.exe**](https://github.com/marseillered-design/kadr/releases/latest/download/Kadr-Setup-Windows.exe) — installer, no administrator password<br>[Kadr.exe](https://github.com/marseillered-design/kadr/releases/latest/download/Kadr.exe) — without installing |
| macOS · Apple Silicon (M1–M4) | [**Kadr-macOS-AppleSilicon.dmg**](https://github.com/marseillered-design/kadr/releases/latest/download/Kadr-macOS-AppleSilicon.dmg) |
| macOS · Intel | [**Kadr-macOS-Intel.dmg**](https://github.com/marseillered-design/kadr/releases/latest/download/Kadr-macOS-Intel.dmg) |
| Ubuntu · Debian · Mint | [**Kadr-Linux-amd64.deb**](https://github.com/marseillered-design/kadr/releases/latest/download/Kadr-Linux-amd64.deb) |
| Fedora · openSUSE | [**Kadr-Linux-x86_64.rpm**](https://github.com/marseillered-design/kadr/releases/latest/download/Kadr-Linux-x86_64.rpm) |
| Any Linux | [**Kadr-Linux-x86_64.AppImage**](https://github.com/marseillered-design/kadr/releases/latest/download/Kadr-Linux-x86_64.AppImage) — runs without installing |

All files are on the [latest release](https://github.com/marseillered-design/kadr/releases/latest). Kadr updates itself after that.

**Windows** — run the installer; it needs no administrator password. Kadr is not signed with a paid certificate, so Windows may show “Windows protected your PC” the first time: click **More info → Run anyway**.

**macOS** — open the .dmg and drag **Kadr** onto **Applications**. If macOS won’t open it the first time: **System Settings → Privacy & Security → Open Anyway**. On the first screenshot macOS asks for **Screen Recording** access: turn Kadr on and restart it. Kadr lives in the menu bar.

**Linux** — double-click the .deb or .rpm and choose **Install**; Kadr appears in your app menu. On GNOME the tray icon needs the AppIndicator extension (Ubuntu has it already). On Wayland programs can't catch keys themselves: on GNOME Kadr adds its shortcuts to the system settings; elsewhere Settings shows the command to bind.

## How to use

- **Shift+PageUp** selects an area (**⌘⇧2** on a Mac). You can choose any key combination you like in Settings. The window under the cursor is highlighted: a click takes exactly that window, a click on the desktop takes the whole screen. A magnifier next to the cursor shows the pixels, coordinates and colour.
- Tools on the right: pen (P), line (L), arrow (A), rectangle (R), ellipse (E), highlighter (M), text (T), numbered steps 1-2-3 (N), pixelate (B) and blur (U) to hide private data, colour, undo (Ctrl+Z). The mouse wheel changes the thickness and text size. Hold Shift for straight lines and squares.
- Below the selection: **upload** (Ctrl+D) — the arrow next to it lets you pick where to upload; **copy** (Ctrl+C or Enter); **save** (Ctrl+S); **print** (Ctrl+P); **close** (Esc).
- **Screen recording:** **Shift+PageDown** — select an area or click a window, switch the computer sound and the microphone on or off, press **Record** (Enter). A small bar next to the area shows the time and has stop and discard (and pause on Windows and Linux); the bar and the red outline never appear in the video. Press Shift+PageDown again to stop. The video goes to the Videos folder; the notice plays it, shows it in its folder or uploads it. Frames per second, folder and key in Settings → Screen recording.
  - **Windows:** MP4 (H.264 + AAC) made by the encoder built into Windows, the picture straight from the video card.
  - **macOS:** made by macOS itself (`screencapture`, a .mov file) with the microphone; it can't pause or record the computer's sound.
  - **Linux:** made with GStreamer, which desktops already have: MP4, or WebM when the H.264 encoder isn't installed. On Wayland the system asks once which screen Kadr may record.
- Move the selection with the mouse or the arrow keys (Shift+arrows resize it); drag its corners and edges.
- After an upload the link is already on your clipboard, and a notice appears in the corner: click it to open the link, or use the copy button.
- Saving (Ctrl+S) shows a notice too: click it to open the picture, or use the folder button to show it in Explorer / Finder.
- The tray / menu-bar icon: take a screenshot, upload a picture from disk or from the clipboard, choose where to upload, upload history (with deletion from Imgur), settings.
- Languages: English, Russian, Ukrainian, German, French, Spanish, Italian — Settings → General → Language. Kadr starts in your system’s language.
- Screenshot format for saving and uploading: PNG, or JPG with a quality setting.
- Upload proxy: as in the system, none, or your own address with login and password (the password is stored encrypted).
- Success notices can be turned off; errors are always shown.
- **Updates itself:** Kadr checks GitHub Releases a minute after start and every 6 hours; a new version is downloaded, checked (SHA-256) and installed when Kadr is idle, then Kadr restarts. Turn it off in Settings; “Check for updates” is in the tray menu. (Linux .deb/.rpm ask for your password, so they install when you click the notice.)
- Windows: Kadr can add “Kadr (upload)” to the **Send to** menu — right-click a picture → Send to → Kadr.

## Where uploads go

**Catbox** — works right away: no account, no keys, links like `files.catbox.moe/abc123.png` don’t expire. This is the default.

**Imgur** — appears once a Client ID is built into the release (or set as `ImgurClientId` in settings.json, see [CUSTOMIZING.md](CUSTOMIZING.md)).

**ImgBB** — pictures up to 32 MB, the link points straight at the picture (`i.ibb.co/…`). Works right away: the key is built into the release. ImgBB does not take videos.

**Your own service** — Settings → Your own upload services → Add…: the address, the file field, and where the link is in the reply (`{json:data.url}`, `{response}`, `{regex:...}`). Ready-made ShareX `.sxcu` files can be imported as they are.

## Building

Kadr is one Rust program for all three systems, in [rust](rust/README.md): `cargo build --release --workspace` in `rust/`. Everything is built, checked and packaged on GitHub by `.github/workflows/build.yml`; a `vX.Y.Z` tag publishes the installers on Releases.

- **Installers:** Windows — `installer/windows/kadr.iss` (Inno Setup); macOS and Linux — `rust/packaging/`.
- **Icon and pictures:** `tools/draw_icon.py` draws every size into `icons/`; `tools/installer_art.py` and `tools/dmg_background.py` draw the installer pictures.

Versions up to 1.4 were written in C# (Windows) and Python + Qt (macOS, Linux); they are in the git history and update themselves into this one.

Settings and history: Windows `%APPDATA%\Kadr`, macOS `~/Library/Application Support/Kadr`, Linux `~/.config/kadr`.
