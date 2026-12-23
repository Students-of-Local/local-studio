use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, gio};

use crate::app::App;
use crate::diffview::DiffView;
use crate::icons;
use crate::surfaces::{AgentsSurface, BrowserSurface, DevicesSurface, FilesSurface, PullsSurface};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Browser,
    Terminal,
    Files,
    Diff,
    Pulls,
    Agents,
    Devices,
}

const SURFACES: [Surface; 7] = [
    Surface::Browser,
    Surface::Terminal,
    Surface::Files,
    Surface::Diff,
    Surface::Pulls,
    Surface::Agents,
    Surface::Devices,
];

impl Surface {
    fn facts(self) -> (&'static str, &'static str, &'static str, char) {
        match self {
            Self::Browser => ("browser", "Browser", icons::WEB, 'b'),
            Self::Terminal => ("terminal", "Terminal", icons::TERMINAL, 't'),
            Self::Files => ("files", "Files", icons::FOLDER, 'f'),
            Self::Diff => ("diff", "Diff", icons::SPLIT, 'd'),
            Self::Pulls => ("pulls", "Pull requests", icons::PULL_REQUESTS, 'p'),
            Self::Agents => ("agents", "Agents", icons::AGENT, 'a'),
            Self::Devices => ("devices", "Device", icons::DEVICE, 'm'),
        }
    }

    pub fn name(self) -> &'static str {
        self.facts().0
    }

    pub fn parse(name: &str) -> Option<Self> {
        SURFACES.into_iter().find(|surface| surface.name() == name)
    }

    pub fn from_letter(letter: char) -> Option<Self> {
        SURFACES.into_iter().find(|surface| surface.facts().3 == letter)
    }
}

#[derive(Default, PartialEq, Eq)]
struct Place {
    thread: Option<String>,
    dir: Option<String>,
}

pub struct Panel {
    pub root: gtk::Box,
    strip: gtk::Box,
    stack: gtk::Stack,
    launcher: gtk::Box,
    maximize: gtk::ToggleButton,
    open: RefCell<Vec<Surface>>,
    active: Cell<Option<Surface>>,
    place: RefCell<Place>,
    pub diff: DiffView,
    pub files: FilesSurface,
    pub pulls: PullsSurface,
    pub agents: AgentsSurface,
    pub devices: DevicesSurface,
    pub browser: BrowserSurface,
    app: Weak<App>,
}

impl Panel {
    #[expect(clippy::too_many_lines, reason = "one panels layout built in place")]
    pub fn new(app: Weak<App>) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("ls-panel");
        root.set_size_request(360, -1);
        root.set_visible(false);
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let strip_scroller = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .child(&strip)
            .build();
        let add = gtk::MenuButton::builder().icon_name(icons::ADD).build();
        icons::describe(&add, "Open a Surface");
        add.add_css_class("flat");
        let menu = gio::Menu::new();
        for kind in SURFACES {
            let (_, title, _, letter) = kind.facts();
            let item = gio::MenuItem::new(Some(&format!("{title}  ({})", letter.to_ascii_uppercase())), None);
            item.set_action_and_target_value(Some("win.panel-open"), Some(&kind.name().to_variant()));
            menu.append_item(&item);
        }
        add.set_menu_model(Some(&menu));
        let refresh = icons::flat(icons::REFRESH, "Refresh");
        let maximize = gtk::ToggleButton::builder().icon_name(icons::MAXIMIZE).build();
        icons::describe(&maximize, "Maximize Panel");
        maximize.add_css_class("flat");
        let close = icons::flat(icons::CLOSE, "Hide Panel");
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        bar.add_css_class("ls-panel-bar");
        bar.append(&strip_scroller);
        bar.append(&add);
        bar.append(&refresh);
        bar.append(&maximize);
        bar.append(&close);

        let launcher = gtk::Box::new(gtk::Orientation::Vertical, 4);
        launcher.add_css_class("ls-launcher");
        launcher.set_valign(gtk::Align::Center);
        launcher.set_halign(gtk::Align::Center);
        launcher.set_focusable(true);
        let heading = gtk::Label::new(Some("Open a surface"));
        heading.add_css_class("title-4");
        heading.set_margin_bottom(8);
        launcher.append(&heading);
        for kind in SURFACES {
            let (_, title, icon, letter) = kind.facts();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.append(&icons::image(icon));
            let label = gtk::Label::new(Some(title));
            label.set_hexpand(true);
            label.set_xalign(0.0);
            row.append(&label);
            let key = gtk::Label::new(Some(letter.to_ascii_uppercase().encode_utf8(&mut [0; 4])));
            key.add_css_class("ls-keycap");
            row.append(&key);
            let button = gtk::Button::builder().child(&row).action_name("win.panel-open").build();
            button.set_action_target_value(Some(&kind.name().to_variant()));
            button.add_css_class("flat");
            button.set_size_request(260, -1);
            launcher.append(&button);
        }

        let diff = DiffView::new(&app);
        let files = FilesSurface::new(&app);
        let pulls = PullsSurface::new(&app);
        let agents = AgentsSurface::new();
        let devices = DevicesSurface::new(&app);
        let browser = BrowserSurface::new();
        let stack = gtk::Stack::new();
        stack.add_named(&launcher, Some("launcher"));
        stack.add_named(&diff.root, Some("diff"));
        stack.add_named(&files.root, Some("files"));
        stack.add_named(&pulls.root, Some("pulls"));
        stack.add_named(&agents.root, Some("agents"));
        stack.add_named(&devices.root, Some("devices"));
        stack.add_named(&browser.root, Some("browser"));
        root.append(&bar);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        root.append(&stack);

        crate::providers::clicked(&refresh, &app, |app| {
            if let Some(kind) = app.panel.active.get() {
                app.panel.refresh(kind, true);
            }
        });
        let weak = Weak::clone(&app);
        maximize.connect_toggled(move |button| {
            if let Some(app) = weak.upgrade() {
                app.set_panel_maximized(button.is_active());
            }
        });
        crate::providers::clicked(&close, &app, |app| app.panel.hide());
        Self {
            root,
            strip,
            stack,
            launcher,
            maximize,
            open: RefCell::new(Vec::new()),
            active: Cell::new(None),
            place: RefCell::new(Place::default()),
            diff,
            files,
            pulls,
            agents,
            devices,
            browser,
            app,
        }
    }

    pub fn hide(&self) {
        self.maximize.set_active(false);
        self.root.set_visible(false);
    }

    pub fn toggle_panel(&self) {
        if self.root.is_visible() {
            self.hide();
            return;
        }
        self.root.set_visible(true);
        self.activate_or_launch(self.active.get());
    }

    fn activate_or_launch(&self, kind: Option<Surface>) {
        match kind {
            Some(kind) => self.activate(kind),
            None => self.show_launcher(),
        }
    }

    pub fn launcher_visible(&self) -> bool {
        self.root.is_visible() && self.active.get().is_none()
    }

    pub fn toggle(&self, kind: Surface) {
        if self.showing(kind) {
            self.hide();
            return;
        }
        self.show(kind);
    }

    pub fn showing(&self, kind: Surface) -> bool {
        self.root.is_visible() && self.active.get() == Some(kind)
    }

    pub fn show(&self, kind: Surface) {
        self.root.set_visible(true);
        if !self.open.borrow().contains(&kind) {
            self.open.borrow_mut().push(kind);
        }
        self.activate(kind);
    }

    fn activate(&self, kind: Surface) {
        self.active.set(Some(kind));
        self.stack.set_visible_child_name(kind.name());
        self.render_strip();
        self.refresh(kind, false);
        if kind == Surface::Browser {
            self.browser.focus();
        }
    }

    fn show_launcher(&self) {
        self.active.set(None);
        self.stack.set_visible_child_name("launcher");
        self.render_strip();
        if self.root.is_visible() {
            self.launcher.grab_focus();
        }
    }

    pub fn close_tab(&self, kind: Surface) {
        let Some(position) = self.index_of(kind) else { return };
        self.open.borrow_mut().remove(position);
        if self.active.get() != Some(kind) {
            self.render_strip();
            return;
        }
        let next = {
            let open = self.open.borrow();
            open.get(position).or_else(|| open.get(position.wrapping_sub(1))).copied()
        };
        self.activate_or_launch(next);
    }

    pub fn close_active(&self) -> bool {
        let Some(kind) = self.active.get().filter(|_| self.root.is_visible()) else { return false };
        self.close_tab(kind);
        true
    }

    pub fn close_where(&self, keep: impl Fn(usize, Surface) -> bool) {
        let mut index = 0;
        self.open.borrow_mut().retain(|kind| {
            let kept = keep(index, *kind);
            index += 1;
            kept
        });
        if self.active.get().is_some_and(|kind| self.open.borrow().contains(&kind)) {
            self.render_strip();
        } else {
            let first = self.open.borrow().first().copied();
            self.activate_or_launch(first);
        }
    }

    pub fn index_of(&self, kind: Surface) -> Option<usize> {
        self.open.borrow().iter().position(|open| *open == kind)
    }

    pub fn step_tab(&self, offset: isize) {
        let next = {
            let open = self.open.borrow();
            let current = self.active.get().and_then(|active| self.index_of(active)).unwrap_or(0);
            let target = (current + open.len()).checked_add_signed(offset);
            target.and_then(|target| open.iter().copied().cycle().nth(target))
        };
        let Some(next) = next else { return };
        self.root.set_visible(true);
        self.activate(next);
    }

    pub fn set_maximized(&self, maximized: bool) {
        self.maximize.set_active(maximized);
    }

    fn render_strip(&self) {
        crate::picker::clear(&self.strip);
        let active = self.active.get();
        for kind in self.open.borrow().iter().copied() {
            let (_, title, icon, _) = kind.facts();
            let tab = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            tab.add_css_class("ls-tab");
            if active == Some(kind) {
                tab.add_css_class("active");
            }
            tab.append(&icons::image(icon));
            tab.append(&gtk::Label::new(Some(title)));
            let close = icons::flat(icons::CLOSE, &format!("Close {title} (Ctrl+W)"));
            close.set_action_name(Some("win.panel-close"));
            close.set_action_target_value(Some(&kind.name().to_variant()));
            close.add_css_class("ls-tab-close");
            tab.append(&close);
            let click = gtk::GestureClick::builder().button(0).build();
            let weak = Weak::clone(&self.app);
            let holder = tab.downgrade();
            click.connect_pressed(move |gesture, _, x, y| {
                let (Some(app), Some(tab)) = (weak.upgrade(), holder.upgrade()) else { return };
                if gesture.current_button() == gdk::BUTTON_SECONDARY {
                    crate::actions::popup_menu(&tab, &tab_menu(kind), x, y);
                } else {
                    app.panel.activate(kind);
                }
            });
            tab.add_controller(click);
            self.strip.append(&tab);
        }
    }

    pub fn follow(&self, app: &Rc<App>) {
        let place = {
            let state = app.state.borrow();
            Place { thread: state.selected.clone(), dir: state.workspace_dir().map(str::to_owned) }
        };
        if *self.place.borrow() == place {
            return;
        }
        if self.place.borrow().dir != place.dir {
            self.files.forget(app);
            self.diff.forget_bases(app);
        }
        self.place.replace(place);
        self.diff.forget();
        match self.active.get().filter(|_| self.root.is_visible()) {
            Some(kind @ (Surface::Files | Surface::Diff | Surface::Pulls | Surface::Agents)) => {
                self.refresh(kind, false);
            }
            Some(Surface::Browser | Surface::Terminal | Surface::Devices) | None => {}
        }
    }

    pub fn refresh(&self, kind: Surface, force: bool) {
        let Some(app) = self.app.upgrade() else { return };
        match kind {
            Surface::Diff => self.diff.refresh(&app),
            Surface::Files => self.files.open(&app, force),
            Surface::Pulls => self.pulls.open(&app, force),
            Surface::Agents => self.agents.render(&app),
            Surface::Devices => self.devices.refresh(&app),
            Surface::Browser | Surface::Terminal => {}
        }
    }
}

fn tab_menu(kind: Surface) -> gio::Menu {
    let menu = gio::Menu::new();
    let target = kind.name().to_variant();
    let section = gio::Menu::new();
    if kind == Surface::Files {
        section.append(Some("Copy Path"), Some("win.panel-copy-path"));
    }
    for (label, action) in [
        ("Close", "win.panel-close"),
        ("Close Others", "win.panel-close-others"),
        ("Close to the Right", "win.panel-close-right"),
    ] {
        let item = gio::MenuItem::new(Some(label), None);
        item.set_action_and_target_value(Some(action), Some(&target));
        section.append_item(&item);
    }
    section.append(Some("Close All"), Some("win.panel-close-all"));
    menu.append_section(None, &section);
    menu
}
