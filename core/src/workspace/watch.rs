use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use super::git;

const QUIET: Duration = Duration::from_millis(300);

type Folders = Arc<Mutex<BTreeMap<String, Vec<PathBuf>>>>;

pub(crate) struct GitWatcher {
    watcher: Mutex<Option<RecommendedWatcher>>,
    folders: Folders,
}

fn relevant(path: &Path) -> bool {
    let text = path.to_string_lossy();
    if text.contains("/logs/") || text.contains("/objects/") {
        return false;
    }
    matches!(path.file_name().and_then(OsStr::to_str), Some("HEAD" | "index" | "packed-refs"))
        || text.contains("/refs/")
}

impl GitWatcher {
    pub(crate) fn new(changed: mpsc::UnboundedSender<String>) -> Self {
        let folders = Folders::default();
        let lookup = Arc::clone(&folders);
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Some(event) = event.ok().filter(|event| !event.kind.is_access()) else { return };
            let paths: Vec<&PathBuf> = event.paths.iter().filter(|path| relevant(path)).collect();
            let folders = lookup.lock().unwrap_or_else(PoisonError::into_inner);
            for (project, roots) in folders.iter() {
                if roots.iter().any(|root| paths.iter().any(|path| path.starts_with(root))) {
                    let _ = changed.send(project.clone());
                }
            }
        })
        .ok();
        Self { watcher: Mutex::new(watcher), folders }
    }

    pub(crate) async fn set_projects(&self, projects: Vec<String>) -> Vec<String> {
        let wanted: BTreeSet<String> = projects.into_iter().collect();
        let current: BTreeSet<String> =
            self.folders.lock().unwrap_or_else(PoisonError::into_inner).keys().cloned().collect();
        for project in current.difference(&wanted) {
            self.unwatch(project);
        }
        let mut added = Vec::new();
        for project in wanted.difference(&current) {
            let Some((git_dir, common)) = git::watch_dirs(Path::new(project)).await else { continue };
            let separate = common != git_dir;
            let mut targets =
                vec![(git_dir, RecursiveMode::NonRecursive), (common.join("refs"), RecursiveMode::Recursive)];
            if separate {
                targets.push((common, RecursiveMode::NonRecursive));
            }
            self.watch(project, targets);
            added.push(project.clone());
        }
        added
    }

    fn watch(&self, project: &str, targets: Vec<(PathBuf, RecursiveMode)>) {
        let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(watcher) = watcher.as_mut() else { return };
        self.route(project, targets.iter().map(|(path, _)| path.clone()).collect());
        let mut roots = Vec::with_capacity(targets.len());
        for (path, mode) in targets {
            if watcher.watch(&path, mode).is_ok() {
                roots.push(path);
            }
        }
        self.route(project, roots);
    }

    fn route(&self, project: &str, roots: Vec<PathBuf>) {
        self.folders.lock().unwrap_or_else(PoisonError::into_inner).insert(project.to_string(), roots);
    }

    fn unwatch(&self, project: &str) {
        let mut folders = self.folders.lock().unwrap_or_else(PoisonError::into_inner);
        let mut roots = folders.remove(project).unwrap_or_default();
        roots.retain(|root| !folders.values().any(|others| others.contains(root)));
        drop(folders);
        let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(watcher) = watcher.as_mut() else { return };
        for root in roots {
            let _ = watcher.unwatch(&root);
        }
    }

    pub(crate) fn stop(&self) {
        self.watcher.lock().unwrap_or_else(PoisonError::into_inner).take();
        self.folders.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

pub(crate) async fn debounce(mut changed: mpsc::UnboundedReceiver<String>, mut emit: impl FnMut(String)) {
    while let Some(first) = changed.recv().await {
        let mut pending = BTreeSet::from([first]);
        while let Ok(Some(project)) = tokio::time::timeout(QUIET, changed.recv()).await {
            pending.insert(project);
        }
        for project in pending {
            emit(project);
        }
    }
}
