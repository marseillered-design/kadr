**Kadr** — screenshots and screen recordings for Windows, macOS and Linux, with drawing tools and upload to Catbox, ImgBB or your own service.

**New in 2.0.7 (Windows):** Kadr could quit right after signing in to Windows when a Kadr was still running in another session of the computer (another user, a disconnected or remote session): the "only one copy" check now works within your own session, as the earlier Windows version did. kadr.log notes each step of starting.

**New in 2.0.6 (Windows):** no red outline around the area while a video records (it was in the way when showing the screen in meetings); the tray icon gets a red dot instead, as long as the recording runs.

**New in 2.0.5 (Windows):** Kadr's tray icon could be missing after Windows started (the taskbar was not ready yet when Kadr started, and never said when it was): Kadr now checks a few times after it starts and puts the icon back. A small log (kadr.log next to the settings) notes starts and problems.

**New in 2.0.4 (Windows):** dark or light to match Windows — the bars, tips and lists of the capture window, the notices, the tray menu and the settings windows; or choose Light / Dark in Settings → General → Theme. A notice says when a screenshot was copied to the clipboard. Numbered steps can be made bigger or smaller after placing them: the mouse wheel over a step. The screen recording settings moved to the right column.

**New in 2.0.3 (Windows):** Kadr gives memory back after a screenshot, a recording or a notice — waiting in the tray it uses about 3–5 MB again, as the earlier Windows version did; the screenshot window itself needs 20 MB less.

**New in 2.0.1:** macOS and Linux are back on the version they had in 1.4 (Python + Qt); copies that updated to 2.0.0 there switch back by themselves. Windows stays on the new Rust version.

**New in 2.0.0 (Windows):** Kadr for Windows is a new program written in Rust. It does everything 1.4 did — drawing tools, window snapping, upload anywhere, history, proxy, screen recording, 7 languages — and adds print, choosing where to upload right on the screenshot bar, uploading a picture from disk or the clipboard from the tray, and buttons on the notices (copy the link, show in folder, upload a video). Settings and upload history carry over.

**New in 1.4.3:** lighter screen recording on Windows — the screen comes through the video card (about 20× cheaper than before) and frames that did not change are not encoded again, so recording a quiet screen uses much less CPU.

**New in 1.4.2:** a proper Windows installer — language, welcome, licence, choose the folder, Start menu folder, shortcuts and autostart, finish with "Launch". Remote desktops (RDP, AnyDesk, TeamViewer, virtual machines…) now get the screenshot key while their window is in front, so the screenshot tool on the other computer reacts instead of Kadr (Settings → General).

**New in 1.4.1:** simpler Settings — no key fields any more; services that work without sign-up are listed instead (Imgur appears once it has a key).

**New in 1.4.0: ImgBB.** Upload screenshots to ImgBB (pictures up to 32 MB, direct links `i.ibb.co/…`): choose it under “Upload to” or with the ▾ arrow on the screenshot bar.

**New in 1.3.1:** the recording hotkey has its own on/off switch (Settings → Screen recording), separate from the screenshot hotkey.

**New: screen recording on Windows.** Shift+PageDown → select an area → Record. Computer sound and microphone (each can be switched off), pause, stop, discard; MP4 is saved to Videos\Kadr and can be uploaded from the notice. Installed copies update themselves.

| System | Download |
|---|---|
| Windows 10/11 | `Kadr-Setup-Windows.exe` (or `Kadr.exe`, no installation) |
| macOS, Apple Silicon (M1–M4) | `Kadr-macOS-AppleSilicon.dmg` |
| macOS, Intel | `Kadr-macOS-Intel.dmg` |
| Ubuntu, Debian, Mint | `Kadr-Linux-amd64.deb` |
| Fedora, openSUSE | `Kadr-Linux-x86_64.rpm` |
| Any Linux, no installation | `Kadr-Linux-x86_64.AppImage` |

**Shift+PageUp** (⌘⇧2 on a Mac) selects an area — you can choose any key combination you like in Settings.

First launch: Kadr has no paid code signature. On Windows click **More info → Run anyway**; on macOS open **System Settings → Privacy & Security → Open Anyway**, then allow **Screen Recording**.

Kadr updates itself to new releases (Settings → Update automatically).

Open source (MIT) — [make it your own](https://github.com/marseillered-design/kadr/blob/main/CUSTOMIZING.md).

Full description: [README](https://github.com/marseillered-design/kadr#readme)
