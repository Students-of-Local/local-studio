use std::borrow::Cow;
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::diff;
use super::model::{Branch, FileDiff, GitStatus, MergeMethod, PullRequest, WritingStyle};
use super::process::{self, run, run_ok};
use super::{blocking, jj};

const QUICK: Duration = Duration::from_secs(15);
const SLOW: Duration = Duration::from_secs(60);
const NETWORK: Duration = Duration::from_secs(120);
const LONG: Duration = Duration::from_mins(15);
const MAX_UNTRACKED_DIFFS: usize = 200;
const MAX_UNTRACKED_BYTES: u64 = 2 * 1024 * 1024;
const NAMED_CONFLICTS: usize = 3;

static JJ: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn git_args<'a>(project: &'a Path, args: &[&'a str]) -> Vec<&'a std::ffi::OsStr> {
    let mut all: Vec<&std::ffi::OsStr> = vec![
        "-C".as_ref(),
        project.as_os_str(),
        "-c".as_ref(),
        "core.quotepath=off".as_ref(),
        "-c".as_ref(),
        "color.ui=false".as_ref(),
    ];
    all.extend(args.iter().map(|arg| std::ffi::OsStr::new(*arg)));
    all
}

async fn git(project: &Path, args: &[&str], timeout: Duration) -> Result<String, String> {
    run_ok("git", git_args(project, args), project, timeout).await
}

async fn git_output(project: &Path, args: &[&str], timeout: Duration) -> Result<process::Output, String> {
    run("git", git_args(project, args), project, timeout).await
}

pub(crate) async fn is_repo(project: &Path) -> bool {
    git(project, &["rev-parse", "--is-inside-work-tree"], QUICK).await.is_ok_and(|out| out.trim() == "true")
}

async fn any_remote(project: &Path) -> bool {
    git(project, &["remote"], QUICK).await.is_ok_and(|remotes| !remotes.trim().is_empty())
}

pub(crate) async fn status(project: &Path) -> Result<GitStatus, String> {
    if !project.is_dir() {
        return Err(format!("{} is not a directory.", project.display()));
    }
    if !is_repo(project).await {
        return Ok(GitStatus {
            branch: None,
            upstream: None,
            ahead: 0,
            behind: 0,
            dirty: false,
            default_branch: None,
            pull_request: None,
            is_repo: false,
            changed_files: 0,
            has_remote: false,
        });
    }
    let porcelain = git(project, &["status", "--porcelain=v2", "--branch", "--untracked-files=normal"], QUICK).await?;
    let mut branch = None;
    let mut upstream = None;
    let mut ahead = None;
    let mut behind = 0;
    let mut changed: u32 = 0;
    for line in porcelain.lines() {
        if let Some(value) = line.strip_prefix("# branch.head ") {
            branch = (value != "(detached)").then(|| value.to_string());
        } else if let Some(value) = line.strip_prefix("# branch.upstream ") {
            upstream = Some(value.to_string());
        } else if let Some((plus, minus)) = line.strip_prefix("# branch.ab ").and_then(|value| value.split_once(' ')) {
            ahead = plus.trim_start_matches('+').parse().ok();
            behind = minus.trim_start_matches('-').parse().unwrap_or(0);
        } else if !line.starts_with('#') {
            changed = changed.saturating_add(1);
        }
    }
    if upstream.is_some() && ahead.is_none() {
        ahead = unpushed(project, &[]).await;
    }
    let has_remote = any_remote(project).await;
    Ok(GitStatus {
        branch,
        upstream,
        ahead: ahead.unwrap_or(0),
        behind,
        dirty: changed > 0,
        default_branch: default_branch(project).await,
        pull_request: None,
        is_repo: true,
        changed_files: changed,
        has_remote,
    })
}

async fn unpushed(project: &Path, known: &[&str]) -> Option<u32> {
    let mut args = vec!["rev-list", "--count", "HEAD", "--not", "--remotes"];
    args.extend(known);
    git(project, &args, QUICK).await.ok()?.trim().parse().ok()
}

pub(crate) async fn unpushed_since_merge(project: &Path, merged_head: &str) -> Option<u32> {
    if git(project, &["rev-parse", "--verify", "--quiet", "@{upstream}"], QUICK).await.is_ok() {
        return None;
    }
    unpushed(project, &[merged_head]).await
}

pub(crate) async fn default_branch(project: &Path) -> Option<String> {
    let head = git(project, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"], QUICK).await.ok();
    if let Some(name) = head.as_deref().and_then(|head| head.trim().strip_prefix("origin/")) {
        return Some(name.to_string());
    }
    for candidate in ["main", "master", "trunk", "develop"] {
        for prefix in ["refs/heads", "refs/remotes/origin"] {
            let reference = format!("{prefix}/{candidate}");
            if has_ref(project, &reference).await {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

pub(crate) async fn branches(project: &Path, query: &str, limit: u32) -> Result<(Vec<Branch>, u32), String> {
    let out = git(
        project,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%00%(HEAD)%00%(worktreepath)",
            "refs/heads",
            "refs/remotes",
        ],
        QUICK,
    )
    .await?;
    #[expect(clippy::disallowed_methods, reason = "a case-insensitive search key")]
    let needle = query.trim().to_lowercase();
    let mut found = Vec::new();
    for line in out.lines() {
        let mut fields = line.split('\0');
        let reference = fields.next().unwrap_or_default();
        let current = fields.next() == Some("*");
        let worktree = fields.next().filter(|path| !path.is_empty()).map(str::to_string);
        let (name, is_remote) = match (reference.strip_prefix("refs/heads/"), reference.strip_prefix("refs/remotes/")) {
            (Some(name), _) => (name, false),
            (None, Some(name)) if !name.ends_with("/HEAD") => (name, true),
            _ => continue,
        };
        #[expect(clippy::disallowed_methods, reason = "a case-insensitive search key")]
        let hit = name.to_lowercase().contains(&needle);
        if hit {
            found.push(Branch { name: name.to_string(), remote: is_remote, current, worktree });
        }
    }
    found.sort_by_key(|branch| (branch.remote, !branch.current));
    let total = u32::try_from(found.len()).unwrap_or(u32::MAX);
    found.truncate(limit as usize);
    Ok((found, total))
}

pub(crate) fn slug(branch: &str) -> String {
    let slug: String = branch
        .chars()
        .map(
            |character| {
                if matches!(character, '.' | '_') || character.is_ascii_alphanumeric() {
                    character
                } else {
                    '-'
                }
            },
        )
        .collect();
    let slug = slug.trim_matches(['-', '.']);
    if slug.is_empty() { "worktree" } else { slug }.to_string()
}

async fn worktree_path(project: &Path, root: &Path, stem: &str) -> Result<PathBuf, String> {
    let toplevel = git(project, &["rev-parse", "--show-toplevel"], QUICK).await?;
    let toplevel = PathBuf::from(toplevel.trim());
    let name = toplevel.file_name().map_or_else(|| "project".to_string(), |name| slug(&name.to_string_lossy()));
    let parent = root.join(name);
    std::fs::create_dir_all(&parent).map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    let mut path = parent.join(stem);
    let mut suffix = 2;
    while let Err(error) = std::fs::create_dir(&path) {
        if error.kind() != ErrorKind::AlreadyExists {
            return Err(format!("could not create {}: {error}", path.display()));
        }
        path = parent.join(format!("{stem}-{suffix}"));
        suffix += 1;
    }
    Ok(path)
}

async fn on_jj<T: Send + 'static>(
    folder: &Path,
    work: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let folder = folder.to_path_buf();
    blocking(move || work(&folder)).await
}

pub(crate) type Turn = tokio::sync::MutexGuard<'static, ()>;

pub(crate) async fn turn(folder: &Path) -> Option<Turn> {
    if jj::keeps(folder) {
        Some(JJ.lock().await)
    } else {
        None
    }
}

async fn adopt(worktree: &Path) {
    let _turn = JJ.lock().await;
    if on_jj(worktree, jj::adopt).await.is_ok() {
        let _ = git(worktree, &["update-ref", jj::SEEN, "HEAD"], QUICK).await;
    }
}

pub(crate) async fn settle(folder: &Path) -> Result<bool, String> {
    if !jj::keeps(folder) {
        return Ok(false);
    }
    let _turn = JJ.lock().await;
    let settled = match on_jj(folder, jj::settle).await {
        Ok(settled) => settled,
        Err(error) if holds_pull(folder).await => return Err(error),
        Err(_) => return Ok(false),
    };
    if let Some(moved) = &settled.moved {
        let store = format!("--git-dir={}", folder.join(jj::STORE).display());
        if filtered(folder, &[&store], &[moved]).await? {
            return Ok(false);
        }
    }
    follow_jj(folder, settled).await.map(|_| true)
}

async fn filtered(folder: &Path, store: &[&str], commits: &[&str]) -> Result<bool, String> {
    let find = ["grep", "--quiet", "--extended-regexp", "filter=|working-tree-encoding=|eol=crlf"];
    let found = git_output(folder, &[store, &find, commits, &["--", "*.gitattributes"]].concat(), SLOW).await?;
    Ok(found.success())
}

async fn follow_jj(folder: &Path, settled: jj::Settled) -> Result<Vec<String>, String> {
    if let Some(refused) = settled.refused {
        return Err(refused);
    }
    if let Some(moved) = &settled.moved {
        if git(folder, &["cat-file", "-e", &format!("{moved}^{{commit}}")], QUICK).await.is_err() {
            let store = folder.join(jj::STORE).to_string_lossy().into_owned();
            let kept = format!("refs/jj/keep/{moved}");
            let fetch = ["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--no-auto-maintenance", "--"];
            git(folder, &[&fetch[..], &[&store, &kept]].concat(), SLOW).await?;
        }
        git(folder, &["update-ref", "-m", "follow jj", "HEAD", moved, &settled.head], QUICK).await?;
    }
    if settled.moved.is_some() || settled.index_behind {
        git(folder, &["reset", "--quiet"], SLOW).await?;
    }
    let head = settled.moved.as_deref().unwrap_or(&settled.head);
    git(folder, &["update-ref", jj::SEEN, head], QUICK).await?;
    match &settled.pulled {
        None => leave_pull(folder).await?,
        Some(theirs) if commit_at(folder, jj::PULLING).await.is_none() => {
            open_merge(folder, theirs, &settled.conflicts).await?;
        }
        Some(_) => {}
    }
    Ok(settled.conflicts)
}

async fn leave_pull(folder: &Path) -> Result<(), String> {
    let Some(pulled) = commit_at(folder, jj::PULLING).await else { return Ok(()) };
    if commit_at(folder, "MERGE_HEAD").await == Some(pulled) {
        git(folder, &["merge", "--quit"], QUICK).await?;
        git(folder, &["reset", "--quiet"], SLOW).await?;
    }
    git(folder, &["update-ref", "-d", jj::PULLING], QUICK).await.map(drop)
}

pub(crate) async fn undone(folder: &Path, restored: Vec<String>, turn: Turn) -> Result<(), String> {
    if holds_pull(folder).await && on_jj(folder, move |folder| jj::pull_undone(folder, &restored)).await? {
        git(folder, &["merge", "--quit"], QUICK).await?;
        git(folder, &["reset", "--quiet"], SLOW).await?;
    }
    drop(turn);
    Ok(())
}

async fn holds_pull(folder: &Path) -> bool {
    let pulled = commit_at(folder, jj::PULLING).await;
    pulled.is_some() && commit_at(folder, "MERGE_HEAD").await == pulled
}

async fn commit_at(project: &Path, name: &str) -> Option<String> {
    let found = git(project, &["rev-parse", "--verify", "--quiet", name], QUICK).await.ok()?;
    Some(found.trim().to_string())
}

fn unresolved(conflicts: &[String]) -> String {
    let mut names = String::new();
    for path in conflicts.iter().take(NAMED_CONFLICTS) {
        if !names.is_empty() {
            names.push_str(", ");
        }
        names.push_str(path);
    }
    match conflicts.len().saturating_sub(NAMED_CONFLICTS) {
        0 => names,
        more => format!("{names} and {more} more"),
    }
}

async fn add_worktree(project: &Path, path: &Path, args: &[&str]) -> Result<(), String> {
    let added = git(project, args, LONG).await.map(drop);
    if added.is_err() {
        let _ = tokio::fs::remove_dir_all(path).await;
        let _ = remove_worktree(project, path).await;
    }
    added
}

pub(crate) async fn create_worktree(
    project: &Path,
    root: &Path,
    branch: &str,
    base: Option<&str>,
) -> Result<PathBuf, String> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err("Branch name is empty.".to_string());
    }
    git(project, &["check-ref-format", "--branch", branch], QUICK)
        .await
        .map_err(|_error| format!("`{branch}` is not a valid branch name."))?;
    let path = worktree_path(project, root, &slug(branch)).await?;
    let path_text = path.to_string_lossy().into_owned();
    let reference = format!("refs/heads/{branch}");
    let exists = has_ref(project, &reference).await;
    let mut args = vec!["worktree", "add"];
    if exists {
        args.extend(["--", path_text.as_str(), branch]);
    } else {
        args.extend(["-b", branch, "--", path_text.as_str()]);
        if let Some(base) = base.map(str::trim).filter(|base| !base.is_empty()) {
            args.push(base);
        }
    }
    add_worktree(project, &path, &args).await?;
    adopt(&path).await;
    Ok(path)
}

async fn has_head(project: &Path) -> bool {
    git(project, &["rev-parse", "--verify", "--quiet", "HEAD"], QUICK).await.is_ok()
}

async fn has_ref(project: &Path, reference: &str) -> bool {
    git(project, &["show-ref", "--verify", "--quiet", reference], QUICK).await.is_ok()
}

pub(crate) async fn diff_against(
    project: &Path,
    base: Option<&str>,
    paths: Option<&[String]>,
    ignore_whitespace: bool,
) -> Result<Vec<FileDiff>, String> {
    if !is_repo(project).await {
        return Err("This project is not a git repository.".to_string());
    }
    if paths.is_some_and(<[String]>::is_empty) {
        return Ok(Vec::new());
    }
    let base: Cow<'_, str> = match base {
        Some(base) => base.into(),
        None if has_head(project).await => "HEAD".into(),
        None => git(project, &["hash-object", "-t", "tree", "/dev/null"], QUICK).await?.trim().to_string().into(),
    };
    let mut args =
        vec!["diff", "--no-color", "--no-ext-diff", "--find-renames", "--src-prefix=a/", "--dst-prefix=b/", "-U3"];
    if ignore_whitespace {
        args.push("-w");
    }
    let paths = paths.unwrap_or_default();
    args.push(&base);
    args.push("--");
    args.extend(paths.iter().map(String::as_str));
    let mut files = diff::parse(&git(project, &args, SLOW).await?);
    let mut untracked_args = vec!["ls-files", "--others", "--exclude-standard", "-z", "--"];
    untracked_args.extend(paths.iter().map(String::as_str));
    let untracked = git(project, &untracked_args, QUICK).await?;
    for relative in untracked.split('\0').filter(|path| !path.is_empty()).take(MAX_UNTRACKED_DIFFS) {
        files.push(untracked_diff(project, relative).await);
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

async fn untracked_diff(project: &Path, relative: &str) -> FileDiff {
    let absolute = project.join(relative);
    let size = std::fs::metadata(&absolute).map_or(0, |meta| meta.len());
    let placeholder = FileDiff {
        path: relative.to_string(),
        old_path: None,
        status: "added".to_string(),
        additions: 0,
        deletions: 0,
        binary: true,
        hunks: Vec::new(),
    };
    if size > MAX_UNTRACKED_BYTES {
        return placeholder;
    }
    let args = [
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-index",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--",
        "/dev/null",
        relative,
    ];
    git_output(project, &args, QUICK)
        .await
        .ok()
        .and_then(|output| diff::parse(&output.stdout).into_iter().next())
        .map(|mut file| {
            file.path = relative.to_string();
            file.old_path = None;
            file.status = "added".to_string();
            file
        })
        .unwrap_or(placeholder)
}

async fn origin_ref(project: &Path, name: &str) -> Option<String> {
    let remote = format!("refs/remotes/origin/{name}");
    has_ref(project, &remote).await.then(|| format!("origin/{name}"))
}

pub(crate) async fn merge_base(project: &Path, base: Option<&str>) -> Result<String, String> {
    let requested = base.filter(|base| !base.trim().is_empty());
    let base: Cow<'_, str> = if let Some(base) = requested {
        base.into()
    } else {
        let name = default_branch(project).await.ok_or("No default branch found; choose a base ref.")?;
        let origin = origin_ref(project, &name).await;
        origin.unwrap_or(name).into()
    };
    let out = git(project, &["merge-base", &base, "HEAD"], QUICK).await.map_err(|error| format!("{base}: {error}"))?;
    Ok(out.trim().to_string())
}

pub(crate) async fn generated_message(project: &Path, style: WritingStyle) -> Result<String, String> {
    let names = git(project, &["diff", "--cached", "--name-status", "-z", "--find-renames"], QUICK).await?;
    let mut fields = names.split('\0').filter(|field| !field.is_empty());
    let mut paths = Vec::new();
    let mut statuses = BTreeSet::new();
    while let Some(status) = fields.next() {
        let kind = status.chars().next().unwrap_or('M');
        statuses.insert(kind);
        if matches!(kind, 'R' | 'C') {
            fields.next();
        }
        paths.extend(fields.next());
    }
    let (verb, kind) = match (statuses.len(), statuses.iter().next()) {
        (1, Some('A')) => ("Add", "feat"),
        (1, Some('D')) => ("Remove", "chore"),
        (1, Some('R')) => ("Rename", "chore"),
        _ => ("Update", "chore"),
    };
    let names: Vec<Cow<'_, str>> = paths
        .iter()
        .map(|path| Path::new(path).file_name().map_or(Cow::Borrowed(*path), |name| name.to_string_lossy()))
        .collect();
    let directories: BTreeSet<&str> =
        paths.iter().map(|path| path.rsplit_once('/').map_or("", |(directory, _)| directory)).collect();
    let subject = match names.as_slice() {
        [one] => format!("{verb} {one}"),
        [first, second] => format!("{verb} {first} and {second}"),
        [first, second, third] => format!("{verb} {first}, {second} and {third}"),
        [first, second, ..] => {
            directories.first().filter(|directory| directories.len() == 1 && !directory.is_empty()).map_or_else(
                || format!("{verb} {first}, {second} and {} more files", names.len() - 2),
                |directory| format!("{verb} {directory} ({} files)", names.len()),
            )
        }
        [] => return Err("Nothing to commit.".to_string()),
    };
    let conventional = match style {
        WritingStyle::ConventionalCommits => true,
        WritingStyle::Custom => false,
        WritingStyle::RepoConventions => uses_conventional_commits(project).await,
    };
    if conventional {
        let mut message = String::with_capacity(kind.len() + 2 + subject.len());
        let mut chars = subject.chars();
        message.push_str(kind);
        message.push_str(": ");
        message.extend(chars.next().into_iter().flat_map(char::to_lowercase));
        message.push_str(chars.as_str());
        return Ok(message);
    }
    Ok(subject)
}

async fn uses_conventional_commits(project: &Path) -> bool {
    let subjects = recent_subjects(project, "-20").await;
    let conventional = subjects
        .iter()
        .filter(|subject| {
            subject.split_once(": ").is_some_and(|(kind, _)| {
                let kind = kind.trim_end_matches('!');
                let kind = kind.split_once('(').map_or(kind, |(head, _)| head);
                !kind.is_empty() && kind.chars().all(|character| character.is_ascii_lowercase())
            })
        })
        .count();
    !subjects.is_empty() && conventional * 2 >= subjects.len()
}

pub(crate) async fn resolved(project: &Path) -> Result<(), String> {
    if !settle(project).await? {
        return Ok(());
    }
    let _turn = JJ.lock().await;
    let conflicts = on_jj(project, jj::unresolved).await?;
    if conflicts.is_empty() {
        return Ok(());
    }
    Err(format!("Resolve the conflicts in {} first.", unresolved(&conflicts)))
}

pub(crate) async fn commit(project: &Path, message: Option<&str>, style: WritingStyle) -> Result<String, String> {
    stage_all(project).await?;
    let staged = git_output(project, &["diff", "--cached", "--quiet"], QUICK).await?;
    if staged.success() && commit_at(project, "MERGE_HEAD").await.is_none() {
        return Err("Nothing to commit.".to_string());
    }
    let message: Cow<'_, str> = match message.map(str::trim) {
        Some(message) => message.into(),
        None => generated_message(project, style).await?.into(),
    };
    git(project, &["commit", "--quiet", "-m", &message], LONG).await?;
    let sha = git(project, &["rev-parse", "--short", "HEAD"], QUICK).await?;
    let subject = message.lines().next().unwrap_or_default();
    Ok(format!("Committed {} {subject}", sha.trim()))
}

async fn branch_status(project: &Path, verb: &str) -> Result<(String, Option<String>), String> {
    let status = status(project).await?;
    if !status.is_repo {
        return Err("This project is not a git repository.".to_string());
    }
    let branch = status.branch.ok_or_else(|| format!("HEAD is detached; check out a branch to {verb}."))?;
    Ok((branch, status.upstream))
}

pub(crate) async fn push(project: &Path) -> Result<String, String> {
    settle(project).await?;
    let (branch, upstream) = branch_status(project, "push").await?;
    let merge = git(project, &["config", "--get", &format!("branch.{branch}.merge")], QUICK).await.unwrap_or_default();
    let same_name = merge.trim().strip_prefix("refs/heads/") == Some(branch.as_str());
    if let Some(upstream) = upstream.filter(|_| same_name) {
        git(project, &["push"], LONG).await?;
        return Ok(format!("Pushed {branch} to {upstream}"));
    }
    let remotes = git(project, &["remote"], QUICK).await?;
    let remotes: Vec<&str> = remotes.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let remote = remotes
        .iter()
        .find(|remote| **remote == "origin")
        .or_else(|| remotes.first())
        .copied()
        .ok_or("This repository has no remote to push to.")?;
    let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
    git(project, &["push", "--set-upstream", remote, &refspec], LONG).await?;
    Ok(format!("Pushed {branch} to {remote}/{branch}"))
}

pub(crate) const PR_FIELDS: &str = "number,title,url,state,headRefName,headRefOid,baseRefName,statusCheckRollup";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GhPull {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    head_ref_name: String,
    #[serde(default)]
    head_ref_oid: String,
    #[serde(default)]
    base_ref_name: String,
    #[serde(default)]
    status_check_rollup: Vec<RollupCheck>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum CheckWord {
    Failure,
    Cancelled,
    TimedOut,
    ActionRequired,
    StartupFailure,
    Error,
    Pending,
    Expected,
    Completed,
    #[serde(rename = "")]
    Blank,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct RollupCheck {
    conclusion: Option<CheckWord>,
    state: Option<CheckWord>,
    status: Option<CheckWord>,
}

impl GhPull {
    pub(crate) fn into_pull(self) -> PullRequest {
        PullRequest {
            number: self.number,
            title: self.title,
            url: self.url,
            state: self.state,
            checks: checks(&self.status_check_rollup).to_string(),
            head: self.head_ref_name,
            base: self.base_ref_name,
        }
    }
}

impl RollupCheck {
    fn failed(&self) -> bool {
        matches!(
            self.conclusion,
            Some(
                CheckWord::Failure
                    | CheckWord::Cancelled
                    | CheckWord::TimedOut
                    | CheckWord::ActionRequired
                    | CheckWord::StartupFailure
            )
        ) || matches!(self.state, Some(CheckWord::Failure | CheckWord::Error))
    }

    fn pending(&self) -> bool {
        !matches!(self.status, None | Some(CheckWord::Blank | CheckWord::Completed))
            || matches!(self.state, Some(CheckWord::Pending | CheckWord::Expected))
    }
}

fn checks(rollup: &[RollupCheck]) -> &'static str {
    if rollup.is_empty() {
        "none"
    } else if rollup.iter().any(RollupCheck::failed) {
        "failing"
    } else if rollup.iter().any(RollupCheck::pending) {
        "pending"
    } else {
        "passing"
    }
}

async fn gh<T: serde::de::DeserializeOwned>(project: &Path, args: &[&str], timeout: Duration) -> Result<T, String> {
    let out = run_ok("gh", args, project, timeout).await?;
    serde_json::from_str(&out).map_err(|error| format!("unexpected gh output: {error}"))
}

async fn pull_list(project: &Path, filter: &[&str]) -> Result<Vec<PullRequest>, String> {
    let mut args = vec!["pr", "list"];
    args.extend(filter);
    args.extend(["--json", PR_FIELDS]);
    let pulls: Vec<GhPull> = gh(project, &args, SLOW).await?;
    Ok(pulls.into_iter().map(GhPull::into_pull).collect())
}

pub(crate) async fn list_pull_requests(project: &Path) -> Result<Vec<PullRequest>, String> {
    pull_list(project, &["--state", "all", "--limit", "50"]).await
}

pub(crate) async fn branch_pull_request(project: &Path, branch: &str) -> Option<(PullRequest, String)> {
    let mut found: GhPull = gh(project, &["pr", "view", branch, "--json", PR_FIELDS], QUICK).await.ok()?;
    let head = std::mem::take(&mut found.head_ref_oid);
    Some((found.into_pull(), head))
}

fn last_url(out: &str) -> Option<&str> {
    out.lines().map(str::trim).rfind(|line| line.starts_with("http"))
}

pub(crate) async fn create_pull_request(
    project: &Path,
    title: &str,
    body: &str,
    draft: bool,
) -> Result<PullRequest, String> {
    let status = status(project).await?;
    let branch = status.branch.ok_or("HEAD is detached; check out a branch first.")?;
    if status.upstream.is_none() || status.ahead > 0 {
        push(project).await?;
    }
    let mut args = vec!["pr", "create", "--head", branch.as_str(), "--title", title, "--body", body];
    if draft {
        args.push("--draft");
    }
    let out = run_ok("gh", &args, project, NETWORK).await?;
    let url = last_url(&out).unwrap_or(branch.as_str());
    gh::<GhPull>(project, &["pr", "view", url, "--json", PR_FIELDS], SLOW).await.map(GhPull::into_pull)
}

pub(crate) async fn watch_dirs(project: &Path) -> Option<(PathBuf, PathBuf)> {
    let out = git(project, &["rev-parse", "--absolute-git-dir", "--git-common-dir"], QUICK).await.ok()?;
    let (git_dir, common) = out.trim_end().split_once('\n')?;
    Some((PathBuf::from(git_dir.trim()), project.join(common.trim())))
}

pub(crate) async fn fetch(project: &Path, auto_pull: bool) -> bool {
    if !is_repo(project).await
        || !any_remote(project).await
        || git(project, &["fetch", "--quiet", "--prune"], NETWORK).await.is_err()
    {
        return false;
    }
    if auto_pull && status(project).await.as_ref().is_ok_and(fast_forwardable) {
        let _ = git(project, &["merge", "--ff-only", "--quiet", "@{upstream}"], SLOW).await;
    }
    true
}

fn fast_forwardable(status: &GitStatus) -> bool {
    status.behind > 0 && status.ahead == 0 && !status.dirty
}

pub(crate) async fn pull(project: &Path) -> Result<String, String> {
    let on_jj = settle(project).await?;
    let (branch, upstream) = branch_status(project, "pull").await?;
    let upstream = upstream.ok_or_else(|| format!("{branch} has no upstream branch; push it first."))?;
    git(project, &["fetch", "--quiet"], NETWORK).await?;
    let after = status(project).await?;
    if after.behind == 0 {
        return Ok(format!("{branch} is already up to date with {upstream}."));
    }
    if on_jj && !filtered(project, &[], &["HEAD", "@{upstream}"]).await? {
        return pull_with_jj(project, branch, upstream, &after).await;
    }
    if after.ahead > 0 {
        return Err(format!(
            "{branch} has diverged from {upstream}: {} local and {} remote commits. Rebase or merge it manually.",
            after.ahead, after.behind
        ));
    }
    git(project, &["merge", "--ff-only", "--quiet", "@{upstream}"], SLOW).await?;
    let plural = if after.behind == 1 { "" } else { "s" };
    Ok(format!("Fast-forwarded {branch} by {} commit{plural} from {upstream}.", after.behind))
}

async fn pull_with_jj(project: &Path, branch: String, upstream: String, status: &GitStatus) -> Result<String, String> {
    let commit = git(project, &["rev-parse", "--verify", "@{upstream}^{commit}"], QUICK).await?.trim().to_string();
    let base = merge_base(project, Some(&commit)).await;
    let base = base.map_err(|_error| format!("{branch} and {upstream} have no commit in common to merge from."))?;
    let plural = if status.behind == 1 { "" } else { "s" };
    let pulled = format!("{} commit{plural} from {upstream}", status.behind);
    let done = if status.ahead == 0 {
        format!("Fast-forwarded {branch} by {pulled}.")
    } else {
        format!("Merged {pulled} into {branch}.")
    };
    let unfinished = format!("Pulled {pulled} into {branch}");
    let theirs = jj::Upstream { commit, base, name: upstream, branch };
    let _turn = JJ.lock().await;
    let settled = on_jj(project, move |folder| jj::pull(folder, &theirs)).await?;
    let committed = settled.moved.is_some();
    let conflicts = follow_jj(project, settled).await?;
    if !conflicts.is_empty() {
        let files = unresolved(&conflicts);
        return Err(format!("{unfinished} with conflicts in {files}. Resolve them in the files, then commit."));
    }
    committed.then_some(done).ok_or_else(|| format!("{unfinished}. Commit to finish the merge."))
}

async fn open_merge(project: &Path, theirs: &str, conflicts: &[String]) -> Result<(), String> {
    let base = merge_base(project, Some(theirs)).await?;
    git(project, &["reset", "--quiet"], SLOW).await?;
    git(project, &["read-tree", "-i", "-m", "--aggressive", &base, "HEAD", theirs], SLOW).await?;
    let unmerged = git(project, &["diff", "--name-only", "--diff-filter=U", "-z"], SLOW).await?;
    let mut add = vec!["--literal-pathspecs", "add", "--all", "--"];
    let options = add.len();
    add.extend(unmerged.split('\0').filter(|path| !path.is_empty() && !conflicts.iter().any(|open| open == path)));
    if add.len() > options {
        git(project, &add, SLOW).await?;
    }
    let folder = git(project, &["rev-parse", "--absolute-git-dir"], QUICK).await?;
    let folder = Path::new(folder.trim());
    let upstream = git(project, &["rev-parse", "--abbrev-ref", "@{upstream}"], QUICK).await?;
    std::fs::write(folder.join("MERGE_MSG"), format!("Merge {upstream}")).map_err(|error| error.to_string())?;
    std::fs::write(folder.join("MERGE_HEAD"), format!("{theirs}\n")).map_err(|error| error.to_string())?;
    git(project, &["update-ref", jj::PULLING, theirs], QUICK).await.map(drop)
}

pub(crate) async fn publish_repository(project: &Path, name: &str, private: bool) -> Result<String, String> {
    let name = name.trim();
    let valid = !name.is_empty()
        && !name.starts_with(['-', '.', '/'])
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '/'));
    if !valid {
        return Err(format!("`{name}` is not a valid repository name."));
    }
    if !is_repo(project).await {
        return Err("This project is not a git repository.".to_string());
    }
    if !has_head(project).await {
        return Err("Commit something before publishing the repository.".to_string());
    }
    let remotes = git(project, &["remote"], QUICK).await?;
    if remotes.lines().any(|remote| remote.trim() == "origin") {
        return Err("This repository already has an `origin` remote.".to_string());
    }
    let visibility = if private { "--private" } else { "--public" };
    let out = run_ok(
        "gh",
        ["repo", "create", name, visibility, "--source", ".", "--remote", "origin", "--push"],
        project,
        LONG,
    )
    .await?;
    let url = last_url(&out).unwrap_or(name);
    Ok(format!("Published {url}"))
}

pub(crate) async fn origin_base(project: &Path) -> Option<String> {
    let _ = git(project, &["fetch", "--quiet", "origin"], NETWORK).await;
    let name = default_branch(project).await?;
    origin_ref(project, &name).await
}

pub(crate) async fn remove_worktree(project: &Path, worktree: &Path) -> Result<(), String> {
    worktree_remove(project, worktree, &["--force", "--force"]).await
}

async fn worktree_remove(project: &Path, worktree: &Path, flags: &[&str]) -> Result<(), String> {
    let path = worktree.to_string_lossy().into_owned();
    let mut args = vec!["worktree", "remove"];
    args.extend(flags);
    args.extend(["--", path.as_str()]);
    let _turn = JJ.lock().await;
    git(project, &args, SLOW).await?;
    let _ = git(project, &["worktree", "prune"], QUICK).await;
    Ok(())
}

pub(crate) async fn branch_pull_request_list(dir: &Path, branch: &str) -> Result<Option<PullRequest>, String> {
    pull_list(dir, &["--head", branch, "--state", "all", "--limit", "1"]).await.map(|pulls| pulls.into_iter().next())
}

pub(crate) async fn merge_pull_request(project: &Path, number: u64, method: MergeMethod) -> Result<String, String> {
    let flag = match method {
        MergeMethod::Merge => "--merge",
        MergeMethod::Squash => "--squash",
        MergeMethod::Rebase => "--rebase",
        MergeMethod::RepositoryDefault => {
            let fields = "mergeCommitAllowed,squashMergeAllowed,rebaseMergeAllowed";
            let allowed: MergeMethods = gh(project, &["repo", "view", "--json", fields], SLOW).await?;
            [(allowed.merge_commit, "--merge"), (allowed.squash, "--squash"), (allowed.rebase, "--rebase")]
                .into_iter()
                .find_map(|(on, flag)| (on == Some(true)).then_some(flag))
                .ok_or("The repository allows no merge method.")?
        }
    };
    let number = number.to_string();
    run_ok("gh", ["pr", "merge", number.as_str(), flag], project, NETWORK).await?;
    Ok(format!("Merged #{number} ({})", flag.trim_start_matches('-')))
}

#[derive(Deserialize)]
struct MergeMethods {
    #[serde(rename = "mergeCommitAllowed")]
    merge_commit: Option<bool>,
    #[serde(rename = "squashMergeAllowed")]
    squash: Option<bool>,
    #[serde(rename = "rebaseMergeAllowed")]
    rebase: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeadRef {
    head_ref_name: Option<String>,
}

pub(crate) async fn checkout_pull_request(project: &Path, root: &Path, number: u64) -> Result<PathBuf, String> {
    let number_text = number.to_string();
    let head: HeadRef = gh(project, &["pr", "view", number_text.as_str(), "--json", "headRefName"], SLOW).await?;
    let branch = head.head_ref_name.as_deref().unwrap_or_default();
    let path = worktree_path(project, root, &format!("pr-{number}-{}", slug(branch))).await?;
    let path_text = path.to_string_lossy().into_owned();
    add_worktree(project, &path, &["worktree", "add", "--detach", "--", &path_text]).await?;
    if let Err(error) = run_ok("gh", ["pr", "checkout", number_text.as_str()], &path, NETWORK).await {
        let _ = remove_worktree(project, &path).await;
        return Err(error);
    }
    adopt(&path).await;
    Ok(path)
}

pub(crate) fn clone_name(url: &str) -> Option<&str> {
    let trimmed = url.trim().trim_end_matches('/');
    let last = trimmed.rsplit(['/', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    let valid = !name.is_empty()
        && name != "."
        && name != ".."
        && name.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'));
    valid.then_some(name)
}

pub(crate) async fn clone_project(url: &str, parent: &Path) -> Result<PathBuf, String> {
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') {
        return Err("Enter a repository URL or owner/name.".to_string());
    }
    let name = clone_name(url).ok_or_else(|| format!("Cannot derive a folder name from `{url}`."))?;
    std::fs::create_dir_all(parent).map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    let destination = parent.join(name);
    if destination.exists() {
        return Err(format!("{} already exists.", destination.display()));
    }
    let destination_text = destination.to_string_lossy().into_owned();
    let shorthand = url.matches('/').count() == 1 && !url.contains('@') && !Path::new(url).exists();
    let github = shorthand || url.contains("github.com");
    let (program, args): (&str, &[&str]) = if github && process::which("gh").is_some() {
        ("gh", &["repo", "clone", url, destination_text.as_str()])
    } else {
        ("git", &["clone", "--quiet", "--", url, destination_text.as_str()])
    };
    run_ok(program, args, parent, LONG).await?;
    destination.canonicalize().map_err(|error| error.to_string())
}

pub(crate) async fn worktree_main(worktree: &Path) -> Option<PathBuf> {
    let common = git(worktree, &["rev-parse", "--path-format=absolute", "--git-common-dir"], QUICK).await.ok()?;
    let common = PathBuf::from(common.trim());
    common.parent().filter(|_| common.ends_with(".git")).map(Path::to_path_buf)
}

pub(crate) async fn is_clean(worktree: &Path) -> bool {
    git(worktree, &["status", "--porcelain", "--untracked-files=normal"], QUICK)
        .await
        .is_ok_and(|out| out.trim().is_empty())
}

pub(crate) async fn head_is_merged_into_default(worktree: &Path) -> bool {
    let Some(name) = default_branch(worktree).await else { return false };
    let remote = format!("origin/{name}");
    let target =
        if git(worktree, &["rev-parse", "--verify", "--quiet", &remote], QUICK).await.is_ok() { remote } else { name };
    git(worktree, &["merge-base", "--is-ancestor", "HEAD", &target], QUICK).await.is_ok()
}

pub(crate) async fn last_activity_ms(worktree: &Path) -> Option<i64> {
    let commit = git(worktree, &["log", "-1", "--format=%ct"], QUICK).await.ok()?.trim().parse::<i64>().ok()? * 1000;
    let touched = std::fs::metadata(worktree)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0);
    Some(commit.max(touched))
}

pub(crate) async fn current_branch(worktree: &Path) -> Option<String> {
    git(worktree, &["symbolic-ref", "--quiet", "--short", "HEAD"], QUICK).await.ok().map(|out| out.trim().to_string())
}

pub(crate) async fn remove_clean_worktree(main: &Path, worktree: &Path) -> Result<(), String> {
    worktree_remove(main, worktree, &[]).await
}

const CONTEXT_CHARS: usize = 12_000;

fn clip(text: &mut String, limit: usize) {
    if text.len() > limit {
        text.truncate(text.floor_char_boundary(limit));
        text.push_str("\n… (truncated)");
    }
}

pub(crate) async fn stage_all(project: &Path) -> Result<(), String> {
    git(project, &["add", "-A"], LONG).await.map(drop)
}

pub(crate) async fn staged_summary(project: &Path) -> Result<String, String> {
    let stat = git(project, &["diff", "--cached", "--stat"], QUICK).await?;
    let mut patch = git(project, &["diff", "--cached", "--no-color", "--no-ext-diff"], SLOW).await?;
    clip(&mut patch, CONTEXT_CHARS);
    Ok(format!("{}\n{patch}", stat.trim()))
}

pub(crate) async fn recent_subjects(project: &Path, count: &str) -> Vec<String> {
    git(project, &["log", count, "--format=%s"], QUICK)
        .await
        .map(|log| log.lines().filter(|line| !line.trim().is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

pub(crate) async fn branch_summary(project: &Path) -> (String, String) {
    let (log, stat) = match merge_base(project, None).await {
        Ok(base) => {
            let range = format!("{base}..HEAD");
            (
                git(project, &["log", "--format=- %s%n%b", &range], QUICK).await.unwrap_or_default(),
                git(project, &["diff", "--stat", &range], QUICK).await.unwrap_or_default(),
            )
        }
        Err(_) => (git(project, &["log", "-20", "--format=- %s%n%b"], QUICK).await.unwrap_or_default(), String::new()),
    };
    let last = git(project, &["log", "-1", "--format=%s"], QUICK).await.unwrap_or_default();
    let mut summary = format!("{}\n\n{}", log.trim(), stat.trim());
    clip(&mut summary, CONTEXT_CHARS);
    (summary, last.trim().to_string())
}

pub(crate) fn pull_request_template(project: &Path) -> Option<String> {
    let root = project.canonicalize().ok()?;
    [
        ".github/pull_request_template.md",
        ".github/PULL_REQUEST_TEMPLATE.md",
        "docs/pull_request_template.md",
        "pull_request_template.md",
        "PULL_REQUEST_TEMPLATE.md",
    ]
    .iter()
    .map(|relative| root.join(relative))
    .filter(|path| path.canonicalize().is_ok_and(|real| real.as_os_str().eq_ignore_ascii_case(path)))
    .find_map(|path| std::fs::read_to_string(path).ok())
    .map(|template| template.trim().to_string())
    .filter(|template| !template.is_empty())
}
