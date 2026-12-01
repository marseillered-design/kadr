//! kadr-rec: records an area of the screen on Linux with GStreamer, for Kadr. Kadr starts it as its own process,
//! so Kadr itself never needs the video libraries (it starts even where they are missing).
//!
//!   kadr-rec --area X Y W H --monitor X Y W H --fps 30 [--sys] [--mic] --out /path/Video (no extension)
//!
//! The picture: X11 — ximagesrc; Wayland — the desktop's ScreenCast portal (PipeWire), cropped to the area.
//! The sound: PulseAudio / PipeWire — the computer's sound (the default output's monitor) and the microphone.
//! The file: H.264 + AAC in MP4 when those encoders are installed, else VP8 + Opus in WebM.
//!
//! Talks over stdin/stdout, one line each: it prints "READY <file> sys=0|1 mic=0|1", "ERROR <text>",
//! "DONE"; it reads "pause", "resume", "stop".

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("kadr-rec is for Linux");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
fn main() {
    if let Err(e) = linux::run() {
        println!("ERROR {}", e.replace('\n', " "));
        std::process::exit(1);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use std::io::{BufRead, Write};
    use std::os::fd::{AsRawFd, OwnedFd};

    #[derive(Default)]
    struct Args {
        area: [i32; 4],
        monitor: [i32; 4],
        fps: u32,
        sys: bool,
        mic: bool,
        out: String,
    }

    fn args() -> Result<Args, String> {
        let v: Vec<String> = std::env::args().skip(1).collect();
        let mut a = Args { fps: 30, ..Default::default() };
        let mut i = 0;
        let num = |s: Option<&String>| -> Result<i32, String> { s.ok_or("missing number")?.parse::<i32>().map_err(|e| e.to_string()) };
        while i < v.len() {
            match v[i].as_str() {
                "--area" | "--monitor" => {
                    let mut r = [0; 4];
                    for (k, x) in r.iter_mut().enumerate() {
                        *x = num(v.get(i + 1 + k))?;
                    }
                    if v[i] == "--area" { a.area = r } else { a.monitor = r }
                    i += 5;
                    continue;
                }
                "--fps" => {
                    a.fps = num(v.get(i + 1))?.clamp(5, 60) as u32;
                    i += 1;
                }
                "--sys" => a.sys = true,
                "--mic" => a.mic = true,
                "--out" => {
                    a.out = v.get(i + 1).cloned().ok_or("missing --out")?;
                    i += 1;
                }
                _ => {}
            }
            i += 1;
        }
        if a.out.is_empty() || a.area[2] < 2 || a.area[3] < 2 {
            return Err("usage: kadr-rec --area X Y W H --monitor X Y W H --fps N [--sys] [--mic] --out PATH".into());
        }
        Ok(a)
    }

    fn wayland() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var("XDG_SESSION_TYPE").map(|t| t != "x11").unwrap_or(true)
    }

    fn has(name: &str) -> bool {
        gst::ElementFactory::find(name).is_some()
    }

    /// Wayland: asks the desktop for a screen (a dialog the first time; GNOME remembers the choice) and returns
    /// the PipeWire connection and node.
    fn portal() -> Result<(OwnedFd, u32), String> {
        use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
        use ashpd::desktop::PersistMode;
        let token_file = dirs::config_dir().unwrap_or_default().join("kadr").join("screencast-token");
        let token = std::fs::read_to_string(&token_file).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        pollster::block_on(async {
            let proxy = Screencast::new().await?;
            let session = proxy.create_session().await?;
            proxy
                .select_sources(&session, CursorMode::Embedded, SourceType::Monitor.into(), false, token.as_deref(), PersistMode::ExplicitlyRevoked)
                .await?;
            let resp = proxy.start(&session, None).await?.response()?;
            if let Some(t) = resp.restore_token() {
                let _ = std::fs::create_dir_all(token_file.parent().unwrap_or(std::path::Path::new(".")));
                let _ = std::fs::write(&token_file, t);
            }
            let node = resp.streams().first().map(|s| s.pipe_wire_node_id());
            let fd = proxy.open_pipe_wire_remote(&session).await?;
            // the session must stay open while recording: leak it on purpose (the process ends with the recording)
            std::mem::forget(session);
            Ok::<_, ashpd::Error>((fd, node))
        })
        .map_err(|e| format!("screen sharing: {e}"))
        .and_then(|(fd, node)| node.map(|n| (fd, n)).ok_or_else(|| "screen sharing: no screen was chosen".to_string()))
    }

    pub fn run() -> Result<(), String> {
        let a = args()?;
        gst::init().map_err(|e| e.to_string())?;
        let [x, y, w, h] = a.area;
        let (w, h) = (w & !1, h & !1);

        // the encoders this system has
        let mp4 = has("mp4mux") && (has("x264enc") || has("openh264enc")) && (has("avenc_aac") || has("fdkaacenc") || has("voaacenc"));
        let (venc, aenc, mux, ext) = if mp4 {
            let v = if has("x264enc") { "x264enc speed-preset=veryfast tune=zerolatency key-int-max=60 ! video/x-h264,profile=high" } else { "openh264enc ! h264parse" };
            let a = if has("fdkaacenc") { "fdkaacenc" } else if has("avenc_aac") { "avenc_aac" } else { "voaacenc" };
            (v, a, "mp4mux name=mux", "mp4")
        } else if has("vp8enc") && has("webmmux") {
            ("vp8enc deadline=1 cpu-used=8 target-bitrate=4000000 keyframe-max-dist=60", if has("opusenc") { "opusenc" } else { "vorbisenc" }, "webmmux name=mux", "webm")
        } else {
            return Err("no video encoder: install gstreamer1.0-plugins-good (or -ugly for MP4)".into());
        };
        let out = format!("{}.{ext}", a.out);

        // the picture
        let mut _fd_keep = None;
        let video = if wayland() {
            if !has("pipewiresrc") {
                return Err("install gstreamer1.0-pipewire to record on Wayland".into());
            }
            let (fd, node) = portal()?;
            let s = format!(
                "pipewiresrc fd={} path={} do-timestamp=true keepalive-time=1000 always-copy=true ! videoconvert ! videocrop name=crop ! videoscale ! video/x-raw,width={w},height={h} ! videorate ! video/x-raw,framerate={}/1",
                fd.as_raw_fd(),
                node,
                a.fps
            );
            _fd_keep = Some(fd);
            s
        } else {
            format!("ximagesrc startx={} starty={} endx={} endy={} use-damage=false show-pointer=true ! video/x-raw,framerate={}/1 ! videoconvert", x, y, x + w - 1, y + h - 1, a.fps)
        };
        let mut desc = format!("{video} ! video/x-raw,format=I420 ! queue max-size-time=3000000000 ! {venc} ! queue ! {mux} ! filesink location=\"{}\"", out.replace('"', "\\\""));

        // the sound: each source into one mixer
        let pulse = has("pulsesrc") && has("audiomixer");
        let (sys, mic) = (a.sys && pulse, a.mic && pulse);
        if sys || mic {
            desc += &format!(" audiomixer name=amix ! audioconvert ! audioresample ! audio/x-raw,rate=48000,channels=2 ! {aenc} ! queue ! mux.");
            if sys {
                desc += " pulsesrc device=@DEFAULT_MONITOR@ do-timestamp=true ! audioconvert ! audioresample ! queue ! amix.";
            }
            if mic {
                desc += " pulsesrc do-timestamp=true ! audioconvert ! audioresample ! queue ! amix.";
            }
        }
        let pipeline = gst::parse::launch(&desc).map_err(|e| e.to_string())?.downcast::<gst::Pipeline>().map_err(|_| "not a pipeline".to_string())?;

        // Wayland: the portal's picture is the whole monitor; crop it to the area once its size is known
        if let Some(crop) = pipeline.by_name("crop") {
            let [mx, my, mw, mh] = a.monitor;
            let (mw, mh) = (mw.max(1) as f64, mh.max(1) as f64);
            let frac = [(x - mx) as f64 / mw, (y - my) as f64 / mh, (mx + mw as i32 - (x + w)) as f64 / mw, (my + mh as i32 - (y + h)) as f64 / mh];
            let c = crop.clone();
            if let Some(pad) = crop.static_pad("sink") {
                pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                    if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                        if let gst::EventView::Caps(caps) = ev.view() {
                            if let Some(s) = caps.caps().structure(0) {
                                let (fw, fh) = (s.get::<i32>("width").unwrap_or(0) as f64, s.get::<i32>("height").unwrap_or(0) as f64);
                                let even = |v: f64| ((v.max(0.0) as i32) & !1);
                                c.set_property("left", even(frac[0] * fw));
                                c.set_property("top", even(frac[1] * fh));
                                c.set_property("right", even(frac[2] * fw));
                                c.set_property("bottom", even(frac[3] * fh));
                            }
                        }
                    }
                    gst::PadProbeReturn::Ok
                });
            }
        }

        pipeline.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
        let bus = pipeline.bus().ok_or("no bus")?;
        // a problem in the first moment (no screen, no device) shows here
        if let Some(msg) = bus.timed_pop_filtered(gst::ClockTime::from_mseconds(700), &[gst::MessageType::Error]) {
            if let gst::MessageView::Error(e) = msg.view() {
                let _ = pipeline.set_state(gst::State::Null);
                return Err(e.error().to_string());
            }
        }
        println!("READY {out} sys={} mic={}", sys as u8, mic as u8);
        let _ = std::io::stdout().flush();

        // commands from Kadr on a thread; the bus here
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(l) = line else { break };
                if tx.send(l.trim().to_string()).is_err() {
                    break;
                }
            }
            let _ = tx.send("stop".into()); // Kadr went away: finish the file
        });
        let mut stopping = false;
        loop {
            if let Ok(cmd) = rx.try_recv() {
                match cmd.as_str() {
                    // PAUSED and back: the pipeline's running time skips the pause, so the video has no gap
                    "pause" => {
                        let _ = pipeline.set_state(gst::State::Paused);
                    }
                    "resume" => {
                        let _ = pipeline.set_state(gst::State::Playing);
                    }
                    "stop" if !stopping => {
                        stopping = true;
                        let _ = pipeline.set_state(gst::State::Playing);
                        pipeline.send_event(gst::event::Eos::new());
                    }
                    _ => {}
                }
            }
            if let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(50)) {
                match msg.view() {
                    gst::MessageView::Eos(_) => break,
                    gst::MessageView::Error(e) => {
                        let _ = pipeline.set_state(gst::State::Null);
                        return Err(e.error().to_string());
                    }
                    _ => {}
                }
            }
        }
        let _ = pipeline.set_state(gst::State::Null);
        println!("DONE");
        let _ = std::io::stdout().flush();
        Ok(())
    }
}
