use std::collections::{BTreeMap, BTreeSet};
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{BufReader, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use rustix::fs::OFlags;
use rustix::process::geteuid;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::activity::Activity;
use crate::config::GroupBy;

#[derive(Deserialize, Serialize)]
pub enum Cursor {
    Window {
        since: i64,
        seen: BTreeMap<String, i128>,
        sweep: Option<Sweep>,
        // Absent on 0.1.0 release windows. Keep the original display IDs
        // during the first upgraded sweep, then an empty map thereafter.
        #[serde(skip_serializing_if = "Option::is_none")]
        legacy_release_ids: Option<BTreeMap<String, i128>>,
    },
    Head(Option<String>),
    Range {
        base: Option<String>,
        head: String,
        next_page: usize,
    },
    Tags(TagCursor),
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct TagCursor {
    pub seen: BTreeSet<String>,
    pub initialized: bool,
    pub scan: Option<PageBoundary>,
    // Keep this batch separate until the release list has been checked.
    pub pending: BTreeSet<String>,
    pub releases: Option<PageBoundary>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct PageBoundary {
    pub next_page: usize,
    #[serde(default)]
    pub anchor: String,
    // Release verification compares the displacement of two page starts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub front: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Sweep {
    pub started: i64,
    pub baseline: bool,
    // Keep next_page and anchor at their original locations in state.json.
    #[serde(flatten)]
    pub boundary: PageBoundary,
}

#[derive(Deserialize, Serialize)]
pub struct State {
    version: u8,
    pub group_by: GroupBy,
    pub unread: Vec<Activity>,
    pub cursors: BTreeMap<String, Cursor>,
    pub retry_after: BTreeMap<String, i64>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            group_by: GroupBy::default(),
            unread: Vec::new(),
            cursors: BTreeMap::new(),
            retry_after: BTreeMap::new(),
        }
    }
}

impl State {
    pub fn record(&mut self, items: &[Activity]) {
        if !items.is_empty() {
            self.unread
                .retain(|old| !items.iter().any(|new| new.replaces(old)));
            self.unread.splice(0..0, items.iter().cloned());
        }
    }
}

fn private_dir(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.uid() == geteuid().as_raw() && meta.mode() & 0o077 == 0,
        "expected a private directory you own (mode 0700, no symlink)"
    );
    Ok(())
}

fn private_file(path: &Path, create: bool) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(create)
        .create(create)
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.uid() == geteuid().as_raw() && meta.mode() & 0o177 == 0,
        "expected a private regular file you own (mode 0600, no symlink)"
    );
    Ok(file)
}

pub fn open_token_file(path: &Path) -> Result<File> {
    private_dir(path.parent().context("missing token directory")?)?;
    private_file(path, false)
}

pub struct Store(pub PathBuf);

impl Store {
    pub fn load(&self) -> Result<State> {
        if !self.0.try_exists()? {
            return Ok(State::default());
        }
        private_dir(&self.0).context("check state directory permissions")?;
        let path = self.0.join("state.json");
        if let Err(e) = path.symlink_metadata() {
            if e.kind() == ErrorKind::NotFound {
                return Ok(State::default());
            }
            return Err(e.into());
        }
        let file = private_file(&path, false).context("cannot open state.json")?;
        let state: State = serde_json::from_reader(BufReader::new(file))
            .map_err(|_| anyhow::anyhow!("invalid state.json; preserve it before recovery"))?;
        ensure!(state.version == 1, "unsupported state.json version");
        Ok(state)
    }

    /// Serialize writers across the network scan and cursor update. Readers see
    /// either the old snapshot or the new one and never wait for the network.
    pub fn update<T>(&self, change: impl FnOnce(&mut State) -> T) -> Result<T> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.0)?;
        private_dir(&self.0).context("check state directory permissions")?;
        let lock = private_file(&self.0.join("write.lock"), true)?;
        lock.try_lock()
            .context("another command is updating the inbox; retry shortly")?;
        let mut state = self.load()?;
        let result = change(&mut state);
        let mut tmp = NamedTempFile::new_in(&self.0)?;
        serde_json::to_writer(&mut tmp, &state)?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(self.0.join("state.json"))?;
        File::open(&self.0)?.sync_all()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn private_state_is_atomic_and_excludes_other_writers() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store(tmp.path().join("app"));
        assert!(store.load().unwrap().cursors.is_empty());
        assert!(!store.0.exists());
        store
            .update(|state| {
                state.cursors.insert("repo".into(), Cursor::Head(None));
                assert!(store.update(|_| ()).is_err());
                assert!(store.load().unwrap().cursors.is_empty());
            })
            .unwrap();
        assert!(store.load().unwrap().cursors.contains_key("repo"));
        let path = store.0.join("state.json");
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        fs::write(&path, "broken").unwrap();
        assert!(store.update(|_| ()).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "broken");
    }

    #[test]
    fn tokens_must_be_private_regular_single_line_files() {
        let read_token = |path: &Path| crate::credential::Credential::File(path.into()).read();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.join("token");
        File::create(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        for ending in ["", "\n", "\r\n", "\n\n"] {
            fs::write(&path, format!("example-token{ending}")).unwrap();
            assert_eq!(read_token(&path).unwrap(), "example-token");
        }
        fs::write(&path, "t".repeat(8192)).unwrap();
        assert_eq!(read_token(&path).unwrap().len(), 8192);
        let link = dir.join("link");
        symlink(&path, &link).unwrap();
        assert!(read_token(&link).is_err());
        for invalid in ["", "a\nb", "a b", "a\r\nEnv: value", &"t".repeat(8193)] {
            fs::write(&path, invalid).unwrap();
            assert!(read_token(&path).is_err());
        }
        fs::write(&path, "example-token").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_token(&path).is_err());
    }
}
