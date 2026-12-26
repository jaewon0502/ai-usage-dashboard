//! Keeps one verified copy of the history file in a synced folder, such as Google Drive.
//!
//! The history is the only record of old usage. SQLite files in use must not live in a
//! synced folder, so a finished copy goes there each time the history changes, on a
//! thread of its own: macOS may hold the first write until the person allows it.

use crate::index::Result;
use nuri_api::Cloud;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NAME: &str = "usage-history.sqlite3";
const RETRY: Duration = Duration::from_secs(600);

#[derive(Deserialize)]
struct Config {
    folder: PathBuf,
}

/// What the synced folder holds, kept in `data/sync-state.json`.
#[derive(Serialize, Deserialize, Default, Clone)]
struct Held {
    version: String,
    at: i64,
    requests: i64,
}

#[derive(Default)]
struct Inner {
    held: Held,
    running: bool,
    tried: Option<Instant>,
    behind_since: i64,
}

pub struct CloudCopy {
    folder: PathBuf,
    data: PathBuf,
    inner: Mutex<Inner>,
}

impl CloudCopy {
    /// `None` without a `sync.json`: then nothing leaves the data folder.
    pub fn from(config: &Path, data: &Path) -> Result<Option<Arc<Self>>> {
        let text = match std::fs::read(config) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        let Config { folder } = serde_json::from_slice(&text)?;
        let held = std::fs::read(data.join("sync-state.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Ok(Some(Arc::new(Self {
            folder,
            data: data.into(),
            inner: Mutex::new(Inner {
                held,
                ..Inner::default()
            }),
        })))
    }

    /// Starts a copy when the history has a newer version, and says how things stand.
    pub fn offer(self: &Arc<Self>, version: &str, now: i64) -> Cloud {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if inner.held.version == version {
            inner.behind_since = 0;
        } else {
            if inner.behind_since == 0 {
                inner.behind_since = now;
            }
            let rested = inner.tried.is_none_or(|t| t.elapsed() > RETRY);
            if !inner.running && rested {
                (inner.running, inner.tried) = (true, Some(Instant::now()));
                let (sync, version) = (Arc::clone(self), version.to_string());
                std::thread::spawn(move || sync.run(version, now));
            }
        }
        Cloud {
            on: true,
            drive: self.folder.to_string_lossy().contains("/GoogleDrive-"),
            at: inner.held.at,
            behind_since: inner.behind_since,
        }
    }

    fn run(&self, version: String, at: i64) {
        let least = self.inner.lock().map_or(0, |i| i.held.requests);
        let result = copy(&self.data, &self.folder, least).and_then(|requests| {
            let held = Held {
                version,
                at,
                requests,
            };
            std::fs::write(
                self.data.join("sync-state.json"),
                serde_json::to_vec(&held)?,
            )?;
            Ok(held)
        });
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        match result {
            Ok(held) => (inner.held, inner.behind_since) = (held, 0),
            Err(e) => eprintln!("history copy failed: {e}"),
        }
        inner.running = false;
    }
}

fn digest(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut part = vec![0; 1 << 20];
    loop {
        match file.read(&mut part)? {
            0 => return Ok(hash.finalize().into()),
            n => hash.update(&part[..n]),
        }
    }
}

/// Empties or makes a file. A new one is for this account alone: it holds titles.
pub fn private(path: &Path) -> io::Result<File> {
    File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

/// Copies the history and returns its number of requests. A damaged history, or one
/// with fewer requests than the copy already there, never replaces that copy.
fn copy(data: &Path, folder: &Path, least: i64) -> Result<i64> {
    let work = data.join("usage-history.copy");
    let _ = std::fs::remove_file(&work);
    let result = (|| {
        let source = Connection::open(data.join(NAME))?;
        source.busy_timeout(Duration::from_secs(30))?;
        private(&work)?;
        source.execute("VACUUM INTO ?", [work.to_string_lossy()])?;
        let db = Connection::open(&work)?;
        let sound: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if sound != "ok" {
            return Err(format!("the history is damaged: {sound}").into());
        }
        let requests: i64 = db.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
        drop(db);
        if requests < least {
            return Err(format!("the history shrank from {least} to {requests} requests").into());
        }
        std::fs::create_dir_all(folder)?;
        // Written in place, so the drive keeps the earlier copy as an older version.
        let target = folder.join(NAME);
        let mut out = private(&target)?;
        io::copy(&mut File::open(&work)?, &mut out)?;
        out.flush()?;
        out.sync_all()?;
        drop(out);
        if digest(&work)? != digest(&target)? {
            return Err("the copy differs from the history".into());
        }
        Ok(requests)
    })();
    let _ = std::fs::remove_file(&work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn history(name: &str, requests: usize) -> Temp {
        let dir = std::env::temp_dir().join(format!("nuri-sync-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Connection::open(dir.join(NAME)).unwrap();
        db.execute_batch("CREATE TABLE events (id INTEGER)")
            .unwrap();
        for i in 0..requests as i64 {
            db.execute("INSERT INTO events VALUES (?)", [i]).unwrap();
        }
        Temp(dir)
    }

    #[test]
    fn a_smaller_or_damaged_history_never_replaces_the_copy() {
        let t = history("copy", 3);
        let cloud = t.0.join("cloud/nuri");
        assert_eq!(copy(&t.0, &cloud, 0).unwrap(), 3);
        let mode = std::fs::metadata(cloud.join(NAME)).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
        let good = std::fs::read(cloud.join(NAME)).unwrap();
        assert!(copy(&t.0, &cloud, 4)
            .unwrap_err()
            .to_string()
            .contains("shrank"));
        std::fs::write(t.0.join(NAME), "not a database at all").unwrap();
        assert!(copy(&t.0, &cloud, 0).is_err());
        assert_eq!(std::fs::read(cloud.join(NAME)).unwrap(), good);
        assert!(!t.0.join("usage-history.copy").exists());
    }

    #[test]
    fn copies_once_per_version_and_remembers_it() {
        let t = history("offer", 2);
        let config = t.0.join("sync.json");
        assert!(CloudCopy::from(&config, &t.0).unwrap().is_none());
        let folder = t.0.join("cloud");
        std::fs::write(&config, serde_json::json!({ "folder": folder }).to_string()).unwrap();
        let sync = CloudCopy::from(&config, &t.0).unwrap().unwrap();
        assert_eq!(sync.offer("v1", 1000).behind_since, 1000);
        let mut state = sync.offer("v1", 2000);
        for _ in 0..200 {
            if state.at == 1000 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            state = sync.offer("v1", 2000);
        }
        assert_eq!((state.at, state.behind_since), (1000, 0));
        assert!(folder.join(NAME).exists());
        // A new server knows the copy is current, and a failed one is not forgotten.
        let sync = CloudCopy::from(&config, &t.0).unwrap().unwrap();
        assert_eq!(sync.offer("v1", 3000).behind_since, 0);
        assert_eq!(sync.offer("v2", 4000).behind_since, 4000);
    }
}
