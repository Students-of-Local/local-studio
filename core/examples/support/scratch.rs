use std::path::{Path, PathBuf};

use anyhow::Context;
use local_studio_core::{DaemonLaunch, StudioConfig};

use super::daemon::stop_daemon;

pub(crate) fn arguments<const COUNT: usize>(usage: &'static str) -> anyhow::Result<[PathBuf; COUNT]> {
    let given: Vec<PathBuf> = std::env::args_os().skip(1).take(COUNT).map(PathBuf::from).collect();
    given.try_into().ok().context(usage)
}

pub(crate) struct Scratch {
    pub(crate) agent: PathBuf,
    pub(crate) work: PathBuf,
    pub(crate) socket: PathBuf,
    daemon: PathBuf,
}

impl Scratch {
    pub(crate) fn open(daemon: &Path, root: &Path) -> anyhow::Result<Self> {
        let (agent, work, data) = (root.join("agent"), root.join("work"), root.join("data"));
        for dir in [&agent, &work, &data] {
            std::fs::create_dir_all(dir)?;
        }
        std::env::set_var("LOCAL_STUDIO_DATA_DIR", data);
        std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent);
        Ok(Self { agent, work, socket: root.join("d.sock"), daemon: daemon.to_owned() })
    }

    pub(crate) fn config(&self) -> StudioConfig {
        StudioConfig {
            socket_path: Some(self.socket.to_string_lossy().into_owned()),
            session_dir: Some(self.agent.join("sessions").to_string_lossy().into_owned()),
            data_dir: None,
            controller_main: None,
            optimizer_skill: None,
            browser_executable: None,
            launch: Some(DaemonLaunch { program: self.daemon.to_string_lossy().into_owned() }),
        }
    }

    pub(crate) fn finish(&self, outcome: anyhow::Result<()>) -> anyhow::Result<()> {
        let stopped = stop_daemon(&self.socket);
        outcome.and(stopped)
    }
}
