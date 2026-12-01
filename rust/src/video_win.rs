//! Screen recording on Windows, the same way the C# version does it, all with parts of Windows itself:
//! - the picture: DXGI Desktop Duplication (the video card hands over the desktop, and only when it changed),
//!   or GDI BitBlt when the area spans monitors or a monitor is rotated; the mouse pointer is drawn on top;
//! - unchanged frames are skipped (comparing is far cheaper than encoding), one per second still goes in;
//! - the file: Media Foundation's sink writer, H.264 + AAC in MP4;
//! - the sound: WASAPI, the computer's sound (loopback) and/or the microphone, converted by Windows to 48 kHz
//!   stereo float and mixed against one clock that stops while paused.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, HSTRING};
use windows::Win32::Foundation::{HMODULE, POINT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, HCURSOR, HICON, ICONINFO};

pub const AUDIO_RATE: u32 = 48000;
pub const CAN_PAUSE: bool = true;
const CHANNELS: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// The monitor the area is on and its scale (used on Linux and macOS).
    pub mon: (i32, i32, i32, i32),
    pub scale: f32,
}

/// What a finished (or broken) recording left.
#[derive(Debug)]
pub struct Result {
    pub path: PathBuf,
    pub error: Option<String>,
    pub duration: Duration,
    pub thumb: Option<image::RgbaImage>,
}

struct Shared {
    stopping: AtomicBool,
    paused: AtomicBool,
    /// The recording clock in 100 ns units, stopped while paused.
    clock: Mutex<Clock>,
    error: Mutex<Option<String>>,
    frames: AtomicU64,
    unchanged: AtomicU64,
}

struct Clock {
    total: Duration,
    since: Option<Instant>,
}

impl Clock {
    fn ticks(&self) -> i64 {
        let d = self.total + self.since.map(|s| s.elapsed()).unwrap_or_default();
        (d.as_nanos() / 100) as i64
    }
}

impl Shared {
    fn ticks(&self) -> i64 {
        self.clock.lock().unwrap().ticks()
    }
    fn fail(&self, e: String) {
        let mut err = self.error.lock().unwrap();
        if err.is_none() {
            *err = Some(e);
        }
        self.stopping.store(true, Ordering::SeqCst);
    }
}

pub struct Recorder {
    pub path: PathBuf,
    pub sys_on: bool,
    pub mic_on: bool,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<Option<image::RgbaImage>>>,
}

impl Recorder {
    /// Opens the devices and the file and starts; Err when the file cannot be started.
    pub fn start(area: Area, path: PathBuf, fps: u32, sys: bool, mic: bool) -> std::result::Result<Recorder, String> {
        // H.264 wants even sizes and at most 4096 pixels across: bigger areas are scaled down to fit 3840 × 2160
        let area = Area { w: (area.w & !1).max(2), h: (area.h & !1).max(2), ..area };
        let k = (3840.0 / area.w as f64).min(2160.0 / area.h as f64).min(1.0);
        let out = (((area.w as f64 * k) as i32 & !1).max(2), ((area.h as f64 * k) as i32 & !1).max(2));
        let fps = fps.clamp(5, 60);
        let shared = Arc::new(Shared {
            stopping: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            clock: Mutex::new(Clock { total: Duration::ZERO, since: None }),
            error: Mutex::new(None),
            frames: AtomicU64::new(0),
            unchanged: AtomicU64::new(0),
        });
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let (tx, rx) = std::sync::mpsc::channel::<std::result::Result<(bool, bool), String>>();
        let sh = shared.clone();
        let p = path.clone();
        // the encoder lives on this thread from start to finish (Media Foundation wants that)
        let thread = std::thread::Builder::new()
            .name("Kadr video".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let sys_src = if sys { AudioSource::open(true) } else { None };
                let mic_src = if mic { AudioSource::open(false) } else { None };
                let writer = match Mp4Writer::new(&p, out.0 as u32, out.1 as u32, fps, sys_src.is_some() || mic_src.is_some()) {
                    Ok(w) => Arc::new(w),
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return None;
                    }
                };
                let _ = tx.send(Ok((sys_src.is_some(), mic_src.is_some())));
                let audio = if writer.audio.is_some() {
                    let (w, s) = (writer.clone(), sh.clone());
                    std::thread::Builder::new().name("Kadr audio".into()).spawn(move || audio_loop(&s, &w, sys_src, mic_src)).ok()
                } else {
                    None
                };
                let thumb = video_loop(&sh, &writer, area, out, fps);
                if let Some(a) = audio {
                    let _ = a.join();
                }
                {
                    let mut c = sh.clock.lock().unwrap();
                    if let Some(s) = c.since.take() {
                        c.total += s.elapsed();
                    }
                }
                if sh.error.lock().unwrap().is_none() {
                    if let Err(e) = writer.finish() {
                        sh.fail(e);
                    }
                }
                thumb
            })
            .map_err(|e| e.to_string())?;
        match rx.recv() {
            Ok(Ok((sys_on, mic_on))) => Ok(Recorder { path, sys_on, mic_on, shared, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                let _ = std::fs::remove_file(&path);
                Err(e)
            }
            Err(_) => Err("recording thread ended".into()),
        }
    }

    pub fn elapsed(&self) -> Duration {
        Duration::from_nanos(self.shared.ticks() as u64 * 100)
    }

    pub fn paused(&self) -> bool {
        self.shared.paused.load(Ordering::SeqCst)
    }

    pub fn set_paused(&mut self, p: bool) {
        if self.shared.paused.swap(p, Ordering::SeqCst) == p {
            return;
        }
        let mut c = self.shared.clock.lock().unwrap();
        if p {
            if let Some(s) = c.since.take() {
                c.total += s.elapsed();
            }
        } else {
            c.since = Some(Instant::now());
        }
    }

    /// Broke by itself (disk full, encoder error)?
    pub fn failed(&mut self) -> bool {
        self.shared.error.lock().unwrap().is_some()
    }

    /// (frames, of them skipped as unchanged)
    pub fn counts(&self) -> (u64, u64) {
        (self.shared.frames.load(Ordering::Relaxed), self.shared.unchanged.load(Ordering::Relaxed))
    }

    /// Stops and finishes the file (blocks for a moment).
    pub fn stop(mut self) -> Result {
        self.shared.stopping.store(true, Ordering::SeqCst);
        let thumb = self.thread.take().and_then(|t| t.join().ok()).flatten();
        Result { path: self.path.clone(), error: self.shared.error.lock().unwrap().clone(), duration: self.elapsed(), thumb }
    }
}

// ---------------- the file ----------------

struct Mp4Writer {
    writer: IMFSinkWriter,
    video: u32,
    audio: Option<u32>,
    width: u32,
    height: u32,
    lock: Mutex<()>,
}

// the sink writer is free-threaded; writes are serialised by `lock`
unsafe impl Send for Mp4Writer {}
unsafe impl Sync for Mp4Writer {}

fn media_type(major: GUID, sub: GUID) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &major)?;
        t.SetGUID(&MF_MT_SUBTYPE, &sub)?;
        Ok(t)
    }
}

fn pack(hi: u32, lo: u32) -> u64 {
    (hi as u64) << 32 | lo as u64
}

impl Mp4Writer {
    fn new(path: &std::path::Path, width: u32, height: u32, fps: u32, audio: bool) -> std::result::Result<Mp4Writer, String> {
        let r = (|| -> windows::core::Result<Mp4Writer> {
            unsafe {
                MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
                let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, None)?;
                // H.264: about 0.1 bit per pixel; screens compress well, so this is sharp for text
                let bitrate = ((width as f64 * height as f64 * fps as f64 * 0.1) as u32).clamp(1_500_000, 24_000_000);
                let v_out = media_type(MFMediaType_Video, MFVideoFormat_H264)?;
                v_out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
                v_out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                v_out.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
                v_out.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
                v_out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
                v_out.SetUINT32(&MF_MT_MPEG2_PROFILE, 100)?; // High
                let video = writer.AddStream(&v_out)?;
                let v_in = media_type(MFMediaType_Video, MFVideoFormat_RGB32)?;
                v_in.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                v_in.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
                v_in.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
                v_in.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
                v_in.SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)?; // positive: top row first
                writer.SetInputMediaType(video, &v_in, None)?;
                let mut audio_stream = None;
                if audio {
                    let a_out = media_type(MFMediaType_Audio, MFAudioFormat_AAC)?;
                    a_out.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    a_out.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_RATE)?;
                    a_out.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS)?;
                    a_out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24000)?; // 192 kbit/s
                    let a = writer.AddStream(&a_out)?;
                    let a_in = media_type(MFMediaType_Audio, MFAudioFormat_PCM)?;
                    a_in.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    a_in.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_RATE)?;
                    a_in.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS)?;
                    a_in.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, CHANNELS * 2)?;
                    a_in.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AUDIO_RATE * CHANNELS * 2)?;
                    writer.SetInputMediaType(a, &a_in, None)?;
                    audio_stream = Some(a);
                }
                writer.BeginWriting()?;
                Ok(Mp4Writer { writer, video, audio: audio_stream, width, height, lock: Mutex::new(()) })
            }
        })();
        r.map_err(|e| {
            // no H.264 encoder: Windows "N" editions without the Media Feature Pack
            if e.code().0 as u32 == 0x8007_007E || e.code().0 as u32 == 0xC00D_5212 {
                "Нужен «Пакет дополнительных компонентов мультимедиа» (Media Feature Pack): Параметры → Приложения → Дополнительные компоненты.".to_string()
            } else {
                e.message().to_string()
            }
        })
    }

    fn write(&self, stream: u32, data: &[u8], time: i64, duration: i64) -> windows::core::Result<()> {
        unsafe {
            let buf = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut dst: *mut u8 = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
            buf.Unlock()?;
            buf.SetCurrentLength(data.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(time)?;
            s.SetSampleDuration(duration)?;
            let _g = self.lock.lock().unwrap();
            self.writer.WriteSample(stream, &s)
        }
    }

    /// One frame: top-down BGRA rows; time and duration in 100 ns units.
    fn frame(&self, pixels: &[u8], time: i64, duration: i64) -> std::result::Result<(), String> {
        debug_assert_eq!(pixels.len(), (self.width * self.height * 4) as usize);
        self.write(self.video, pixels, time, duration).map_err(|e| e.message().to_string())
    }

    /// Interleaved 16-bit stereo samples.
    fn sound(&self, pcm: &[i16], time: i64) -> std::result::Result<(), String> {
        let Some(a) = self.audio else { return Ok(()) };
        let frames = (pcm.len() / CHANNELS as usize) as i64;
        let bytes = unsafe { std::slice::from_raw_parts(pcm.as_ptr() as *const u8, pcm.len() * 2) };
        self.write(a, bytes, time, frames * 10_000_000 / AUDIO_RATE as i64).map_err(|e| e.message().to_string())
    }

    /// Writes the end of the file; without it the MP4 does not play.
    fn finish(&self) -> std::result::Result<(), String> {
        let _g = self.lock.lock().unwrap();
        unsafe { self.writer.Finalize() }.map_err(|e| e.message().to_string())
    }
}

// ---------------- the picture ----------------

/// A top-down 32-bit bitmap GDI draws into and the encoder reads directly.
struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    len: usize,
}

impl Dib {
    fn new(screen: HDC, w: i32, h: i32) -> Option<Dib> {
        unsafe {
            let dc = CreateCompatibleDC(Some(screen));
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(screen), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old = SelectObject(dc, bmp.into());
            Some(Dib { dc, bmp, old, bits: bits as *mut u8, len: (w * h * 4) as usize })
        }
    }
    fn data(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, self.len) }
    }
    fn data_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.len) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// The mouse pointer, drawn into a frame; each pointer's hot spot is looked up once.
#[derive(Default)]
struct Pointer {
    last: HCURSOR,
    hot: (i32, i32),
}

impl Pointer {
    fn draw(&mut self, dc: HDC, origin: (i32, i32)) {
        unsafe {
            let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
            if GetCursorInfo(&mut ci).is_err() || ci.flags != CURSOR_SHOWING || ci.hCursor.is_invalid() {
                return;
            }
            if ci.hCursor != self.last {
                let mut ii = ICONINFO::default();
                if GetIconInfo(HICON(ci.hCursor.0), &mut ii).is_err() {
                    return;
                }
                self.hot = (ii.xHotspot as i32, ii.yHotspot as i32);
                if !ii.hbmMask.is_invalid() {
                    let _ = DeleteObject(ii.hbmMask.into());
                }
                if !ii.hbmColor.is_invalid() {
                    let _ = DeleteObject(ii.hbmColor.into());
                }
                self.last = ci.hCursor;
            }
            let POINT { x, y } = ci.ptScreenPos;
            let _ = DrawIconEx(dc, x - self.hot.0 - origin.0, y - self.hot.1 - origin.1, HICON(ci.hCursor.0), 0, 0, 0, None, DI_NORMAL);
        }
    }
}

fn video_loop(sh: &Shared, w: &Mp4Writer, area: Area, out: (i32, i32), fps: u32) -> Option<image::RgbaImage> {
    let keep_alive: i64 = 10_000_000; // one frame per second even when nothing changes
    let interval = 10_000_000i64 / fps as i64;
    let profile = std::env::var("KADR_PROFILE").as_deref() == Ok("grab");
    let mut thumb = None;
    unsafe {
        let screen = GetDC(None);
        let Some(mut grab) = Dib::new(screen, area.w, area.h) else {
            sh.fail("out of memory".into());
            ReleaseDC(None, screen);
            return None;
        };
        let mut scaled = if out != (area.w, area.h) { Dib::new(screen, out.0, out.1) } else { None };
        let mut prev = vec![0u8; (out.0 * out.1 * 4) as usize];
        let mut have_prev = false;
        let mut last_written = 0i64;
        let mut pointer = Pointer::default();
        // the card's picture of the desktop without the pointer, kept between frames (it only sends changes)
        let mut dup = if std::env::var("KADR_GDI").as_deref() == Ok("1") { None } else { DesktopDup::create(area) };
        let gdi_picture = |g: &mut Dib| {
            let _ = BitBlt(g.dc, 0, 0, area.w, area.h, Some(screen), area.x, area.y, SRCCOPY);
            let _ = GdiFlush();
            g.data().to_vec()
        };
        let mut clean = if dup.is_some() { Some(gdi_picture(&mut grab)) } else { None };
        {
            let mut c = sh.clock.lock().unwrap();
            c.since = Some(Instant::now());
        }
        let mut next = 0i64;
        while !sh.stopping.load(Ordering::SeqCst) {
            if sh.paused.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(15));
                continue;
            }
            let t = sh.ticks();
            if t < next {
                std::thread::sleep(Duration::from_millis(((next - t) / 10_000).max(1) as u64));
                continue;
            }
            let mut lost = false;
            if let (Some(d), Some(c)) = (dup.as_mut(), clean.as_mut()) {
                d.grab(c, &mut lost, 0);
            }
            if lost {
                // the desktop changed mode or went to a secure screen: start again, or fall back to BitBlt
                dup = DesktopDup::create(area);
                clean = if dup.is_some() { Some(gdi_picture(&mut grab)) } else { None };
            }
            match &clean {
                Some(c) => grab.data_mut().copy_from_slice(c),
                None => {
                    let _ = BitBlt(grab.dc, 0, 0, area.w, area.h, Some(screen), area.x, area.y, SRCCOPY);
                }
            }
            pointer.draw(grab.dc, (area.x, area.y));
            let frame: &Dib = match scaled.as_mut() {
                Some(s) => {
                    SetStretchBltMode(s.dc, HALFTONE);
                    let _ = StretchBlt(s.dc, 0, 0, out.0, out.1, Some(grab.dc), 0, 0, area.w, area.h, SRCCOPY);
                    s
                }
                None => &grab,
            };
            let _ = GdiFlush();
            let same = have_prev && frame.data() == prev.as_slice();
            if !same || t - last_written >= keep_alive {
                if !profile {
                    if let Err(e) = w.frame(frame.data(), t, interval) {
                        sh.fail(e);
                        break;
                    }
                }
                if !same {
                    prev.copy_from_slice(frame.data());
                }
                have_prev = true;
                last_written = t;
            } else {
                sh.unchanged.fetch_add(1, Ordering::Relaxed);
            }
            if thumb.is_none() {
                thumb = Some(thumb_of(frame.data(), out.0 as u32, out.1 as u32));
            }
            sh.frames.fetch_add(1, Ordering::Relaxed);
            next = (next + interval).max(t + interval / 2); // fell behind: skip ahead instead of rushing
        }
        // the picture lasts until the stop even if the screen stood still at the end
        let end = sh.ticks();
        if have_prev && !profile && end - last_written > interval && sh.error.lock().unwrap().is_none() {
            if let Err(e) = w.frame(&prev, end - interval, interval) {
                sh.fail(e);
            }
        }
        drop(scaled.take());
        drop(grab);
        ReleaseDC(None, screen);
    }
    thumb
}

/// A small RGBA picture (for the notice) from a BGRA frame.
fn thumb_of(bgra: &[u8], w: u32, h: u32) -> image::RgbaImage {
    let mut img = image::RgbaImage::new(w, h);
    for (d, s) in img.as_mut().chunks_exact_mut(4).zip(bgra.chunks_exact(4)) {
        d.copy_from_slice(&[s[2], s[1], s[0], 255]);
    }
    let k = (400.0 / w as f32).min(300.0 / h as f32).min(1.0);
    image::imageops::thumbnail(&img, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1))
}

/// DXGI Desktop Duplication of the monitor that holds the whole area.
struct DesktopDup {
    context: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    area: Area,
    box_xy: (u32, u32),
    /// AcquireNextFrame has worked at least once.
    works: bool,
}

impl DesktopDup {
    fn create(area: Area) -> Option<DesktopDup> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            let mut a = 0;
            while let Ok(adapter) = factory.EnumAdapters1(a) {
                a += 1;
                let mut o = 0;
                while let Ok(output) = adapter.EnumOutputs(o) {
                    o += 1;
                    let Ok(desc) = output.GetDesc() else { continue };
                    let m = desc.DesktopCoordinates;
                    let inside = area.x >= m.left && area.y >= m.top && area.x + area.w <= m.right && area.y + area.h <= m.bottom;
                    if !desc.AttachedToDesktop.as_bool() || !inside {
                        continue;
                    }
                    if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED {
                        return None; // rotated monitor: BitBlt handles it
                    }
                    let mut device = None;
                    let mut context = None;
                    D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)).ok()?;
                    let (device, context) = (device?, context?);
                    let output1: IDXGIOutput1 = output.cast().ok()?;
                    let dup = output1.DuplicateOutput(&device).ok()?;
                    let td = D3D11_TEXTURE2D_DESC {
                        Width: area.w as u32,
                        Height: area.h as u32,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                    };
                    let mut staging = None;
                    device.CreateTexture2D(&td, None, Some(&mut staging)).ok()?;
                    let mut d = DesktopDup {
                        context,
                        dup,
                        staging: staging?,
                        area,
                        box_xy: ((area.x - m.left) as u32, (area.y - m.top) as u32),
                        works: false,
                    };
                    // the card must answer within a second, or this is not used
                    let mut scratch = vec![0u8; (area.w * area.h * 4) as usize];
                    for _ in 0..10 {
                        let mut lost = false;
                        d.grab(&mut scratch, &mut lost, 100);
                        if lost {
                            return None;
                        }
                        if d.works {
                            break;
                        }
                    }
                    return if d.works { Some(d) } else { None };
                }
            }
            None
        }
    }

    /// Copies the newest picture of the area into dst (top-down BGRA); dst keeps the last one when nothing changed.
    fn grab(&mut self, dst: &mut [u8], lost: &mut bool, timeout_ms: u32) {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            if let Err(e) = self.dup.AcquireNextFrame(timeout_ms, &mut info, &mut res) {
                if e.code() != DXGI_ERROR_WAIT_TIMEOUT {
                    *lost = true; // ACCESS_LOST: mode change, secure desktop…
                }
                return;
            }
            self.works = true;
            // 0 = nothing new was shown (only the pointer moved, or the very first, possibly empty, frame)
            let changed = info.LastPresentTime != 0;
            if changed {
                if let Some(tex) = res.as_ref().and_then(|r| r.cast::<ID3D11Texture2D>().ok()) {
                    let b = D3D11_BOX { left: self.box_xy.0, top: self.box_xy.1, front: 0, right: self.box_xy.0 + self.area.w as u32, bottom: self.box_xy.1 + self.area.h as u32, back: 1 };
                    self.context.CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &tex, 0, Some(&b));
                }
            }
            drop(res);
            let _ = self.dup.ReleaseFrame();
            if !changed {
                return;
            }
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            if self.context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).is_err() {
                return;
            }
            let row = (self.area.w * 4) as usize;
            for y in 0..self.area.h as usize {
                let src = std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize), row);
                dst[y * row..(y + 1) * row].copy_from_slice(src);
            }
            self.context.Unmap(&self.staging, 0);
        }
    }
}

// ---------------- the sound ----------------

struct AudioSource {
    client: IAudioClient,
    cap: IAudioCaptureClient,
    buf: std::collections::VecDeque<f32>,
}

unsafe impl Send for AudioSource {}

impl AudioSource {
    /// The default speakers (loopback = what they play) or microphone; None when there is none.
    fn open(loopback: bool) -> Option<AudioSource> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let dev = en.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole).ok()?;
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
            let fmt = WAVEFORMATEX {
                wFormatTag: 3, // IEEE float
                nChannels: CHANNELS as u16,
                nSamplesPerSec: AUDIO_RATE,
                nAvgBytesPerSec: AUDIO_RATE * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            // Windows converts to this format with its good resampler; shared mode, 200 ms buffer
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY | if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &fmt, None).ok()?;
            let cap: IAudioCaptureClient = client.GetService().ok()?;
            client.Start().ok()?;
            Some(AudioSource { client, cap, buf: Default::default() })
        }
    }

    /// Moves what Windows captured into the buffer (drop = throw it away, while paused).
    fn poll(&mut self, drop: bool) {
        unsafe {
            while let Ok(n) = self.cap.GetNextPacketSize() {
                if n == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                if self.cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() {
                    return;
                }
                if !drop && frames > 0 {
                    let count = frames as usize * CHANNELS as usize;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                        self.buf.extend(std::iter::repeat(0.0).take(count));
                    } else {
                        self.buf.extend(std::slice::from_raw_parts(data as *const f32, count));
                    }
                }
                let _ = self.cap.ReleaseBuffer(frames);
            }
        }
    }

    /// Adds up to n frames into mix; missing ones stay silent (loopback sends nothing while it is quiet).
    fn mix_into(&mut self, mix: &mut [f32]) {
        let take = mix.len().min(self.buf.len());
        for (m, v) in mix.iter_mut().zip(self.buf.drain(..take)) {
            *m += v;
        }
        // more than 0.25 s waiting means this device runs ahead: drop the surplus to stay in sync with the picture
        let keep = (AUDIO_RATE / 4 * CHANNELS) as usize;
        if self.buf.len() > keep {
            let extra = self.buf.len() - keep;
            self.buf.drain(..extra);
        }
    }
}

impl Drop for AudioSource {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

fn audio_loop(sh: &Shared, w: &Mp4Writer, mut sys: Option<AudioSource>, mut mic: Option<AudioSource>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let rate = AUDIO_RATE as i64;
    let delay = rate / 10; // stay 0.1 s behind the clock so both devices have delivered
    let mut written = 0i64;
    let mut mix = vec![0f32; (AUDIO_RATE * CHANNELS) as usize];
    let mut pcm = vec![0i16; (AUDIO_RATE * CHANNELS) as usize];
    loop {
        let last = sh.stopping.load(Ordering::SeqCst);
        let drop = sh.paused.load(Ordering::SeqCst);
        for s in [sys.as_mut(), mic.as_mut()].into_iter().flatten() {
            s.poll(drop);
        }
        if !drop {
            let target = sh.ticks() * rate / 10_000_000 - if last { 0 } else { delay };
            while written < target {
                let n = (target - written).min(rate) as usize;
                let m = &mut mix[..n * CHANNELS as usize];
                m.fill(0.0);
                for s in [sys.as_mut(), mic.as_mut()].into_iter().flatten() {
                    s.mix_into(m);
                }
                for (p, v) in pcm.iter_mut().zip(m.iter()) {
                    *p = (v * 32767.0).clamp(-32768.0, 32767.0) as i16;
                }
                if let Err(e) = w.sound(&pcm[..n * CHANNELS as usize], written * 10_000_000 / rate) {
                    sh.fail(e);
                    return;
                }
                written += n as i64;
            }
        }
        if last {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Keeps a window out of screenshots and videos (Windows 10 2004+), so the recording frame and panel never show.
pub fn hide_from_capture(hwnd: isize) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(windows::Win32::Foundation::HWND(hwnd as *mut _), windows::Win32::UI::WindowsAndMessaging::WDA_EXCLUDEFROMCAPTURE);
    }
}

/// Build check: decodes the file with Media Foundation and reports its size, length, sound and how bright the
/// frames are (a black or frozen video shows here). Used by `--video-check file.mp4`.
pub fn check(path: &std::path::Path) -> std::result::Result<String, String> {
    let r = (|| -> windows::core::Result<String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1)?;
            let attrs = attrs.unwrap();
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?; // let it convert to RGB32
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs)?;
            let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let has_audio = reader.GetCurrentMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32).is_ok();
            let want = media_type(MFMediaType_Video, MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(video, None, &want)?;
            let size = reader.GetCurrentMediaType(video)?.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as usize, (size & 0xFFFF_FFFF) as usize);
            let mut frames = 0;
            let mut last_t = 0i64;
            let mut levels: Vec<String> = Vec::new();
            loop {
                let mut flags = 0u32;
                let mut t = 0i64;
                let mut sample = None;
                reader.ReadSample(video, 0, None, Some(&mut flags), Some(&mut t), Some(&mut sample))?;
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
                let Some(sample) = sample else { continue };
                frames += 1;
                last_t = t;
                if frames == 1 || frames % 30 == 0 {
                    let buf = sample.ConvertToContiguousBuffer()?;
                    let mut p: *mut u8 = std::ptr::null_mut();
                    let mut len = 0u32;
                    buf.Lock(&mut p, None, Some(&mut len))?;
                    let data = std::slice::from_raw_parts(p, (len as usize).min(w * h * 4));
                    let sum: u64 = data.chunks_exact(4).step_by(7).map(|px| px[0] as u64 + px[1] as u64 + px[2] as u64).sum();
                    let n = (data.len() / 4 / 7).max(1) as u64;
                    buf.Unlock()?;
                    levels.push(format!("{:.1}s:{}", t as f64 / 1e7, sum / n / 3));
                }
            }
            Ok(format!("SIZE={w}x{h} FRAMES={frames} LAST={:.2}s AUDIO={has_audio} BRIGHTNESS={}", last_t as f64 / 1e7, levels.join(",")))
        }
    })();
    r.map_err(|e| e.message().to_string())
}
