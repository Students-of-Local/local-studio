use std::path::Path;

use anyhow::Context;
use eukhe_types::daemon::DaemonCommand;
use serde::Deserialize;

use super::daemon::no_rest;
use super::live;

#[expect(clippy::disallowed_types, reason = "a server's entry passes through as written")]
pub(crate) type Json = serde_json::Value;

#[expect(
    clippy::disallowed_types,
    reason = "the scratch settings.json is compared whole, whatever keys the copied login holds"
)]
type Entries = serde_json::Map<String, Json>;

#[derive(Deserialize, PartialEq)]
pub(crate) struct AgentSettings {
    #[serde(flatten)]
    rest: Entries,
    #[serde(default, rename = "mcpServers")]
    servers: Entries,
}

#[derive(Deserialize)]
pub(crate) struct StdioEntry {
    pub(crate) args: Vec<String>,
}

#[derive(Deserialize)]
struct Connections {
    #[serde(default)]
    connections: Vec<McpConnection>,
}

#[derive(Deserialize)]
struct McpConnection {
    server: String,
}

pub(crate) fn settings(agent_dir: &Path, server: &str) -> anyhow::Result<(AgentSettings, Option<Json>)> {
    let path = agent_dir.join("settings.json");
    let text = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    let mut settings: AgentSettings = serde_json::from_slice(&text)?;
    let entry = settings.servers.remove(server);
    Ok((settings, entry))
}

pub(crate) fn session_lists(socket: &Path, thread: &str, server: &str) -> anyhow::Result<bool> {
    let listed: Connections = live::ask(socket, thread, |active| DaemonCommand::GetMcpConnections {
        id: None,
        active_session_id: active,
        rest: no_rest(),
    })?;
    Ok(listed.connections.iter().any(|connection| connection.server == server))
}
