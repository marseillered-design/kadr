//! macOS: the recording is made by macOS itself — the `screencapture` tool (H.264 in a .mov file, the microphone
//! when asked). It cannot pause or record the computer's sound; Kadr says so when the sound was asked for.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const CAN_PAUSE: bool = false;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub mon: (i32, i32, i32, i32),
    pub scale: f32,
}

#[derive(Debug)]
pub struct Result {
    pub path: PathBuf,
    pub error: Option<String>,
    pub duration: Duration,
    pub thumb: Option<image::RgbaImage>,
}

pub struct Recorder {
    pub path: PathBuf,
    pub sys_on: bool,
    pub mic_on: bool,
    child: Child,
    started: Instant,
}

impl Recorder {
    pub fn start(area: Area, path: PathBuf, _fps: u32, _sys: bool, mic: bool) -> std::result::Result<Recorder, String> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let path = path.with_extension("mov");
        // screencapture works in points (the pixels before the display's scaling)
        let k = area.scale.max(1.0);
        let rect = format!("{},{},{},{}", (area.x as f32 / k).round(), (area.y as f32 / k).round(), (area.w as f32 / k).round(), (area.h as f32 / k).round());
        let mut cmd = Command::new("/usr/sbin/screencapture");
        cmd.args(["-v", "-x", "-C", "-R", &rect]);
        if mic {
            cmd.arg("-g");
        }
        cmd.arg(&path).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        std::thread::sleep(Duration::from_millis(400));
        if let Ok(Some(status)) = child.try_wait() {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = std::io::Read::read_to_string(&mut e, &mut err);
            }
            return Err(if err.trim().is_empty() { format!("screencapture: {status}") } else { err.trim().to_string() });
        }
        Ok(Recorder { path, sys_on: false, mic_on: mic, child, started: Instant::now() })
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn paused(&self) -> bool {
        false
    }

    pub fn set_paused(&mut self, _p: bool) {}

    pub fn failed(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    pub fn stop(mut self) -> Result {
        let duration = self.elapsed();
        // screencapture stops on a key press in its terminal, or on Ctrl+C
        if let Some(mut i) = self.child.stdin.take() {
            let _ = i.write_all(b"q\n");
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && matches!(self.child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(100));
        }
        if matches!(self.child.try_wait(), Ok(None)) {
            unsafe {
                libc::kill(self.child.id() as i32, libc::SIGINT);
            }
        }
        let _ = self.child.wait();
        let error = (!self.path.exists()).then(|| "screencapture did not save the video".to_string());
        Result { path: self.path, error, duration, thumb: None }
    }
}
