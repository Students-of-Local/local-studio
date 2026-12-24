use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::link::Access;
use crate::wire::{Action, Item, Model, Project, Row, Thread};

const THREADS_KEPT: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedHost {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) routes: Vec<String>,
    #[serde(default)]
    pub(crate) access: Option<Access>,
    #[serde(default)]
    pub(crate) last: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedInbox {
    pub(crate) rows: Vec<Row>,
    pub(crate) projects: Vec<Project>,
    pub(crate) models: Vec<Model>,
    #[serde(default)]
    pub(crate) kept: HashMap<String, i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedThread {
    pub(crate) first: u64,
    pub(crate) items: Vec<Item>,
    pub(crate) info: Option<Thread>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pending {
    pub(crate) id: String,
    pub(crate) host: String,
    pub(crate) at: i64,
    pub(crate) action: Action,
    #[serde(default)]
    pub(crate) error: Option<String>,
    #[serde(skip)]
    pub(crate) sent: bool,
    #[serde(skip)]
    pub(crate) parts: Option<Parts>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Parts {
    pub(crate) bytes: Vec<u8>,
    pub(crate) held: usize,
    pub(crate) sent: Option<usize>,
}

pub(crate) struct Disk {
    root: PathBuf,
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    rmp_serde::from_slice(&std::fs::read(path).ok()?).ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    Always,
    AsCopy,
}

fn write<T: Serialize>(path: &Path, keep: Keep, value: &T) -> io::Result<()> {
    let bytes = rmp_serde::to_vec_named(value).map_err(io::Error::other)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(&bytes)?;
    if keep == Keep::Always {
        file.sync_all()?;
    }
    drop(file);
    std::fs::rename(temporary, path)
}

impl Disk {
    pub(crate) fn open(root: PathBuf) -> io::Result<Self> {
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    pub(crate) fn hosts(&self) -> Vec<SavedHost> {
        read(&self.root.join("hosts")).unwrap_or_default()
    }

    pub(crate) fn save_hosts(&self, hosts: &[SavedHost]) -> io::Result<()> {
        write(&self.root.join("hosts"), Keep::Always, &hosts)
    }

    pub(crate) fn outbox(&self) -> Vec<Pending> {
        read(&self.root.join("outbox")).unwrap_or_default()
    }

    pub(crate) fn save_outbox(&self, pending: &[&Pending]) -> io::Result<()> {
        write(&self.root.join("outbox"), Keep::Always, &pending)
    }

    pub(crate) fn inbox(&self, host: &str) -> SavedInbox {
        read(&self.folder(host).join("inbox")).unwrap_or_default()
    }

    pub(crate) fn save_inbox(&self, host: &str, inbox: &SavedInbox) -> io::Result<()> {
        write(&self.folder(host).join("inbox"), Keep::AsCopy, inbox)
    }

    pub(crate) fn thread(&self, host: &str, thread: &str) -> Option<SavedThread> {
        read(&self.thread_file(host, thread)?)
    }

    pub(crate) fn holds(&self, host: &str, thread: &str) -> bool {
        self.thread_file(host, thread).is_some_and(|path| path.exists())
    }

    pub(crate) fn save_thread(&self, host: &str, thread: &str, saved: &SavedThread) -> io::Result<()> {
        let Some(path) = self.thread_file(host, thread) else { return Ok(()) };
        let fresh = !path.exists();
        write(&path, Keep::AsCopy, saved)?;
        if fresh {
            self.trim(host)?;
        }
        Ok(())
    }

    pub(crate) fn forget_host(&self, host: &str) -> io::Result<()> {
        match std::fs::remove_dir_all(self.folder(host)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            Ok(()) | Err(_) => Ok(()),
        }
    }

    fn folder(&self, host: &str) -> PathBuf {
        self.root.join("cache").join(host)
    }

    fn thread_file(&self, host: &str, thread: &str) -> Option<PathBuf> {
        let plain = !thread.is_empty() && thread.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        plain.then(|| self.folder(host).join("threads").join(thread))
    }

    fn trim(&self, host: &str) -> io::Result<()> {
        let mut files: Vec<_> = std::fs::read_dir(self.folder(host).join("threads"))?
            .flatten()
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
            .collect();
        files.sort_unstable_by(|left, right| right.cmp(left));
        for (_, path) in files.into_iter().skip(THREADS_KEPT) {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }
}
