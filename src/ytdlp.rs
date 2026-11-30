//! A private, self-updating copy of yt-dlp for playing YouTube in the radio.
//! Distro packages of yt-dlp are usually too old for YouTube, so we keep our own.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YtStatus {
    Missing,
    Downloading,
    Ready(PathBuf),
    Failed(String),
}

const UPDATE_AFTER: Duration = Duration::from_secs(3 * 24 * 3600);

pub struct YtDlp {
    path: PathBuf,
    status: Arc<Mutex<YtStatus>>,
}

impl YtDlp {
    /// Uses the copy in `dir` if there is one, updating it in the background when it's a few days old.
    pub fn new(dir: &Path) -> Self {
        let path = dir.join("yt-dlp");
        let status = if path.exists() { YtStatus::Ready(path.clone()) } else { YtStatus::Missing };
        let me = Self { path, status: Arc::new(Mutex::new(status)) };
        if me.path.exists() && is_stale(&me.path) {
            let p = me.path.clone();
            std::thread::spawn(move || {
                let _ = quiet(Command::new(&p).arg("-U")).status();
            });
        }
        me
    }

    pub fn status(&self) -> YtStatus {
        self.status.lock().unwrap().clone()
    }

    /// Starts the one-time download in the background, if it isn't there yet.
    pub fn ensure(&self) {
        let mut st = self.status.lock().unwrap();
        if matches!(*st, YtStatus::Missing | YtStatus::Failed(_)) {
            *st = YtStatus::Downloading;
            let (path, status) = (self.path.clone(), self.status.clone());
            std::thread::spawn(move || {
                let result = match download(&path) {
                    Ok(()) => YtStatus::Ready(path),
                    Err(e) => YtStatus::Failed(e),
                };
                *status.lock().unwrap() = result;
            });
        }
    }
}

fn quiet(cmd: &mut Command) -> &mut Command {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
}

fn is_stale(path: &Path) -> bool {
    let modified = path.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    modified.elapsed().map(|e| e > UPDATE_AFTER).unwrap_or(true)
}

fn has(cmd: &str) -> bool {
    quiet(Command::new(cmd).arg("--version")).status().is_ok_and(|s| s.success())
}

/// The release asset to use: the small Python build when python3 is around, else a standalone binary.
fn asset() -> &'static str {
    if has("python3") {
        return "yt-dlp";
    }
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", _) => "yt-dlp_macos",
        ("linux", "aarch64") => "yt-dlp_linux_aarch64",
        ("linux", _) => "yt-dlp_linux",
        _ => "yt-dlp",
    }
}

fn download(dest: &Path) -> Result<(), String> {
    let url = format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{}", asset());
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    }
    let part = dest.with_extension("part");
    let fetched = quiet(Command::new("curl").args(["-fsSL", "--max-time", "300", "-o"]).arg(&part).arg(&url))
        .status()
        .is_ok_and(|s| s.success())
        || quiet(Command::new("wget").args(["-q", "-T", "60", "-O"]).arg(&part).arg(&url))
            .status()
            .is_ok_and(|s| s.success());
    if !fetched {
        let _ = std::fs::remove_file(&part);
        return Err("couldn't download YouTube support — check your internet connection".into());
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    if !quiet(Command::new(&part).arg("--version")).status().is_ok_and(|s| s.success()) {
        let _ = std::fs::remove_file(&part);
        return Err("the downloaded yt-dlp doesn't run on this system".into());
    }
    std::fs::rename(&part, dest).map_err(|e| e.to_string())
}

pub fn is_youtube(url: &str) -> bool {
    let u = url.to_lowercase();
    u.contains("youtube.com/") || u.contains("youtu.be/")
}
