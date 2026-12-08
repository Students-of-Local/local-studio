use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};
use local_studio_core::{ComputerUse, DaemonMismatch, KernelState};

use crate::format;
use crate::icons;
use crate::state::State;

const SCREEN_HEIGHT: i32 = 56;

pub struct ComputerBar {
    pub root: gtk::Revealer,
    screen: gtk::Picture,
    target: gtk::Label,
    detail: gtk::Label,
    open: gtk::Button,
    stop: gtk::Button,
    since: Rc<Cell<Option<(i64, bool)>>>,
}

impl ComputerBar {
    fn new() -> Self {
        let screen = gtk::Picture::new();
        screen.set_content_fit(gtk::ContentFit::Contain);
        screen.set_can_shrink(true);
        screen.set_size_request(SCREEN_HEIGHT * 16 / 10, SCREEN_HEIGHT);
        screen.add_css_class("ls-computer-screen");
        icons::describe(&screen, "Latest screenshot");
        let target = gtk::Label::new(None);
        target.add_css_class("heading");
        target.set_xalign(0.0);
        target.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let detail = gtk::Label::new(None);
        detail.add_css_class("ls-meta");
        detail.set_xalign(0.0);
        detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_valign(gtk::Align::Center);
        text.set_hexpand(true);
        text.append(&target);
        text.append(&detail);
        let open = gtk::Button::with_label("Open Thread");
        open.set_action_name(Some("app.open-thread"));
        open.set_valign(gtk::Align::Center);
        let stop = gtk::Button::with_label("Stop");
        stop.add_css_class("destructive-action");
        stop.set_action_name(Some("app.thread-stop"));
        stop.set_valign(gtk::Align::Center);
        icons::describe(&stop, "Stop using the computer");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.add_css_class("ls-computer-bar");
        row.append(&icons::styled(icons::COMPUTER, "status-working"));
        row.append(&screen);
        row.append(&text);
        row.append(&open);
        row.append(&stop);
        let root = gtk::Revealer::new();
        root.set_child(Some(&row));
        let since: Rc<Cell<Option<(i64, bool)>>> = Rc::new(Cell::new(None));
        let ticking = Rc::clone(&since);
        let label = detail.downgrade();
        glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
            let Some(label) = label.upgrade() else { return glib::ControlFlow::Break };
            if let Some((since, here)) = ticking.get() {
                label.set_label(&elapsed(since, here));
            }
            glib::ControlFlow::Continue
        });
        Self { root, screen, target, detail, open, stop, since }
    }

    pub fn render(&self, state: &State) {
        let Some((thread, ComputerUse::Driving { target, since, screen, .. })) = state.driving() else {
            self.since.set(None);
            self.root.set_reveal_child(false);
            return;
        };
        let here = state.selected.as_deref() == Some(thread);
        let title = state.row(thread).map(|row| row.title.clone()).filter(|title| !title.is_empty());
        self.target.set_label(&format!("Using {}", target.as_deref().unwrap_or("your computer")));
        self.since.set(Some((*since, here)));
        self.detail.set_label(&elapsed(*since, here));
        self.detail.set_tooltip_text(title.as_deref());
        let texture =
            screen.as_ref().and_then(|screen| gdk::Texture::from_bytes(&glib::Bytes::from(&screen.data)).ok());
        self.screen.set_visible(texture.is_some());
        self.screen.set_paintable(texture.as_ref());
        let target = Some(thread.to_variant());
        self.open.set_action_target_value(target.as_ref());
        self.open.set_visible(!here);
        self.stop.set_action_target_value(target.as_ref());
        self.root.set_reveal_child(true);
    }
}

fn elapsed(since: i64, here: bool) -> String {
    let running = format::duration(u64::try_from(format::now_ms() - since).unwrap_or(0));
    if here {
        format!("This thread · {running}")
    } else {
        format!("Another thread · {running}")
    }
}

pub struct Banners {
    pub notice: adw::Banner,
    pub provider: adw::Banner,
    pub kernel: adw::Banner,
    pub daemon: adw::Banner,
    pub computer: ComputerBar,
}

impl Banners {
    pub fn new() -> Self {
        let notice = adw::Banner::builder().button_label("Dismiss").build();
        notice.add_css_class("ls-banner-error");
        notice.connect_button_clicked(|banner| banner.set_revealed(false));
        let provider =
            adw::Banner::builder().button_label("Open Settings").action_name("win.provider-settings").build();
        let kernel = adw::Banner::new("");
        kernel.connect_button_clicked(|banner| {
            if banner.action_name().is_none() {
                banner.set_revealed(false);
            }
        });
        let daemon = adw::Banner::builder().button_label("Restart Daemon").action_name("win.restart-daemon").build();
        daemon.add_css_class("ls-banner-error");
        Self { notice, provider, kernel, daemon, computer: ComputerBar::new() }
    }

    pub fn render_daemon(&self, mismatch: Option<&DaemonMismatch>) {
        match mismatch {
            Some(mismatch) => {
                self.daemon.set_title(&format::escape(&mismatch.message));
                self.daemon.set_revealed(true);
            }
            None => self.daemon.set_revealed(false),
        }
    }

    pub fn render_kernel(&self, state: Option<&KernelState>, fresh: bool) {
        match state {
            Some(KernelState::Installing { detail }) => {
                let detail = detail.as_deref().unwrap_or("Downloading Python and the kernel packages.");
                self.kernel.set_title(&format::escape(&format!("Installing the Python kernel… {detail}")));
                self.kernel.set_button_label(Some("Hide"));
                self.kernel.set_action_name(None);
                self.kernel.remove_css_class("ls-banner-error");
                if fresh {
                    self.kernel.set_revealed(true);
                }
            }
            Some(KernelState::Failed { message }) => {
                self.kernel.set_title(&format::escape(&format!("The Python kernel could not be installed: {message}")));
                self.kernel.set_button_label(Some("Retry"));
                self.kernel.set_action_name(Some("win.install-kernel"));
                self.kernel.add_css_class("ls-banner-error");
                self.kernel.set_revealed(true);
            }
            _ => self.kernel.set_revealed(false),
        }
    }

    pub fn show_notice(&self, text: &str) {
        self.notice.set_title(&format::escape(text));
        self.notice.set_revealed(true);
    }

    pub fn render(&self, state: &State) {
        let missing = state.active_model().and_then(|key| {
            let known = state.providers.iter().find(|provider| provider.id == key.provider)?;
            (!known.configured).then(|| known.name.clone())
        });
        match missing {
            Some(name) => {
                self.provider.set_title(&format::escape(&format!(
                    "{name} is not signed in. Sign in with the eukhe CLI or pick another model."
                )));
                self.provider.set_revealed(true);
            }
            None => self.provider.set_revealed(false),
        }
    }
}
