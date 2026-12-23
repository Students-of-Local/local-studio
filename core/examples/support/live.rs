use std::path::Path;

use anyhow::Context;
use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::daemon::DaemonCommand;
use serde::de::DeserializeOwned;
use serde::Deserialize;

use super::daemon::{no_rest, on_daemon};

#[derive(Deserialize)]
struct Roster {
    #[serde(default)]
    roster: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    summary: Option<Summary>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Summary {
    session_id: Option<String>,
    active_session_id: Option<String>,
    pub(crate) worker_pid: Option<u32>,
}

pub(crate) async fn summary(client: &DaemonClient, thread: &str) -> anyhow::Result<Option<Summary>> {
    let data = client.request_ok(DaemonCommand::RosterSubscribe { id: None, rest: no_rest() }).await?;
    let roster: Roster = serde_json::from_value(data)?;
    let mut summaries = roster.roster.into_iter().filter_map(|entry| entry.summary);
    Ok(summaries.find(|summary| summary.session_id.as_deref() == Some(thread)))
}

pub(crate) async fn active(client: &DaemonClient, thread: &str) -> anyhow::Result<String> {
    summary(client, thread)
        .await?
        .and_then(|summary| summary.active_session_id)
        .context("the daemon lists no live session for the thread")
}

pub(crate) fn ask<T: DeserializeOwned>(
    socket: &Path,
    thread: &str,
    command: impl FnOnce(String) -> DaemonCommand,
) -> anyhow::Result<T> {
    on_daemon(socket, async |client| {
        let data = client.request_ok(command(active(client, thread).await?)).await?;
        Ok(serde_json::from_value(data)?)
    })
}
