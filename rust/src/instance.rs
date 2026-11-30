//! One Kadr at a time. The first copy listens on a local port; a second launch tells it what to do
//! ("capture", or "tray" for a start that only wants the tray icon) and quits. The other copy has to answer
//! the handshake, so an unrelated program on the same port is never mistaken for Kadr.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

const PORT: u16 = 47651;
const HELLO: &str = "KADR1";

fn addr() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, PORT))
}

/// Tells the running copy `cmd`; true when a Kadr answered.
pub fn signal(cmd: &str) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(&addr(), Duration::from_millis(700)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
    if s.write_all(format!("{HELLO} {cmd}\n").as_bytes()).is_err() {
        return false;
    }
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).is_ok() && line.trim() == format!("{HELLO} ok")
}

pub enum Start {
    /// This is the only copy: keep the listener and serve it.
    First(TcpListener),
    /// Another Kadr got the message; this copy should quit.
    Other,
    /// The port belongs to something else: run without the single-copy check.
    Alone,
}

/// `wait` > 0: started by the updater, so give the old version that long to quit.
pub fn start(cmd: &str, wait: Duration) -> Start {
    let until = Instant::now() + wait;
    loop {
        if let Ok(l) = TcpListener::bind(addr()) {
            return Start::First(l);
        }
        if wait.is_zero() || Instant::now() >= until {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    if signal(cmd) { Start::Other } else { Start::Alone }
}

/// Answers other launches on a thread; `on` gets each command.
pub fn serve(l: TcpListener, on: impl Fn(String) + Send + 'static) {
    std::thread::spawn(move || {
        for conn in l.incoming() {
            let Ok(mut s) = conn else { continue };
            let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
            let mut line = String::new();
            let Ok(reader) = s.try_clone() else { continue };
            if BufReader::new(reader).take(256).read_line(&mut line).is_err() {
                continue;
            }
            let Some(cmd) = line.trim().strip_prefix(HELLO).map(|c| c.trim().to_string()) else { continue };
            let _ = s.write_all(format!("{HELLO} ok\n").as_bytes());
            on(cmd);
        }
    });
}
