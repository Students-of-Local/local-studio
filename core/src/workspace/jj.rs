use std::collections::{BTreeSet, HashSet, VecDeque};
use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;

use futures_util::{Stream, StreamExt as _};
use gix::ObjectId;
use jj_lib::backend::{CommitId, MergedTreeValue, MergedTreeValueExt as _, TreeId, TreeValue};
use jj_lib::commit::Commit;
use jj_lib::config::{ConfigLayer, ConfigSource, StackedConfig};
use jj_lib::conflict_labels::ConflictLabels;
use jj_lib::conflicts::{choose_materialized_conflict_marker_len, extract_as_single_hunk, parse_conflict};
use jj_lib::default_backend_factories::{
    default_backend_factories, default_working_copy_factories, default_workspace_loader_factory,
};
use jj_lib::files::try_merge;
use jj_lib::git::get_git_backend;
use jj_lib::git_backend::GitBackend;
use jj_lib::gitignore::GitIgnoreFile;
use jj_lib::local_working_copy::LocalWorkingCopy;
use jj_lib::matchers::{EverythingMatcher, FilesMatcher, NothingMatcher};
use jj_lib::merge::Merge;
use jj_lib::merged_tree::MergedTree;
use jj_lib::object_id::ObjectId as _;
use jj_lib::op_store::RefTarget;
use jj_lib::op_walk::walk_ancestors;
use jj_lib::ref_name::{RefName, WorkspaceName};
use jj_lib::repo::{ReadonlyRepo, Repo as _};
use jj_lib::repo_path::{RepoPath, RepoPathBuf};
use jj_lib::settings::UserSettings;
use jj_lib::view::View;
use jj_lib::working_copy::{LockedWorkingCopy, SnapshotOptions, WorkingCopy as _};
use jj_lib::workspace::{WorkingCopyFreshness, Workspace};
use tokio::runtime::Handle;

use super::swap::{contents, runs, Replaced, Swap};

const FOLDER: &str = ".jj";
const OURS: &str = ".jj/local-studio";
pub(crate) const STORE: &str = ".jj/repo/store/git";
const FILES: &str = ".jj/working_copy";
const STAGE: &str = ".jj/local-studio-pull";
const HISTORY: usize = 200;
const LARGEST_NEW_FILE: u64 = 1024 * 1024;
pub(crate) const SEEN: &str = "refs/worktree/local-studio";
pub(crate) const PULLING: &str = "refs/worktree/local-studio-pull";
const GIVEN: &str = "given";
const AGAIN: &str = "Files changed during the pull; pull again.";

pub(crate) struct Settled {
    pub(crate) head: String,
    pub(crate) moved: Option<String>,
    pub(crate) index_behind: bool,
    pub(crate) pulled: Option<String>,
    pub(crate) conflicts: Vec<String>,
    pub(crate) refused: Option<String>,
}

pub(crate) struct Upstream {
    pub(crate) commit: String,
    pub(crate) base: String,
    pub(crate) name: String,
    pub(crate) branch: String,
}

fn text(error: impl Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let _ = write!(text, ": {cause}");
        source = cause.source();
    }
    text
}

pub(crate) fn keeps(folder: &Path) -> bool {
    folder.join(OURS).is_file()
}

pub(crate) fn adopt(folder: &Path) -> Result<(), String> {
    if folder.join(FOLDER).exists() {
        return Err("another jj repository is here".to_string());
    }
    let adopted = Handle::current().block_on(begin(folder));
    if adopted.is_err() {
        let _ = std::fs::remove_dir_all(folder.join(FOLDER));
    }
    adopted
}

async fn begin(folder: &Path) -> Result<(), String> {
    let git = gix::open(folder).map_err(text)?;
    let settings = settings(&git)?;
    let made = Workspace::init_internal_git(&settings, folder, WorkspaceName::DEFAULT, git.object_hash());
    let (_, repo) = made.await.map_err(text)?;
    let first = repo.op_store().root_operation_id();
    repo.op_heads_store().update_op_heads(&[repo.op_id().clone()], first).await.map_err(text)?;
    std::fs::write(folder.join(FOLDER).join(".gitignore"), "/*\n").map_err(text)?;
    let objects = git.common_dir().canonicalize().map_err(text)?.join("objects");
    let alternates = backend(&repo)?.git_repo_path().join("objects/info/alternates");
    std::fs::write(alternates, format!("{}\n", objects.display())).map_err(text)?;
    let worktree = Worktree::settled(folder).await?;
    if !worktree.copy.is_empty(worktree.repo.index()).await.map_err(text)? {
        return Err("jj reads other files here than git checked out".to_string());
    }
    std::fs::write(folder.join(OURS), "").map_err(text)
}

pub(crate) fn settle(folder: &Path) -> Result<Settled, String> {
    Handle::current().block_on(async { Worktree::settled(folder).await?.report().await })
}

pub(crate) fn pull(folder: &Path, upstream: &Upstream) -> Result<Settled, String> {
    Handle::current().block_on(merge(folder, upstream))
}

pub(crate) fn unresolved(folder: &Path) -> Result<Vec<String>, String> {
    Handle::current().block_on(async { Worktree::open(folder).await?.unresolved().await })
}

pub(crate) fn pull_undone(folder: &Path, restored: &[String]) -> Result<bool, String> {
    Handle::current().block_on(async { Worktree::open(folder).await?.pull_undone(restored).await })
}

async fn merge(folder: &Path, upstream: &Upstream) -> Result<Settled, String> {
    let worktree = Worktree::settled(folder).await?;
    if worktree.merging()? {
        return Err("The last pull is not finished: resolve what is left and commit it first.".to_string());
    }
    if worktree.git.state().is_some() {
        return Err("Git has a merge, rebase or cherry-pick open here: finish or abort it first.".to_string());
    }
    if worktree.copy.has_conflict() {
        return Err("There are unresolved conflicts: resolve them first.".to_string());
    }
    if worktree.below()?.as_ref() != Some(&worktree.head) {
        return Err("This branch just moved; pull again.".to_string());
    }
    Box::pin(worktree.pull(upstream)).await
}

fn settings(git: &gix::Repository) -> Result<UserSettings, String> {
    let config = git.config_snapshot();
    let [name, email] = ["user.name", "user.email"].map(|key| config.string(key).unwrap_or_default().to_string());
    let mut layer = ConfigLayer::empty(ConfigSource::User);
    for (key, value) in [("user.name", name.as_str()), ("user.email", &email), ("ui.conflict-marker-style", "git")] {
        layer.set_value(key, value).map_err(text)?;
    }
    let mut config = StackedConfig::with_defaults();
    config.add_layer(layer);
    UserSettings::from_config_and_home_dir(config, None).map_err(text)
}

fn ignores(git: &gix::Repository) -> Result<Arc<GitIgnoreFile>, String> {
    let home = std::env::home_dir();
    let excludes = match git.config_snapshot().string("core.excludesFile") {
        Some(path) => Some(jj_lib::file_util::expand_home_path(&path.to_string(), home.as_deref())),
        None => std::env::var_os("XDG_CONFIG_HOME")
            .filter(|folder| !folder.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.map(|home| home.join(".config")))
            .map(|folder| folder.join("git/ignore")),
    };
    let mut ignores = GitIgnoreFile::empty();
    for file in excludes.into_iter().chain([git.common_dir().join("info/exclude")]) {
        ignores = ignores.chain_with_file(RepoPath::root(), file).map_err(text)?;
    }
    Ok(ignores)
}

fn commit_id(hex: &str) -> Result<CommitId, String> {
    CommitId::try_from_hex(hex).ok_or_else(|| format!("`{hex}` is no commit"))
}

fn object(id: &CommitId) -> Result<ObjectId, String> {
    ObjectId::try_from(id.as_bytes()).map_err(text)
}

fn backend(repo: &ReadonlyRepo) -> Result<&GitBackend, String> {
    get_git_backend(repo.store()).map_err(text)
}

fn copy_of(repo: &ReadonlyRepo, view: &View) -> Result<Commit, String> {
    let store = repo.store();
    let id = view.get_wc_commit_id(WorkspaceName::DEFAULT);
    store.get_commit(id.unwrap_or_else(|| store.root_commit_id())).map_err(text)
}

async fn conflicts(folder: &Path, tree: &MergedTree) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let mut paths = tree.conflicts();
    while let Some((path, value)) = paths.next().await {
        let value = value.map_err(text)?;
        let file = path.to_fs_path(folder).map_err(text)?;
        if value.to_file_id_merge().is_some()
            || std::fs::read(file).is_ok_and(|now| now == value.describe(tree.labels()).as_bytes())
        {
            found.push(path.as_internal_file_string().to_string());
        }
    }
    Ok(found)
}

async fn marked(folder: &Path, tree: &MergedTree, path: &RepoPath, value: &MergedTreeValue) -> Result<bool, String> {
    let Ok(now) = std::fs::read(path.to_fs_path(folder).map_err(text)?) else { return Ok(false) };
    let Some(sides) = value.to_file_id_merge() else {
        return Ok(now == value.describe(tree.labels()).as_bytes());
    };
    let sides = sides.simplify();
    let contents = extract_as_single_hunk(&sides, tree.store(), path).await.map_err(text)?;
    if let Some(file) = try_merge(&contents, tree.store().merge_options()) {
        return Ok(now == *file && sides.adds().any(Option::is_none));
    }
    let length = choose_materialized_conflict_marker_len(&contents);
    Ok(parse_conflict(&now, sides.num_sides(), length).is_some())
}

async fn recorded(tree: &MergedTree, path: &RepoPath, value: &MergedTreeValue) -> Result<Option<Vec<u8>>, String> {
    Ok(match value.as_normal() {
        Some(TreeValue::File { id, .. }) => {
            let file = extract_as_single_hunk(&Merge::normal(id.clone()), tree.store(), path).await.map_err(text)?;
            file.into_resolved().ok().map(Vec::from)
        }
        Some(TreeValue::Symlink(id)) => Some(tree.store().read_symlink(path, id).await.map_err(text)?.into_bytes()),
        _ => None,
    })
}

async fn differs(folder: &Path, tree: &MergedTree, paths: &[RepoPathBuf], open: bool) -> Result<Option<usize>, String> {
    for (at, path) in paths.iter().enumerate() {
        let value = tree.path_value(path).await.map_err(text)?;
        let file = path.to_fs_path(folder).map_err(text)?;
        let same = if value.is_absent() {
            std::fs::symlink_metadata(&file).map_or(true, |now| now.is_dir() || now.len() > LARGEST_NEW_FILE)
        } else if value.is_resolved() {
            let ran = matches!(value.as_normal(), Some(TreeValue::File { executable: true, .. }));
            ran == runs(&file) && contents(&file).ok() == recorded(tree, path, &value).await?
        } else {
            !open && value.to_file_id_merge().is_none() || marked(folder, tree, path, &value).await?
        };
        if !same {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

struct Change {
    path: RepoPathBuf,
    file: PathBuf,
    before: MergedTreeValue,
    stays: bool,
}

async fn changes(before: &MergedTree, after: &MergedTree) -> Result<Vec<Change>, String> {
    let mut changes = Vec::new();
    let mut entries = before.diff(after, &EverythingMatcher);
    while let Some(entry) = entries.next().await {
        let values = entry.values.map_err(text)?;
        if !matches!(values.before.as_normal(), Some(TreeValue::GitSubmodule(_))) {
            let file = entry.path.to_fs_path(Path::new("")).map_err(text)?;
            changes.push(Change { path: entry.path, file, before: values.before, stays: values.after.is_present() });
        }
    }
    changes.sort_by_key(|change| change.before.is_absent());
    Ok(changes)
}

fn put(swap: &mut Swap, changes: &[Change]) -> Result<(), String> {
    let mut blocked = BTreeSet::new();
    for Change { file, before, stays, .. } in changes {
        match swap.replace(file, before.is_present(), *stays) {
            Ok(Replaced::Done) => {}
            Ok(Replaced::Changed) => return Err(AGAIN.to_string()),
            Ok(Replaced::InTheWay(path)) => {
                blocked.insert(path.display().to_string());
            }
            Err(error) => return Err(format!("could not replace {}: {error}", file.display())),
        }
    }
    if blocked.is_empty() {
        return Ok(());
    }
    Err(in_the_way(blocked))
}

fn in_the_way(files: BTreeSet<String>) -> String {
    let files = Vec::from_iter(files).join(", ");
    format!("Pull would replace files here that are in no commit: {files}. Commit them or move them away first.")
}

async fn overwritten(after: &MergedTree, now: &MergedTree, head: &MergedTree) -> Result<BTreeSet<String>, String> {
    let mut found = BTreeSet::new();
    let mut conflicts = after.conflicts();
    while let Some((path, value)) = conflicts.next().await {
        let current = now.path_value(&path).await.map_err(text)?;
        let committed = current.is_absent() || current == head.path_value(&path).await.map_err(text)?;
        if !committed && value.map_err(text)?.to_file_id_merge().is_none() {
            found.insert(path.as_internal_file_string().to_string());
        }
    }
    Ok(found)
}

async fn untouched(swap: &Swap, tree: &MergedTree, changes: &[Change]) -> Result<bool, String> {
    for Change { path, file, before, .. } in changes {
        if before.is_present() && swap.old(file).ok() != recorded(tree, path, before).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn read_files(locked: &mut dyn LockedWorkingCopy, git: &gix::Repository) -> Result<MergedTree, String> {
    let options = SnapshotOptions {
        base_ignores: ignores(git)?,
        progress: None,
        start_tracking_matcher: &EverythingMatcher,
        force_tracking_matcher: &NothingMatcher,
        max_new_file_size: LARGEST_NEW_FILE,
    };
    let (tree, _) = locked.snapshot(&options).await.map_err(text)?;
    Ok(tree)
}

fn suits(git: &gix::Repository) -> Result<(), String> {
    let config = git.config_snapshot();
    if config.boolean("core.sparseCheckout") == Some(true) {
        return Err(
            "The open pull needs every file here: run `git sparse-checkout disable`, then try again.".to_string()
        );
    }
    let partial = |name| config.boolean(format!("remote.{name}.promisor").as_str()) == Some(true);
    if git.remote_names().iter().any(partial) {
        return Err("git has only some of the files of this project".to_string());
    }
    Ok(())
}

struct Worktree {
    folder: PathBuf,
    git: gix::Repository,
    head: CommitId,
    index_behind: bool,
    workspace: Workspace,
    repo: Arc<ReadonlyRepo>,
    copy: Commit,
}

impl Worktree {
    async fn open(folder: &Path) -> Result<Self, String> {
        let git = gix::open(folder).map_err(text)?;
        suits(&git)?;
        let head = CommitId::from_bytes(git.head_id().map_err(text)?.as_bytes());
        let workspace = default_workspace_loader_factory()
            .create(folder)
            .map_err(text)?
            .load(&settings(&git)?, &default_backend_factories(), &default_working_copy_factories())
            .map_err(text)?;
        let repo = workspace.load_at_head().await.map_err(text)?;
        let copy = copy_of(&repo, repo.view())?;
        let mut worktree = Self { folder: folder.to_path_buf(), git, head, index_behind: false, workspace, repo, copy };
        worktree.index_behind = worktree.below()?.as_ref() == Some(&worktree.head) && !worktree.seen()?;
        Ok(worktree)
    }

    fn seen(&self) -> Result<bool, String> {
        Ok(self.reference(SEEN)? == Some(object(&self.head)?))
    }

    fn git_is_busy(&self) -> Result<bool, String> {
        let open = std::fs::read_to_string(self.git.git_dir().join("MERGE_HEAD")).unwrap_or_default();
        let open = ObjectId::from_hex(open.trim().as_bytes()).ok();
        let ours = open.is_some() && open == self.reference(PULLING)?;
        Ok(!ours && self.git.state().is_some())
    }

    fn unnamed(&self, id: &CommitId) -> Result<Option<Commit>, String> {
        let store = self.repo.store();
        if id == store.root_commit_id() || *id == self.head {
            return Ok(None);
        }
        let commit = store.get_commit(id).map_err(text)?;
        Ok(commit.description().is_empty().then_some(commit))
    }

    fn uncommitted(&self) -> Result<Vec<Commit>, String> {
        let mut found = vec![self.copy.clone()];
        while let Some(below) = found.last().and_then(|commit| commit.parent_ids().first()) {
            let Some(commit) = self.unnamed(below)? else { break };
            found.push(commit);
        }
        Ok(found)
    }

    fn pulled(&self) -> Result<Option<CommitId>, String> {
        let given = self.repo.view().get_local_tag(RefName::new(GIVEN)).as_normal();
        let uncommitted = self.uncommitted()?;
        let mut merged = uncommitted.iter().filter_map(|commit| commit.parent_ids().get(1));
        Ok(merged.find(|theirs| Some(*theirs) == given).cloned())
    }

    fn on_root(&self) -> Result<bool, String> {
        Ok(self.below()?.is_none_or(|below| below == *self.repo.store().root_commit_id()))
    }

    async fn settled(folder: &Path) -> Result<Self, String> {
        Box::pin(Self::open(folder).await?.settle()).await
    }

    fn below(&self) -> Result<Option<CommitId>, String> {
        Ok(self.uncommitted()?.last().and_then(|commit| commit.parent_ids().first()).cloned())
    }

    fn reference(&self, name: &str) -> Result<Option<ObjectId>, String> {
        let found = self.git.try_find_reference(name).map_err(text)?;
        Ok(found.and_then(|found| found.try_id().map(gix::Id::detach)))
    }

    fn merging(&self) -> Result<bool, String> {
        if self.pulled()?.is_some() {
            return Ok(true);
        }
        for commit in self.uncommitted()? {
            for id in commit.parent_ids().iter().skip(1) {
                if self.unnamed(id)?.is_none() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn git_left(&self) -> Result<bool, String> {
        if self.on_root()? || self.reference(PULLING)?.is_some() && !self.git.git_dir().join("MERGE_HEAD").is_file() {
            return Ok(true);
        }
        Ok(self.below()?.as_ref() != Some(&self.head) && !self.seen()?)
    }

    async fn learn(self, id: &CommitId) -> Result<Self, String> {
        let git = backend(&self.repo)?.git_repo();
        let mut roots = String::new();
        let mut read = HashSet::new();
        let mut queue = VecDeque::from([id.clone()]);
        while let Some(id) = queue.pop_front() {
            if self.repo.index().has_id(&id).await.map_err(text)? || !read.insert(id.clone()) {
                continue;
            }
            let commit = git.find_commit(object(&id)?).map_err(text)?;
            let parents: Vec<ObjectId> = commit.parent_ids().map(gix::Id::detach).collect();
            if read.len() > HISTORY || parents.iter().any(|parent| !git.has_object(parent)) {
                let _ = writeln!(roots, "{}", id.hex());
            } else {
                queue.extend(parents.iter().map(|parent| CommitId::from_bytes(parent.as_bytes())));
            }
        }
        if read.is_empty() {
            return Ok(self);
        }
        let shallow = git.shallow_file().map_err(text)?;
        roots.push_str(&std::fs::read_to_string(&shallow).unwrap_or_default());
        std::fs::write(&shallow, roots).map_err(text)?;
        let learned = Self::open(&self.folder).await?;
        backend(&learned.repo)?.import_head_commits([id]).map_err(text)?;
        Ok(learned)
    }

    async fn follow_git(self) -> Result<Self, String> {
        let head = self.head.clone();
        let mut worktree = self.learn(&head).await?;
        let mut change = worktree.repo.start_transaction();
        let commit = worktree.repo.store().get_commit(&head).map_err(text)?;
        change.repo_mut().add_head(&commit).await.map_err(text)?;
        if worktree.on_root()? {
            change.repo_mut().set_local_tag_target(RefName::new(GIVEN), RefTarget::normal(head));
        }
        let mut copy = change.repo_mut().check_out(WorkspaceName::DEFAULT.to_owned(), &commit).await.map_err(text)?;
        let left = &worktree.copy;
        let view = change.repo().view();
        if left.id() != worktree.repo.store().root_commit_id()
            && left.description().is_empty()
            && view.heads().contains(left.id())
            && view.local_bookmarks_for_commit(left.id()).next().is_none()
        {
            change.repo_mut().record_abandoned_commit(left);
        }
        change.repo_mut().rebase_descendants().await.map_err(text)?;
        let mut locked = worktree.workspace.start_working_copy_mutation().await.map_err(text)?;
        locked.locked_wc().reset(&copy).await.map_err(text)?;
        let tree = read_files(locked.locked_wc(), &worktree.git).await?;
        if tree.tree_ids_and_labels() != copy.tree().tree_ids_and_labels() {
            copy = change.repo_mut().rewrite_commit(&copy).await.set_tree(tree).write().await.map_err(text)?;
            change.repo_mut().rebase_descendants().await.map_err(text)?;
        }
        let repo = change.commit("follow git").await.map_err(text)?;
        locked.finish(repo.op_id().clone()).await.map_err(text)?;
        worktree.repo = repo;
        worktree.copy = copy;
        Ok(worktree)
    }

    async fn settle(self) -> Result<Self, String> {
        let mut worktree = if self.git_left()? { Box::pin(self.follow_git()).await? } else { self };
        let mut locked = worktree.workspace.start_working_copy_mutation().await.map_err(text)?;
        match WorkingCopyFreshness::check_stale(locked.locked_wc(), &worktree.copy, &worktree.repo)
            .await
            .map_err(text)?
        {
            WorkingCopyFreshness::Fresh => {}
            WorkingCopyFreshness::Updated(operation) => {
                worktree.repo = worktree.repo.reload_at(&operation).await.map_err(text)?;
                worktree.copy = copy_of(&worktree.repo, worktree.repo.view())?;
            }
            WorkingCopyFreshness::WorkingCopyStale | WorkingCopyFreshness::SiblingOperation => {
                return Err("jj is ahead of these files; run `jj workspace update-stale` here.".to_string());
            }
        }
        let tree = read_files(locked.locked_wc(), &worktree.git).await?;
        if tree.tree_ids_and_labels() != worktree.copy.tree().tree_ids_and_labels() {
            let mut change = worktree.repo.start_transaction();
            change.set_is_snapshot(true);
            worktree.copy =
                change.repo_mut().rewrite_commit(&worktree.copy).await.set_tree(tree).write().await.map_err(text)?;
            change.repo_mut().rebase_descendants().await.map_err(text)?;
            worktree.repo = change.commit("snapshot working copy").await.map_err(text)?;
        }
        locked.finish(worktree.repo.op_id().clone()).await.map_err(text)?;
        Ok(worktree)
    }

    async fn report(self) -> Result<Settled, String> {
        let moved = self.below()?.filter(|below| *below != self.head);
        let busy = self.git_is_busy()?;
        if busy && moved.is_some() {
            return Err("git has another step open here".to_string());
        }
        Ok(Settled {
            head: self.head.hex(),
            refused: moved.as_ref().map_or(Ok(None), |moved| self.refused(moved))?,
            moved: moved.map(|moved| moved.hex()),
            index_behind: self.index_behind && !busy,
            pulled: self.pulled()?.map(|pulled| pulled.hex()),
            conflicts: conflicts(&self.folder, &self.copy.tree()).await?,
        })
    }

    fn refused(&self, tip: &CommitId) -> Result<Option<String>, String> {
        let cut = backend(&self.repo)?.git_repo().is_shallow().map_err(text)?;
        let mut read = HashSet::new();
        let mut queue = vec![tip.clone()];
        while let Some(id) = queue.pop() {
            if self.git.has_object(object(&id)?) || !read.insert(id.clone()) {
                continue;
            }
            let commit = self.repo.store().get_commit(&id).map_err(text)?;
            let title = commit.description().lines().next().unwrap_or_default();
            if commit.has_conflict() {
                return Ok(Some(format!(
                    "The jj commit \"{title}\" still has conflicts. Resolve them in the files, then run `jj squash` here."
                )));
            }
            if cut && commit.parent_ids().contains(self.repo.store().root_commit_id()) {
                return Ok(Some(format!("The jj commit \"{title}\" lost the history below it. Run `jj undo` here.")));
            }
            queue.extend(commit.parent_ids().iter().cloned());
        }
        Ok(None)
    }

    fn tree(&self, commit: &CommitId) -> Result<TreeId, String> {
        let git = backend(&self.repo)?.git_repo();
        let commit = git.find_commit(object(commit)?).map_err(text)?;
        Ok(TreeId::from_bytes(commit.tree_id().map_err(text)?.as_bytes()))
    }

    async fn pull(self, upstream: &Upstream) -> Result<Settled, String> {
        let theirs = commit_id(&upstream.commit)?;
        let base = commit_id(&upstream.base)?;
        let mut worktree = self.learn(&theirs).await?;
        let head = worktree.head.clone();
        let store = Arc::clone(worktree.repo.store());
        let ours = MergedTree::resolved(Arc::clone(&store), worktree.tree(&head)?);
        let trees = Merge::from_vec(vec![worktree.tree(&head)?, worktree.tree(&base)?, worktree.tree(&theirs)?]);
        let labels = vec![upstream.branch.clone(), "their last common commit".to_string(), upstream.name.clone()];
        let merged = MergedTree::new(store, trees, ConflictLabels::from_vec(labels)).resolve().await.map_err(text)?;
        let mut change = worktree.repo.start_transaction();
        let commit = worktree.repo.store().get_commit(&theirs).map_err(text)?;
        change.repo_mut().add_head(&commit).await.map_err(text)?;
        change.repo_mut().set_local_tag_target(RefName::new(GIVEN), RefTarget::normal(theirs.clone()));
        let parents = if base == head {
            vec![theirs]
        } else if merged.has_conflict() || worktree.git_must_commit() {
            vec![head, theirs]
        } else {
            let merge = change
                .repo_mut()
                .new_commit(vec![head, theirs], merged.clone())
                .set_description(format!("Merge {} into {}\n", upstream.name, upstream.branch));
            vec![merge.write().await.map_err(text)?.id().clone()]
        };
        let files = Merge::from_vec(vec![
            (merged, upstream.name.clone()),
            (ours.clone(), "the last commit".to_string()),
            (worktree.copy.tree(), upstream.branch.clone()),
        ]);
        let tree = MergedTree::merge(files).await.map_err(text)?;
        let blocked = overwritten(&tree, &worktree.copy.tree(), &ours).await?;
        if !blocked.is_empty() {
            return Err(in_the_way(blocked));
        }
        let copy = change.repo_mut().rewrite_commit(&worktree.copy).await.set_parents(parents).set_tree(tree);
        let copy = copy.generate_new_change_id().write().await.map_err(text)?;
        change.repo_mut().rebase_descendants().await.map_err(text)?;
        let [stage, files] = [STAGE, FILES].map(|name| worktree.folder.join(name));
        let store = Arc::clone(worktree.repo.store());
        let staged = LocalWorkingCopy::load(store, stage.clone(), files, worktree.repo.settings());
        let mut locked = staged.map_err(text)?.start_mutation().await.map_err(text)?;
        if locked.old_operation_id() != worktree.repo.op_id() {
            return Err(AGAIN.to_string());
        }
        let mut swap = Swap::begin(&worktree.folder, stage).map_err(text)?;
        let written = async {
            locked.check_out(&copy).await.map_err(text)?;
            let before = worktree.copy.tree();
            let changes = changes(&before, &copy.tree()).await?;
            put(&mut swap, &changes)?;
            let pulled = change.write(format!("pull {}", upstream.name)).await.map_err(text)?;
            if !untouched(&swap, &before, &changes).await? {
                pulled.leave_unpublished();
                return Err(AGAIN.to_string());
            }
            pulled.publish().await.map_err(text)
        }
        .await;
        if written.is_err() {
            let back = swap.put_back();
            back.map_err(|error| format!("Pull stopped, and some old files are only in {STAGE}/.jj/old: {error}"))?;
        }
        let finished = match written {
            Ok(repo) => locked.finish(repo.op_id().clone()).await.map(|_| repo).map_err(text),
            Err(error) => Err(error),
        };
        let _ = swap.end();
        let repo = finished?;
        worktree.repo = repo;
        worktree.copy = copy;
        worktree.report().await
    }

    fn past(&self) -> impl Stream<Item = Result<Commit, String>> + '_ {
        walk_ancestors(std::slice::from_ref(self.repo.operation())).then(move |operation| async move {
            let view = operation.map_err(text)?.view().await.map_err(text)?;
            copy_of(&self.repo, &view)
        })
    }

    async fn unresolved(&self) -> Result<Vec<String>, String> {
        let head = self.repo.store().get_commit(&self.head).map_err(text)?.tree();
        let mut found = BTreeSet::new();
        let mut read = HashSet::new();
        let mut past = pin!(self.past());
        while let Some(Ok(copy)) = past.next().await {
            let tree = copy.tree();
            if !tree.has_conflict() {
                continue;
            }
            let mut conflicts = tree.conflicts();
            while let Some((path, Ok(value))) = conflicts.next().await {
                if read.insert((path.clone(), value.clone()))
                    && marked(&self.folder, &tree, &path, &value).await.unwrap_or(false)
                    && differs(&self.folder, &head, std::slice::from_ref(&path), true).await?.is_some()
                {
                    found.insert(path.as_internal_file_string().to_string());
                }
            }
        }
        Ok(found.into_iter().collect())
    }

    fn holds(&self, copy: &Commit, theirs: &CommitId) -> Result<bool, String> {
        let mut read = HashSet::new();
        let mut queue = vec![copy.clone()];
        while let Some(commit) = queue.pop() {
            if commit.parent_ids().get(1) == Some(theirs) {
                return Ok(true);
            }
            for id in commit.parent_ids() {
                if !self.git.has_object(object(id)?) && read.insert(id.clone()) {
                    queue.push(self.repo.store().get_commit(id).map_err(text)?);
                }
            }
        }
        Ok(false)
    }

    async fn pull_undone(&self, restored: &[String]) -> Result<bool, String> {
        let Some(theirs) = self.reference(PULLING)? else { return Ok(false) };
        let theirs = CommitId::from_bytes(theirs.as_bytes());
        let restored = restored.iter().filter_map(|path| RepoPathBuf::from_internal_string(path.as_str()).ok());
        let mut restored = Vec::from_iter(restored);
        let mut after = None;
        let (mut left, mut out) = (false, false);
        let mut past = pin!(self.past());
        while let Some(copy) = past.next().await {
            let copy = copy?;
            let tree = copy.tree();
            let open = self.holds(&copy, &theirs)?;
            if !open && !out {
                let Some(after) = after.take() else { return Ok(false) };
                let restored = FilesMatcher::new(&restored);
                if !left || tree.diff(&after, &restored).next().await.is_none() {
                    return Ok(false);
                }
                out = true;
            }
            match differs(&self.folder, &tree, &restored, open).await? {
                None if left => return Ok(!open),
                None => {}
                Some(at) => {
                    restored.swap(0, at);
                    left = true;
                }
            }
            if !out {
                after = Some(tree);
            }
        }
        Ok(false)
    }

    fn git_must_commit(&self) -> bool {
        let settings = self.repo.settings();
        let signed = self.git.config_snapshot().boolean("commit.gpgSign") == Some(true);
        signed || settings.user_name().is_empty() || settings.user_email().is_empty()
    }
}
