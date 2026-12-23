use std::path::Path;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::daemon::DaemonCommand;
use local_studio_core::Waker;

#[derive(Default)]
pub(crate) struct Signal {
    pending: Mutex<bool>,
    ready: Condvar,
}

impl Waker for Signal {
    fn wake(&self) {
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.ready.notify_one();
    }
}

impl Signal {
    pub(crate) fn wait(&self, timeout: Duration) {
        let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut pending, _) = self
            .ready
            .wait_timeout_while(pending, timeout, |pending| !*pending)
            .unwrap_or_else(PoisonError::into_inner);
        *pending = false;
    }
}

#[expect(clippy::disallowed_types, reason = "eukhe-types commands carry a schema-free `rest` map, always empty here")]
pub(crate) fn no_rest() -> serde_json::Map<String, serde_json::Value> {
    serde_json::Map::new()
}

pub(crate) fn on_daemon<T>(
    socket: &Path,
    body: impl AsyncFnOnce(&DaemonClient) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let (client, _events) = DaemonClient::connect(socket).await?;
        let outcome = body(&client).await;
        client.close();
        outcome
    })
}

pub(crate) fn stop_daemon(socket: &Path) -> anyhow::Result<()> {
    on_daemon(socket, async |client| {
        client
            .request_ok(DaemonCommand::Shutdown { id: None, force: Some(true), if_idle: None, rest: no_rest() })
            .await?;
        println!("ok   daemon stopped");
        Ok(())
    })
}
