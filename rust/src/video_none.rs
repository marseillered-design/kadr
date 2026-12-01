//! macOS and Linux: video recording is not in the Rust version yet (the Qt version has it); the menu hides it.

use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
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
}

impl Recorder {
    pub fn start(_area: Area, _path: PathBuf, _fps: u32, _sys: bool, _mic: bool) -> std::result::Result<Recorder, String> {
        Err("video recording is not available in this version on this system yet".into())
    }
    pub fn elapsed(&self) -> Duration {
        Duration::ZERO
    }
    pub fn paused(&self) -> bool {
        false
    }
    pub fn set_paused(&self, _p: bool) {}
    pub fn failed(&self) -> bool {
        false
    }
    pub fn stop(self) -> Result {
        Result { path: self.path, error: None, duration: Duration::ZERO, thumb: None }
    }
}
