use std::future::Future;
use std::path::Path;

use jj_lib::config::StackedConfig;
use jj_lib::default_backend_factories::{
    default_backend_factories, default_working_copy_factories, default_workspace_loader_factory,
};
use jj_lib::op_store::OperationId;
use jj_lib::repo::Repo as _;
use jj_lib::settings::UserSettings;
use jj_lib::workspace::Workspace;

fn open(worktree: &Path) -> anyhow::Result<Workspace> {
    let settings = UserSettings::from_config_and_home_dir(StackedConfig::with_defaults(), None)?;
    let loader = default_workspace_loader_factory().create(worktree)?;
    Ok(loader.load(&settings, &default_backend_factories(), &default_working_copy_factories())?)
}

fn wait<T>(work: impl Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    tokio::runtime::Builder::new_current_thread().build()?.block_on(work)
}

pub(crate) fn newest(worktree: &Path) -> anyhow::Result<OperationId> {
    let workspace = open(worktree)?;
    wait(async { Ok(workspace.load_at_head().await?.op_id().clone()) })
}

pub(crate) fn is_first(worktree: &Path, operation: &OperationId) -> anyhow::Result<bool> {
    let workspace = open(worktree)?;
    wait(async {
        let repo = workspace.load_at_head().await?;
        let found = repo.loader().load_operation(operation).await?;
        Ok(found.parent_ids() == [repo.op_store().root_operation_id().clone()])
    })
}

pub(crate) fn restore(worktree: &Path, operation: &OperationId) -> anyhow::Result<()> {
    let mut workspace = open(worktree)?;
    wait(Box::pin(async {
        let repo = workspace.load_at_head().await?;
        let earlier = repo.loader().load_operation(operation).await?.view().await?;
        let mut change = repo.start_transaction();
        change.repo_mut().set_view(earlier.store_view().clone());
        let repo = change.commit("restore an earlier operation").await?;
        let id = repo.view().get_wc_commit_id(workspace.workspace_name());
        let copy = repo.store().get_commit(id.ok_or_else(|| anyhow::anyhow!("no working copy"))?)?;
        workspace.check_out(repo.op_id().clone(), None, &copy).await?;
        Ok(())
    }))
}
