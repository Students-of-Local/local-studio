use std::cell::{Cell, RefCell};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use local_studio_core::{DaemonLaunch, ReleaseSource, Studio, StudioConfig, StudioError, Update, Waker};

const FRAME: Duration = Duration::from_millis(16);

struct ChannelWaker(async_channel::Sender<()>);

impl Waker for ChannelWaker {
    fn wake(&self) {
        self.0.try_send(()).ok();
    }
}

#[derive(Default)]
pub struct Core {
    studio: RefCell<Option<Arc<Studio>>>,
    requests: Cell<u64>,
}

impl Core {
    pub fn start(&self, on_wake: impl Fn() + 'static) -> Result<(), StudioError> {
        let (sender, receiver) = async_channel::bounded(1);
        let config = StudioConfig {
            socket_path: None,
            session_dir: None,
            data_dir: None,
            launch: eukhe_program().map(|program| DaemonLaunch { program }),
            controller_main: controller_main(),
            optimizer_skill: optimizer_skill(),
            browser_executable: std::env::var("LOCAL_STUDIO_BROWSER").ok(),
        };
        let studio = Studio::new(config, Arc::new(ChannelWaker(sender)))?;
        if let Some(install) = release_folder() {
            studio.follow_releases(install, ReleaseSource::default());
        }
        self.studio.replace(Some(studio));
        gtk::glib::spawn_future_local(async move {
            while receiver.recv().await.is_ok() {
                on_wake();
                gtk::glib::timeout_future(FRAME).await;
            }
        });
        Ok(())
    }

    pub fn is_live(&self) -> bool {
        self.studio.borrow().is_some()
    }

    pub fn tick(&self) -> Vec<Update> {
        self.studio.borrow().as_ref().map(|studio| studio.tick()).unwrap_or_default()
    }

    pub fn run(&self, action: impl FnOnce(&Studio)) {
        let studio = self.studio.borrow().as_ref().map(Arc::clone);
        if let Some(studio) = studio {
            action(&studio);
        }
    }

    pub fn request(&self) -> String {
        let next = self.requests.get() + 1;
        self.requests.set(next);
        format!("gtk-{next}")
    }

    pub fn stop(&self) {
        if let Some(studio) = self.studio.take() {
            studio.shutdown();
        }
    }
}

fn eukhe_program() -> Option<String> {
    if let Some(program) = std::env::var_os("EUKHE_BIN").filter(|value| !value.is_empty()) {
        return Some(program.to_string_lossy().into_owned());
    }
    let sibling = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("eukhe")));
    let paths = std::env::var_os("PATH");
    let on_path = paths.iter().flat_map(std::env::split_paths).map(|dir| dir.join("eukhe"));
    sibling.into_iter().chain(on_path).find(|path| is_executable(path)).map(|path| path.to_string_lossy().into_owned())
}

fn optimizer_skill() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let skill = exe.parent()?.join("share/local-studio/skills/inference-optimisation");
    skill.join("SKILL.md").is_file().then(|| skill.to_string_lossy().into_owned())
}

fn controller_main() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .skip(1)
        .flat_map(|dir| [dir.join("controller/src/main.ts"), dir.join("share/local-studio/controller/src/main.ts")])
        .find(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.mode() & 0o111 != 0)
}

pub fn release_folder() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let install = exe.parent().filter(|dir| dir.ends_with("bundle"))?.parent()?;
    (install.join("local-studio").is_file() && install.join("nix/store").is_dir()).then(|| install.to_owned())
}
