mod actions;
mod app;
mod banners;
mod bindings;
mod branches;
mod colors;
mod commands;
mod commit;
mod composer;
mod core;
mod dashboard;
mod dashboard_charts;
mod dashboard_engines;
mod dashboard_parts;
mod dashboard_scenes;
mod desktop;
mod diffview;
mod drawer;
mod editor;
mod extras;
mod fixtures;
mod fleet;
mod flows;
mod format;
mod goto;
mod header;
mod highlight;
mod icons;
mod images;
mod keyboard;
mod markdown;
mod numbers;
mod options;
mod pages;
mod palette;
mod panels;
mod picker;
mod prefs;
mod project;
mod providers;
mod pulls;
mod remote;
mod scenes;
mod scenes_pickers;
mod scenes_providers;
mod scenes_workflow;
mod search;
mod settings;
mod setup;
mod sidebar;
mod skills;
mod smoke;
mod snapshot;
mod sound;
mod state;
mod surfaces;
mod swarm;
mod terminal;
mod theme;
mod themes;
mod timeline;
mod tools;
mod updates;
mod usage_dashboard;
mod usage_scenes;
mod vim;
mod wizard;
mod workbench;

use std::cell::{Cell, RefCell};
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::app::App;

const USAGE: &str =
    "usage: local-studio [--version | guide | --smoke | --smoke-kernel [install|installed] | --smoke-providers | --snapshot <dir> [name-filter]]";

enum Mode {
    App,
    Smoke,
    SmokeKernel(bool),
    SmokeProviders,
    Snapshot(PathBuf, Option<String>),
}

enum ArgError {
    Kernel(String),
    Unknown(String),
    MissingDir,
}

impl fmt::Display for ArgError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Kernel(other) => write!(formatter, "unknown kernel expectation {other}\n{USAGE}"),
            Self::Unknown(other) => write!(formatter, "unknown argument {other}\n{USAGE}"),
            Self::MissingDir => formatter.write_str(USAGE),
        }
    }
}

enum Command {
    Print(std::borrow::Cow<'static, str>),
    Run(Mode),
}

fn parse() -> Result<Command, ArgError> {
    let mut args = std::env::args().skip(1);
    let mode = match args.next().as_deref() {
        Some("--version") => {
            return Ok(Command::Print(format!("local-studio {}\n", local_studio_core::VERSION).into()));
        }
        Some("guide") => return Ok(Command::Print(local_studio_core::GUIDE.into())),
        None => Mode::App,
        Some("--smoke") => Mode::Smoke,
        Some("--smoke-kernel") => match args.next().as_deref() {
            None | Some("install") => Mode::SmokeKernel(true),
            Some("installed") => Mode::SmokeKernel(false),
            Some(other) => return Err(ArgError::Kernel(other.to_owned())),
        },
        Some("--smoke-providers") => Mode::SmokeProviders,
        Some("--snapshot") => {
            let dir = args.next().ok_or(ArgError::MissingDir)?;
            Mode::Snapshot(PathBuf::from(dir), args.next())
        }
        Some(other) => return Err(ArgError::Unknown(other.to_owned())),
    };
    Ok(Command::Run(mode))
}

fn main() -> glib::ExitCode {
    let mode = match parse() {
        Ok(Command::Print(text)) => {
            print!("{text}");
            return glib::ExitCode::SUCCESS;
        }
        Ok(Command::Run(mode)) => mode,
        Err(message) => {
            eprintln!("{message}");
            return glib::ExitCode::FAILURE;
        }
    };
    if matches!(mode, Mode::SmokeProviders) {
        let checked = std::env::var_os("EUKHE_CODING_AGENT_DIR")
            .filter(|dir| !dir.is_empty())
            .ok_or_else(|| {
                "EUKHE_CODING_AGENT_DIR must name a scratch agent dir holding its own auth.json ({})".to_owned()
            })
            .and_then(|agent| local_studio_core::check_scratch_agent(Path::new(&agent)));
        if let Err(refusal) = checked {
            println!("FAIL linux providers smoke: {refusal}");
            return glib::ExitCode::FAILURE;
        }
    }
    let flags = match mode {
        Mode::App => gio::ApplicationFlags::default(),
        Mode::Smoke | Mode::SmokeKernel(_) | Mode::SmokeProviders | Mode::Snapshot(..) => {
            gio::ApplicationFlags::NON_UNIQUE
        }
    };
    icons::register();
    let application = adw::Application::builder().application_id(desktop::APP_ID).flags(flags).build();
    let failed = Rc::new(Cell::new(false));
    let holder: Rc<RefCell<Option<Rc<App>>>> = Rc::default();
    let activation = Rc::clone(&holder);
    let status = Rc::clone(&failed);
    let restarting = Rc::new(Cell::new(false));
    let again = Rc::clone(&restarting);
    let mode = Cell::new(Some(mode));
    application.connect_activate(move |application| {
        if let Some(app) = activation.borrow().as_ref() {
            app.window.present();
            return;
        }
        let Some(mode) = mode.take() else { return };
        let app = App::build(application);
        activation.replace(Some(Rc::clone(&app)));
        match mode {
            Mode::Snapshot(dir, filter) => return snapshot::start(&app, dir, filter, Rc::clone(&status)),
            Mode::App => {
                app.wizard_due.set(true);
                gtk::Window::set_default_icon_name(desktop::APP_ID);
                if let Some(install) = core::release_folder() {
                    desktop::register(&install);
                }
            }
            Mode::Smoke => smoke::start(&app, Rc::clone(&status)),
            Mode::SmokeKernel(expect_install) => smoke::start_kernel(&app, Rc::clone(&status), expect_install),
            Mode::SmokeProviders => smoke::start_providers(&app, Rc::clone(&status)),
        }
        app.start_core();
        app.window.present();
    });
    let shutdown = Rc::clone(&holder);
    application.connect_shutdown(move |_| {
        if let Some(app) = shutdown.take() {
            again.set(app.restarting.get());
            app.core.stop();
        }
    });
    let code = application.run_with_args::<&str>(&[]);
    if failed.get() {
        glib::ExitCode::FAILURE
    } else if restarting.get() {
        glib::ExitCode::new(updates::RESTART)
    } else {
        code
    }
}
