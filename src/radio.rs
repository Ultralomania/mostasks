use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::model::Station;
use crate::ytdlp::{self, YtDlp, YtStatus};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RadioState {
    Off,
    Connecting,
    Playing,
    Error(String),
}

/// Internet radio played by a background `mpv`, controlled over its JSON IPC socket.
pub struct Radio {
    player: String,
    child: Option<Child>,
    socket: PathBuf,
    conn: Option<UnixStream>,
    buf: Vec<u8>,
    last_poll: Instant,
    started: Instant,
    pub station: Option<Station>,
    pub state: RadioState,
    /// Track title from the stream metadata, when the station sends one.
    pub title: Option<String>,
    yt: YtDlp,
    /// A YouTube station waiting for yt-dlp to finish downloading.
    pending: Option<(Station, u32)>,
}

impl Radio {
    /// `yt_dir` is where the private yt-dlp copy lives.
    pub fn new(player: impl Into<String>, yt_dir: &std::path::Path) -> Self {
        let dir = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir);
        Self {
            player: player.into(),
            child: None,
            socket: dir.join(format!("mostasks-mpv-{}.sock", std::process::id())),
            conn: None,
            buf: Vec::new(),
            last_poll: Instant::now(),
            started: Instant::now(),
            station: None,
            state: RadioState::Off,
            title: None,
            yt: YtDlp::new(yt_dir),
            pending: None,
        }
    }

    /// True while YouTube support is being downloaded before playback can start.
    pub fn preparing(&self) -> bool {
        self.pending.is_some()
    }

    pub fn is_on(&self) -> bool {
        self.child.is_some() || self.pending.is_some()
    }

    pub fn play(&mut self, station: &Station, volume: u32) {
        self.stop();
        self.station = Some(station.clone());
        let mut args: Vec<String> = [
            "--no-video",
            "--no-terminal",
            "--idle=no",
            "--force-window=no",
            "--ytdl-format=bestaudio/best",
        ]
        .map(String::from)
        .to_vec();
        if ytdlp::is_youtube(&station.url) {
            match self.yt.status() {
                YtStatus::Ready(path) => args.push(format!("--script-opts=ytdl_hook-ytdl_path={}", path.display())),
                YtStatus::Failed(e) => {
                    self.state = RadioState::Error(e);
                    return;
                }
                YtStatus::Missing | YtStatus::Downloading => {
                    self.yt.ensure();
                    self.pending = Some((station.clone(), volume));
                    self.state = RadioState::Connecting;
                    return;
                }
            }
            // Play whole playlists (also for watch?v=…&list=… links) and keep them going.
            args.push("--ytdl-raw-options=yes-playlist=".into());
            args.push("--loop-playlist=inf".into());
        }
        args.push(format!("--volume={volume}"));
        args.push(format!("--input-ipc-server={}", self.socket.display()));
        args.push("--".into());
        args.push(station.url.clone());

        let _ = std::fs::remove_file(&self.socket);
        let spawned = Command::new(&self.player)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            Ok(child) => {
                self.child = Some(child);
                self.state = RadioState::Connecting;
                self.started = Instant::now();
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                self.state = RadioState::Error("mpv is not installed — run: sudo apt install mpv".into());
            }
            Err(e) => self.state = RadioState::Error(format!("couldn't start mpv: {e}")),
        }
    }

    pub fn stop(&mut self) {
        self.pending = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
            let _ = std::fs::remove_file(&self.socket);
        }
        self.conn = None;
        self.buf.clear();
        self.title = None;
        self.state = RadioState::Off;
    }

    /// Skips to the next song of a playlist.
    pub fn next_track(&mut self) {
        self.send(&serde_json::json!({ "command": ["playlist-next", "force"] }));
        self.title = None;
    }

    pub fn set_volume(&mut self, volume: u32) {
        if let Some(p) = self.pending.as_mut() {
            p.1 = volume;
        }
        self.send(&serde_json::json!({ "command": ["set_property", "volume", volume] }));
    }

    fn send(&mut self, msg: &Value) {
        if self.conn.is_none() {
            self.connect();
        }
        let Some(conn) = self.conn.as_mut() else { return };
        let mut line = msg.to_string();
        line.push('\n');
        if conn.write_all(line.as_bytes()).is_err() {
            self.conn = None;
        }
    }

    fn connect(&mut self) {
        if let Ok(s) = UnixStream::connect(&self.socket) {
            let _ = s.set_nonblocking(true);
            self.conn = Some(s);
        }
    }

    /// Call regularly: notices when mpv exits and refreshes playback state and track title.
    pub fn tick(&mut self) {
        if self.pending.is_some() && !matches!(self.yt.status(), YtStatus::Downloading) {
            let (station, volume) = self.pending.take().unwrap();
            self.play(&station, volume);
        }
        let Some(child) = self.child.as_mut() else { return };
        if let Ok(Some(_)) = child.try_wait() {
            let name = self.station.as_ref().map(|s| s.name.clone()).unwrap_or_default();
            let youtube = self.station.as_ref().is_some_and(|s| ytdlp::is_youtube(&s.url));
            let msg = if self.state == RadioState::Playing {
                format!("{name}: stream ended")
            } else if youtube {
                format!("couldn't play {name} — check that the link works in a browser")
            } else {
                format!("couldn't connect to {name}")
            };
            self.stop();
            self.state = RadioState::Error(msg);
            return;
        }
        self.read_replies();
        if self.last_poll.elapsed() >= Duration::from_millis(1500) {
            self.last_poll = Instant::now();
            self.send(&serde_json::json!({ "command": ["get_property", "core-idle"], "request_id": 1 }));
            self.send(&serde_json::json!({ "command": ["get_property", "media-title"], "request_id": 2 }));
        }
    }

    fn read_replies(&mut self) {
        let Some(conn) = self.conn.as_mut() else { return };
        let mut chunk = [0u8; 4096];
        loop {
            match conn.read(&mut chunk) {
                Ok(0) => {
                    self.conn = None;
                    break;
                }
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.conn = None;
                    break;
                }
            }
        }
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            if let Ok(v) = serde_json::from_slice::<Value>(&line) {
                self.handle_reply(&v);
            }
        }
    }

    fn handle_reply(&mut self, v: &Value) {
        let data = &v["data"];
        match v["request_id"].as_u64() {
            Some(1) => {
                if data.as_bool() == Some(false) {
                    self.state = RadioState::Playing;
                } else if self.state == RadioState::Playing {
                    self.state = RadioState::Connecting; // buffering
                }
            }
            Some(2) => {
                let url = self.station.as_ref().map(|s| s.url.as_str()).unwrap_or("");
                // Without stream metadata mpv reports the URL or file name — not useful to show.
                self.title = data
                    .as_str()
                    .map(str::trim)
                    .filter(|t| !t.is_empty() && !url.contains(t) && !t.starts_with("http"))
                    .map(|t| strip_live_timestamp(t).to_string());
            }
            _ => {}
        }
    }
}

/// yt-dlp appends " YYYY-MM-DD HH:MM" to livestream titles; drop it.
fn strip_live_timestamp(t: &str) -> &str {
    let b = t.as_bytes();
    let n = b.len();
    let pattern = b" 0000-00-00 00:00";
    if n > pattern.len()
        && b[n - pattern.len()..]
            .iter()
            .zip(pattern)
            .all(|(c, p)| if *p == b'0' { c.is_ascii_digit() } else { c == p })
    {
        &t[..n - pattern.len()]
    } else {
        t
    }
}

impl Drop for Radio {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn station() -> Station {
        Station { name: "Test FM".into(), url: "http://example.com/stream".into() }
    }

    #[test]
    fn strips_live_timestamps() {
        assert_eq!(strip_live_timestamp("lofi radio 🎄 cozy 2026-11-30 18:07"), "lofi radio 🎄 cozy");
        assert_eq!(strip_live_timestamp("Kina - get you the moon"), "Kina - get you the moon");
    }

    #[test]
    fn missing_player_is_reported() {
        let mut r = Radio::new("mostasks-definitely-not-a-player", &std::env::temp_dir());
        r.play(&station(), 50);
        assert!(matches!(&r.state, RadioState::Error(e) if e.contains("apt install mpv")));
        assert!(!r.is_on());
    }

    #[test]
    fn talks_to_player_over_ipc() {
        // A stand-in for mpv that answers the IPC socket like mpv does.
        let dir = std::env::temp_dir().join(format!("mostasks-fake-mpv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake-mpv");
        std::fs::write(
            &fake,
            r#"#!/usr/bin/env python3
import json, socket, sys, os
sock = [a.split('=', 1)[1] for a in sys.argv if a.startswith('--input-ipc-server=')][0]
s = socket.socket(socket.AF_UNIX); s.bind(sock); s.listen(1)
c, _ = s.accept(); f = c.makefile('rw')
for line in f:
    m = json.loads(line); cmd = m['command']
    if cmd[0] == 'get_property':
        data = False if cmd[1] == 'core-idle' else 'Some Artist - Chill Track'
        f.write(json.dumps({'event': 'property-change'}) + '\n')
        f.write(json.dumps({'data': data, 'request_id': m.get('request_id'), 'error': 'success'}) + '\n'); f.flush()
"#,
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut r = Radio::new(fake.to_string_lossy(), &dir);
        // Another test thread forking right after the script was written can briefly
        // keep it "busy" (ETXTBSY); retry for a moment.
        for _ in 0..50 {
            r.play(&station(), 50);
            if !matches!(&r.state, RadioState::Error(e) if e.contains("busy")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(r.state, RadioState::Connecting);
        let deadline = Instant::now() + Duration::from_secs(10);
        while r.title.is_none() && Instant::now() < deadline {
            r.last_poll = Instant::now() - Duration::from_secs(5);
            r.tick();
            std::thread::sleep(Duration::from_millis(100));
            r.tick();
        }
        assert_eq!(r.state, RadioState::Playing);
        assert_eq!(r.title.as_deref(), Some("Some Artist - Chill Track"));
        r.stop();
        assert_eq!(r.state, RadioState::Off);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;

    /// Plays real streams through mpv (with audio sent nowhere). Needs mpv and internet:
    /// `MPV_HOME=<dir with mpv.conf containing ao=null> cargo test live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_streams() {
        let dir = std::env::temp_dir().join("mostasks-live-test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = Radio::new("mpv", &dir);
        let wait = |r: &mut Radio, secs: u64, done: &dyn Fn(&Radio) -> bool| {
            let end = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < end && !done(r) {
                r.tick();
                std::thread::sleep(Duration::from_millis(250));
            }
        };
        let stations = [
            ("radio", "https://lofi.stream.laut.fm/lofi"),
            ("lofi girl", "https://www.youtube.com/@LofiGirl/live"),
            ("playlist", "https://www.youtube.com/playlist?list=PLOzDu-MXXLliO9fBNZOQTBDddoA3FzZUo"),
        ];
        for (name, url) in stations {
            let st = Station { name: name.into(), url: url.into() };
            let t0 = Instant::now();
            r.play(&st, 50);
            println!("{name}: preparing={} state={:?}", r.preparing(), r.state);
            wait(&mut r, 120, &|r| r.state == RadioState::Playing && r.title.is_some() || matches!(r.state, RadioState::Error(_)));
            println!("{name}: {:?} title={:?} after {:.1}s", r.state, r.title, t0.elapsed().as_secs_f32());
            assert_eq!(r.state, RadioState::Playing, "{name}");
            if name == "playlist" {
                let first = r.title.clone();
                r.next_track();
                wait(&mut r, 60, &|r| r.title.is_some() && r.title != first);
                println!("{name}: after next -> {:?}", r.title);
                assert_ne!(r.title, first);
            }
        }
        r.stop();
    }
}
