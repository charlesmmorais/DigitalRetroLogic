//! The project's `Circuits/` folder: `.drl` files written by people, by the
//! command line or by AI models through MCP are read again as soon as they
//! change, and the bottom bar and the open chip follow.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use super::session::Session;

/// Folder name inside a project.
pub const FOLDER: &str = drl_format::project::CIRCUITS;
const SCAN_EVERY: Duration = Duration::from_millis(800);

/// Watches the folder.
pub struct Watcher {
    dir: PathBuf,
    seen: BTreeMap<String, u128>,
    last_scan: Option<Instant>,
}

fn stamp(t: SystemTime) -> u128 {
    t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

fn scan(dir: &Path) -> BTreeMap<String, u128> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let lower = name.to_ascii_lowercase();
            if !(lower.ends_with(".drl") || lower.ends_with(".dbl")) {
                return None;
            }
            let t = e.metadata().and_then(|m| m.modified()).ok().map_or(0, stamp);
            Some((name, t))
        })
        .collect()
}

impl Watcher {
    /// Watches `<project>/Circuits`, creating it if needed.
    pub fn new(project_dir: &Path) -> Watcher {
        let dir = project_dir.join(FOLDER);
        let _ = std::fs::create_dir_all(&dir);
        let seen = scan(&dir);
        Watcher {
            dir,
            seen,
            last_scan: None,
        }
    }

    /// The watched folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Marks the folder's current state as seen (after the app wrote to it).
    pub fn mark_seen(&mut self) {
        self.seen = scan(&self.dir);
    }

    /// True if files changed since the last call (checked now and then).
    fn changed(&mut self) -> bool {
        if self.last_scan.is_some_and(|t| t.elapsed() < SCAN_EVERY) {
            return false;
        }
        self.last_scan = Some(Instant::now());
        let now = scan(&self.dir);
        if now == self.seen {
            return false;
        }
        self.seen = now;
        true
    }
}

/// Opens the Circuits folder in the system's file manager.
pub fn open_folder(s: &mut Session) {
    let dir = s.circuits.dir().to_path_buf();
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(e) = std::process::Command::new(program).arg(&dir).spawn() {
        s.notify(format!("Cannot open {}: {e}", dir.display()));
    }
}

/// Reloads the project when its sources changed on disk.
pub fn poll(s: &mut Session) {
    if !s.circuits.changed() {
        return;
    }
    match s.project.reload() {
        Ok(problems) => {
            if !problems.is_empty() {
                s.notify(format!("{} error(s) in the project's sources", problems.len()));
            }
            s.circuit_errors = problems;
            // The open chip follows its text, unless it has unsaved changes.
            if let Some(name) = s.editor.saved_name.clone()
                && !s.editor.dirty
            {
                if s.project.library.is_custom(&name) {
                    s.open_named(&name);
                }
            } else {
                s.rebuild_sim();
            }
        }
        Err(e) => s.notify(format!("Cannot read the project: {e}")),
    }
}
