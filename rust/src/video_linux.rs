//! Linux: the recording is done by kadr-rec (GStreamer; next to this program), its own process, so Kadr itself
//! needs no video libraries. This side starts it, passes pause/stop and keeps the clock.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

pub const CAN_PAUSE: bool = true;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// The monitor the area is on (screen pixels) and its scale.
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
    stdin: ChildStdin,
    lines: Receiver<String>,
    total: Duration,
    since: Option<Instant>,
    error: Option<String>,
}

fn helper() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("kadr-rec");
    p.exists().then_some(p)
}

impl Recorder {
    pub fn start(area: Area, path: PathBuf, fps: u32, sys: bool, mic: bool) -> std::result::Result<Recorder, String> {
        let bin = helper().ok_or("kadr-rec is missing next to Kadr: reinstall Kadr")?;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let base = path.with_extension("");
        let (mx, my, mw, mh) = area.mon;
        let mut cmd = Command::new(bin);
        cmd.args(["--area", &area.x.to_string(), &area.y.to_string(), &area.w.to_string(), &area.h.to_string()])
            .args(["--monitor", &mx.to_string(), &my.to_string(), &mw.to_string(), &mh.to_string()])
            .args(["--fps", &fps.to_string(), "--out"])
            .arg(&base)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if sys {
            cmd.arg("--sys");
        }
        if mic {
            cmd.arg("--mic");
        }
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(|l| l.ok()) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        // Wayland asks which screen to share the first time: give the person time to answer
        match lines.recv_timeout(Duration::from_secs(120)) {
            Ok(l) if l.starts_with("READY ") => {
                let rest = &l[6..];
                let (file, flags) = rest.rsplit_once(" sys=").unwrap_or((rest, "0 mic=0"));
                Ok(Recorder {
                    path: PathBuf::from(file),
                    sys_on: flags.starts_with('1'),
                    mic_on: flags.ends_with("mic=1"),
                    child,
                    stdin,
                    lines,
                    total: Duration::ZERO,
                    since: Some(Instant::now()),
                    error: None,
                })
            }
            Ok(l) => {
                let _ = child.kill();
                Err(l.strip_prefix("ERROR ").unwrap_or(&l).to_string())
            }
            Err(_) => {
                let _ = child.kill();
                Err("the recorder did not start".into())
            }
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.total + self.since.map(|s| s.elapsed()).unwrap_or_default()
    }

    pub fn paused(&self) -> bool {
        self.since.is_none()
    }

    pub fn set_paused(&mut self, p: bool) {
        if p == self.paused() {
            return;
        }
        if p {
            self.total += self.since.take().map(|s| s.elapsed()).unwrap_or_default();
            let _ = writeln!(self.stdin, "pause");
        } else {
            self.since = Some(Instant::now());
            let _ = writeln!(self.stdin, "resume");
        }
        let _ = self.stdin.flush();
    }

    /// Broke by itself (the screen sharing ended, the disk is full…)?
    pub fn failed(&mut self) -> bool {
        while let Ok(l) = self.lines.try_recv() {
            if let Some(e) = l.strip_prefix("ERROR ") {
                self.error = Some(e.to_string());
            }
        }
        self.error.is_some() || matches!(self.child.try_wait(), Ok(Some(_)))
    }

    pub fn stop(mut self) -> Result {
        let duration = self.elapsed();
        let _ = writeln!(self.stdin, "stop");
        let _ = self.stdin.flush();
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            match self.lines.recv_timeout(Duration::from_millis(200)) {
                Ok(l) if l == "DONE" => break,
                Ok(l) => {
                    if let Some(e) = l.strip_prefix("ERROR ") {
                        self.error = Some(e.to_string());
                        break;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {}
            }
        }
        let _ = self.child.wait();
        Result { path: self.path, error: self.error, duration, thumb: None }
    }
}
