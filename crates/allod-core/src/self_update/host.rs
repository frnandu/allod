//! Docker Compose: the stack's `updater` service (`deploy/updater.sh`) installs releases.
//! Allod has no access to Docker. It writes `request/request` (the version, a number that
//! tells one request from the next, and `keep` when the Lightning node may not restart) and reads `status/`, which it cannot write.

use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

/// The service touches `status/alive` every few seconds.
const ALIVE: Duration = Duration::from_secs(60);
/// Time for the service to take up a request.
const ANSWER: Duration = Duration::from_secs(120);

#[derive(Debug, Clone)]
pub struct Host {
    /// `ALLOD_UPDATER_DIR`.
    pub dir: PathBuf,
}

/// What the service says about the last request.
#[derive(Default)]
struct Reported {
    request: String,
    state: String,
    message: String,
    /// 0 to 100, with the step in `message`, while the service works.
    progress: Option<u64>,
}

fn age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    // After the clock was set back a file can be from the future: as good as new.
    Some(SystemTime::now().duration_since(modified).unwrap_or_default())
}

impl Host {
    pub fn from_env() -> Option<Self> {
        env_var("ALLOD_UPDATER_DIR").map(|dir| Host { dir: dir.into() })
    }

    fn request_file(&self) -> PathBuf {
        self.dir.join("request/request")
    }

    /// Whether the service runs; it is a Compose profile the owner turns on.
    pub(super) fn available(&self) -> bool {
        age(&self.dir.join("status/alive")).is_some_and(|a| a < ALIVE)
    }

    fn reported(&self) -> Reported {
        let mut out = Reported::default();
        let text = fs::read_to_string(self.dir.join("status/status")).unwrap_or_default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("request", v)) => out.request = v.into(),
                Some(("state", v)) => out.state = v.into(),
                Some(("message", v)) => out.message = v.into(),
                Some(("progress", v)) => out.progress = v.parse().ok().filter(|p| *p <= 100),
                _ => {}
            }
        }
        out
    }

    /// The version last asked for and how far it is.
    pub(super) fn progress(&self) -> Option<(String, Phase)> {
        let request = fs::read_to_string(self.request_file()).ok()?;
        let request = request.trim();
        let version = request.split(' ').next().unwrap_or_default().to_string();
        let said = self.reported();
        let phase = if said.request != request {
            if age(&self.request_file()).is_some_and(|a| a > ANSWER) {
                Phase::Failed("The updater service did not answer. Nothing was changed.".into())
            } else {
                Phase::Downloading { done: 0, total: 0 }
            }
        } else {
            match said.state.as_str() {
                "working" => match said.progress {
                    Some(percent) => Phase::Working { percent, step: said.message },
                    None => Phase::Downloading { done: 0, total: 0 },
                },
                "restarting" => Phase::Restarting,
                "lightning" => Phase::LightningRestart,
                "failed" => Phase::Failed(said.message),
                _ => Phase::Idle,
            }
        };
        Some((version, phase))
    }

    pub(super) fn request(&self, version: &str, restart_lightning: bool) -> Result<(), String> {
        let number = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let file = self.request_file();
        let tmp = file.with_extension("new");
        let keep = if restart_lightning { "" } else { " keep" };
        fs::write(&tmp, format!("{version} {number}{keep}\n")).map_err(io_err(&tmp))?;
        fs::rename(&tmp, &file).map_err(io_err(&file))
    }
}
