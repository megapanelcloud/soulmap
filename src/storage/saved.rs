//! What stays between runs.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::storage::files;

/// What stays between runs: `state.json`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Saved {
    /// Whether drawing is stopped.
    pub paused: bool,
    /// Maps without updates.
    pub frozen: BTreeSet<String>,
    /// Players who hid themselves from the map.
    pub hidden: BTreeSet<String>,
}

impl Saved {
    /// Reads the file. A damaged one is an error: hidden players must not appear.
    pub fn load(path: &Path) -> std::io::Result<Saved> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Saved::default()),
            Err(error) => Err(error),
        }
    }

    /// Writes the file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        files::write_durably(path, &serde_json::to_vec_pretty(self)?)
    }
}

/// How long [`Keeper::keep`] waits after the file could not be written.
const RETRY: Duration = Duration::from_secs(10);

/// The saved state while the plugin runs. Nothing changes before the file was read, or what it
/// holds would be lost. [`Keeper::keep`] writes on a thread of its own, so that no command
/// waits for the disk.
#[derive(Debug)]
pub struct Keeper {
    path: PathBuf,
    held: Mutex<Held>,
    wake: Condvar,
    /// Held while the file is written: an older state never replaces a newer one.
    writing: Mutex<()>,
}

#[derive(Debug, Default)]
struct Held {
    saved: Option<Saved>,
    changed: bool,
    closed: bool,
}

impl Keeper {
    /// The state in a file that is not read yet.
    pub fn new(path: PathBuf) -> Keeper {
        Keeper {
            path,
            held: Mutex::default(),
            wake: Condvar::new(),
            writing: Mutex::new(()),
        }
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the file, unless that happened before: from then on the state in memory counts.
    /// One thread calls this.
    pub fn load(&self) -> io::Result<()> {
        if self.held().saved.is_none() {
            let saved = Saved::load(&self.path)?;
            self.held().saved = Some(saved);
        }
        Ok(())
    }

    /// The state; `None` while the file is not read.
    pub fn get(&self) -> Option<Saved> {
        self.held().saved.clone()
    }

    /// Whether a player hid. While the file is not read, everybody counts as hidden.
    pub fn hides(&self, uuid: &str) -> bool {
        let held = self.held();
        held.saved.as_ref().is_none_or(|s| s.hidden.contains(uuid))
    }

    /// Changes the state. `false`, and nothing happens, while the file is not read and after
    /// [`Keeper::close`]: a later change might never be written, or replace the file of the
    /// plugin loaded after a reload.
    pub fn change(&self, change: impl FnOnce(&mut Saved)) -> bool {
        let mut held = self.held();
        let closed = held.closed;
        let Some(saved) = held.saved.as_mut().filter(|_| !closed) else {
            return false;
        };
        let before = saved.clone();
        change(saved);
        if *saved != before {
            held.changed = true;
            self.wake.notify_all();
        }
        true
    }

    /// Writes the file when the state changed.
    pub fn write(&self) -> io::Result<()> {
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut held = self.held();
        if !std::mem::take(&mut held.changed) {
            return Ok(());
        }
        let Some(saved) = held.saved.clone() else {
            return Ok(());
        };
        drop(held);
        let written = saved.save(&self.path);
        if written.is_err() {
            self.held().changed = true;
        }
        written
    }

    /// Writes changes as they come, until [`Keeper::close`].
    pub fn keep(&self, warn: impl Fn(io::Error)) {
        let mut warned = false;
        loop {
            let held = self
                .wake
                .wait_while(self.held(), |held| !held.changed && !held.closed)
                .unwrap_or_else(PoisonError::into_inner);
            if !held.changed {
                return;
            }
            drop(held);
            let Err(error) = self.write() else {
                warned = false;
                continue;
            };
            if !std::mem::replace(&mut warned, true) {
                warn(error);
            }
            let held = self
                .wake
                .wait_timeout_while(self.held(), RETRY, |held| !held.closed);
            if held.unwrap_or_else(PoisonError::into_inner).0.closed {
                return;
            }
        }
    }

    /// Ends [`Keeper::keep`].
    pub fn close(&self) {
        self.held().closed = true;
        self.wake.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::files::tests::TempDir;

    #[test]
    fn what_admins_set_survives_a_restart() {
        let dir = TempDir::new("saved");
        let path = dir.path().join("state.json");
        assert_eq!(Saved::load(&path).unwrap(), Saved::default());
        let saved = Saved {
            paused: true,
            frozen: ["a".to_owned()].into(),
            ..Saved::default()
        };
        saved.save(&path).unwrap();
        assert_eq!(Saved::load(&path).unwrap(), saved);
        files::write(&path, b"{").unwrap();
        assert!(Saved::load(&path).is_err());
    }

    #[test]
    fn nothing_is_written_before_the_file_was_read() {
        let dir = TempDir::new("keeper");
        let path = dir.path().join("state.json");
        files::write(&path, br#"{"hidden":["old"]}"#).unwrap();
        let keeper = Keeper::new(path.clone());
        let hide = |saved: &mut Saved| {
            saved.hidden.insert("new".to_owned());
        };
        // A command that comes while the plugin starts.
        assert!(!keeper.change(hide) && keeper.hides("anybody"));
        keeper.write().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"hidden":["old"]}"#);
        keeper.load().unwrap();
        assert!(keeper.hides("old") && !keeper.hides("anybody"));
        assert!(keeper.change(hide));
        keeper.close();
        // What comes after the plugin was told to stop is refused.
        assert!(!keeper.change(|saved| saved.paused = true));
        keeper.keep(|error| panic!("{error}"));
        let hidden = Saved::load(&path).unwrap().hidden;
        assert_eq!(hidden.into_iter().collect::<Vec<_>>(), ["new", "old"]);
    }

    #[test]
    fn a_damaged_file_is_not_replaced() {
        let dir = TempDir::new("keeper-damaged");
        let path = dir.path().join("state.json");
        files::write(&path, b"{").unwrap();
        let keeper = Keeper::new(path.clone());
        assert!(keeper.load().is_err());
        assert!(!keeper.change(|saved| saved.paused = true));
        keeper.write().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
    }
}
