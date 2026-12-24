use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use local_studio_core::{
    DownloadState, LocalAction, LocalController, LocalEndpoint, LocalEngineState, LocalMachineStatus, LocalRecord,
    LocalRegistry, LocalShare, LocalSnapshot, LocalTailnet, LocalUsage,
};

use crate::app::App;
use crate::format;
use crate::pages::{chart_card, meta, metric, pill};
use crate::state::{Page, State};

const REGISTRY_PAGE: usize = 25;
const GIGABYTE: u64 = 1_000_000_000;

pub struct Fleet {
    inner: Rc<Inner>,
}

struct Inner {
    app: Weak<App>,
    root: gtk::Box,
    error: gtk::Label,
    machines: adw::Bin,
    extras: adw::Bin,
    registry: adw::Bin,
    registry_status: gtk::Label,
    filter: gtk::SearchEntry,
    usage: adw::Bin,
    expanded: RefCell<HashSet<String>>,
    picked: RefCell<HashMap<String, String>>,
    armed: RefCell<Option<(String, u16)>>,
    registry_limit: Cell<usize>,
    acting: RefCell<HashSet<String>>,
    redraw: Cell<bool>,
    shown: RefCell<Shown>,
}

#[derive(Default)]
struct Shown {
    machines: Option<Vec<LocalController>>,
    skills: Skills,
    tailnet: Option<LocalTailnet>,
    record: Option<LocalRecord>,
    share: Option<LocalShare>,
    registry: Option<LocalRegistry>,
    usage: Option<LocalUsage>,
}

impl Shown {
    fn of(state: &State) -> Self {
        let skills = Skills::of(state);
        let Some(snapshot) = &state.local else { return Self { skills, ..Self::default() } };
        Self {
            machines: Some(snapshot.controllers.iter().map(drawn).collect()),
            skills,
            tailnet: snapshot.tailnet.clone(),
            record: snapshot.record.clone(),
            share: snapshot.share.clone(),
            registry: snapshot.registry.clone(),
            usage: Some(snapshot.usage.clone()),
        }
    }
}

fn drawn(controller: &LocalController) -> LocalController {
    let mut controller = LocalController { headline: String::new(), detail: String::new(), ..controller.clone() };
    if let Some(hardware) = &mut controller.hardware {
        hardware.gpus.clear();
        hardware.memory_total_bytes = 0;
        hardware.memory_free_bytes = 0;
        hardware.memory_used_bytes = (hardware.memory_used_bytes + GIGABYTE / 2) / GIGABYTE;
    }
    for endpoint in &mut controller.endpoints {
        endpoint.confirmed_at_ms = None;
        endpoint.latency_ms = None;
    }
    controller
}

#[derive(Default, PartialEq)]
struct Skills {
    bundled: bool,
    runs: Vec<crate::skills::OptimizerRun>,
    pending: Vec<(String, u16)>,
}

impl Skills {
    fn of(state: &State) -> Self {
        let mut pending: Vec<(String, u16)> = state.optimize_pending.values().cloned().collect();
        pending.sort_unstable();
        Self { bundled: state.optimizer_bundled, runs: state.optimizer_runs.clone(), pending }
    }
}

impl Fleet {
    pub fn new(app: &Rc<App>) -> Self {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
        let error = gtk::Label::new(None);
        error.add_css_class("error");
        error.set_wrap(true);
        error.set_xalign(0.0);
        error.set_visible(false);
        let machines = adw::Bin::new();
        let extras = adw::Bin::new();
        let filter = gtk::SearchEntry::builder().placeholder_text("Filter models, engines, hardware").build();
        let registry_status = gtk::Label::new(None);
        registry_status.add_css_class("ls-meta");
        registry_status.set_xalign(0.0);
        registry_status.set_wrap(true);
        let registry_head = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let registry_title = gtk::Label::new(Some("Registry"));
        registry_title.add_css_class("heading");
        registry_title.set_xalign(0.0);
        registry_head.append(&registry_title);
        registry_head.append(&registry_status);
        registry_head.append(&filter);
        let registry = adw::Bin::new();
        let usage = adw::Bin::new();
        content.append(&error);
        content.append(&machines);
        content.append(&extras);
        content.append(&registry_head);
        content.append(&registry);
        content.append(&usage);
        content.append(&about_group());
        let inner = Rc::new(Inner {
            app: Rc::downgrade(app),
            root: content,
            error,
            machines,
            extras,
            registry,
            registry_status,
            filter,
            usage,
            expanded: RefCell::new(HashSet::new()),
            picked: RefCell::new(HashMap::new()),
            armed: RefCell::new(None),
            registry_limit: Cell::new(REGISTRY_PAGE),
            acting: RefCell::new(HashSet::new()),
            redraw: Cell::new(true),
            shown: RefCell::new(Shown::default()),
        });
        let weak = Rc::downgrade(&inner);
        inner.filter.connect_search_changed(move |_| {
            let Some(fleet) = weak.upgrade() else { return };
            let Some(app) = fleet.app.upgrade() else { return };
            fleet.registry_limit.set(REGISTRY_PAGE);
            fleet.render_registry(app.state.borrow().local.as_ref());
        });
        poll(app, &inner);
        Self { inner }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.inner.root
    }

    pub fn render(&self, state: &State) {
        self.inner.render(state);
    }

    pub fn settled(&self, request: &str) {
        self.inner.settled(request);
    }
}

fn poll(app: &App, inner: &Rc<Inner>) {
    let request = app.core.request();
    app.core.run(|studio| studio.local_snapshot(request));
    let weak = Rc::downgrade(inner);
    glib::timeout_add_seconds_local(5, move || {
        let Some(fleet) = weak.upgrade() else { return glib::ControlFlow::Break };
        let Some(app) = fleet.app.upgrade() else { return glib::ControlFlow::Break };
        if app.state.borrow().page != Page::Local {
            let request = app.core.request();
            app.core.run(|studio| studio.local_snapshot(request));
        }
        glib::ControlFlow::Continue
    });
}

fn about_group() -> adw::PreferencesGroup {
    let about = adw::PreferencesGroup::builder().title("About Local").build();
    let about_text = gtk::Label::new(Some(
        "Every machine runs the Local controller. It finds its peers over Tailscale, launches models from Local AI Registry recipes, and serves them behind one gateway.\n\nNVIDIA GPUs on Linux with Docker run any registry recipe; Macs can serve the models they already have.",
    ));
    about_text.set_wrap(true);
    about_text.set_xalign(0.0);
    about_text.add_css_class("dim-label");
    about.add(&about_text);
    let link = gtk::LinkButton::with_label(
        "https://local-ai-registry.vercel.app/?topic=hardware",
        "See supported hardware and models",
    );
    link.set_halign(gtk::Align::Start);
    about.add(&link);
    about
}

impl Inner {
    fn act(&self, action: LocalAction) {
        let Some(app) = self.app.upgrade() else { return };
        let request = app.core.request();
        self.acting.borrow_mut().insert(request.clone());
        app.core.run(|studio| studio.local_action(request, action));
    }

    fn settled(&self, request: &str) {
        if self.acting.borrow_mut().remove(request) {
            self.redraw.set(true);
        }
    }

    fn render(self: &Rc<Self>, state: &State) {
        let snapshot = state.local.as_ref();
        let mut now = Shown::of(state);
        let before = self.shown.take();
        let all = self.redraw.take();
        let error = snapshot.and_then(|snapshot| snapshot.error.as_deref());
        self.error.set_visible(error.is_some());
        self.error.set_label(error.unwrap_or_default());
        if all || now.machines != before.machines || now.skills != before.skills {
            if self.in_use(snapshot.filter(|_| all)) {
                now.machines = None;
            } else {
                self.machines.set_child(Some(&self.machines_group(state)));
            }
        }
        if all || now.tailnet != before.tailnet || now.record != before.record || now.share != before.share {
            self.extras.set_child(snapshot.map(|snapshot| self.extras_box(snapshot)).as_ref());
        }
        if all || now.registry != before.registry {
            self.render_registry(snapshot);
        }
        if all || now.usage != before.usage {
            self.usage.set_child(Some(&usage_group(snapshot.map(|snapshot| &snapshot.usage))));
        }
        self.shown.replace(now);
    }

    fn in_use(&self, saved: Option<&LocalSnapshot>) -> bool {
        let focus = self.machines.root().and_then(|root| root.focus());
        let Some(focus) = focus.filter(|focus| focus.is_ancestor(&self.machines)) else { return false };
        let renamed = |entry: &adw::EntryRow| {
            let (target, name) = (entry.widget_name(), entry.text());
            saved.is_some_and(|snapshot| {
                snapshot.controllers.iter().any(|known| known.target == target.as_str() && known.name == name.trim())
            })
        };
        focus.ancestor(gtk::Popover::static_type()).is_some()
            || focus
                .ancestor(adw::EntryRow::static_type())
                .and_downcast::<adw::EntryRow>()
                .is_some_and(|entry| !renamed(&entry))
    }

    fn machines_group(self: &Rc<Self>, state: &State) -> adw::PreferencesGroup {
        let snapshot = state.local.as_ref();
        let group = adw::PreferencesGroup::builder().title("Machines").build();
        let scan = gtk::Button::with_label("Scan Tailnet");
        scan.add_css_class("flat");
        let weak = Rc::downgrade(self);
        scan.connect_clicked(move |button| {
            let Some(fleet) = weak.upgrade() else { return };
            button.set_label("Scanning…");
            fleet.act(LocalAction::ScanTailnet);
        });
        group.set_header_suffix(Some(&scan));
        let Some(snapshot) = snapshot else {
            group.add(&adw::ActionRow::builder().title("Loading machines…").build());
            return group;
        };
        if !snapshot.controllers.iter().any(|controller| controller.has_controller) {
            group.add(
                &adw::ActionRow::builder()
                    .title("No machines yet")
                    .subtitle("Start the Local controller, or scan your tailnet.")
                    .build(),
            );
        }
        for controller in snapshot.controllers.iter().filter(|controller| controller.has_controller) {
            group.add(&self.controller_row(state, controller));
        }
        group
    }

    fn controller_row(self: &Rc<Self>, current: &State, controller: &LocalController) -> adw::ExpanderRow {
        let stale = controller.endpoints.iter().any(|endpoint| endpoint.stale);
        let dot = if stale && controller.status == LocalMachineStatus::Serving {
            "unreachable"
        } else {
            crate::dashboard_engines::status_class(controller.status)
        };
        let subtitle = &controller.summary;
        let mut title = format::escape(&controller.name);
        if controller.local {
            title.push_str("  <span size=\"small\" alpha=\"55%\">this machine</span>");
        }
        let row = adw::ExpanderRow::builder().title(title).subtitle(format::escape(subtitle)).subtitle_lines(1).build();
        let status = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        status.add_css_class("ls-dot");
        status.add_css_class(dot);
        status.set_valign(gtk::Align::Center);
        row.add_prefix(&status);
        if let Some(meter) = memory_meter(controller) {
            row.add_suffix(&meter);
        }
        self.keep_expanded(&row, controller.target.clone());
        for child in facts(controller) {
            row.add_row(&child);
        }
        for endpoint in &controller.endpoints {
            row.add_row(&self.endpoint_row(current, controller, endpoint));
            if let Some(run) = crate::skills::optimizer_run(current, &controller.target, endpoint.port) {
                row.add_row(&crate::skills::optimizer_row(&self.app, run));
            }
        }
        for job in &controller.jobs {
            row.add_row(&self.job_row(controller, job));
        }
        if let Some(combo) = self.loader(controller) {
            row.add_row(&combo);
        }
        let rename = adw::EntryRow::builder().title("Name").text(&controller.name).show_apply_button(true).build();
        let weak = Rc::downgrade(self);
        rename.set_widget_name(&controller.target);
        let target = controller.target.clone();
        rename.connect_apply(move |entry| {
            act_on(&weak, LocalAction::Rename { controller: target.clone(), name: entry.text().into() });
        });
        row.add_row(&rename);
        row
    }

    fn endpoint_row(
        self: &Rc<Self>,
        current: &State,
        controller: &LocalController,
        endpoint: &LocalEndpoint,
    ) -> adw::ActionRow {
        let port = endpoint.port;
        let (state, error) = match endpoint.state {
            LocalEngineState::Loaded if endpoint.stale => (" · not confirmed recently", endpoint.error.as_deref()),
            LocalEngineState::Loaded => ("", None),
            LocalEngineState::Empty => (" · no model loaded", endpoint.error.as_deref()),
            LocalEngineState::Unreachable => (" · not answering", endpoint.error.as_deref()),
        };
        let mut subtitle = String::new();
        if endpoint.controller_id.is_empty() {
            subtitle.push_str(&endpoint.address);
        } else {
            write!(subtitle, ":{port}").ok();
        }
        subtitle.push_str(state);
        if let Some(error) = error {
            subtitle.push_str(" · ");
            subtitle.push_str(error);
        }
        let title = format::escape(&crate::dashboard_engines::models(endpoint));
        let endpoint_row = adw::ActionRow::builder().title(title).subtitle(format::escape(&subtitle)).build();
        endpoint_row.add_suffix(&crate::skills::optimize_button(&self.app, current, controller, endpoint));
        if !crate::dashboard::is_serving(endpoint) {
            return endpoint_row;
        }
        let armed = self.is_armed(&controller.target, port);
        let unload = gtk::Button::with_label(if armed { "Confirm unload" } else { "Unload" });
        unload.add_css_class("flat");
        if armed {
            unload.add_css_class("destructive-action");
        }
        unload.set_valign(gtk::Align::Center);
        let weak = Rc::downgrade(self);
        let target = controller.target.clone();
        unload.connect_clicked(move |button| {
            let Some(fleet) = weak.upgrade() else { return };
            if fleet.is_armed(&target, port) {
                fleet.armed.replace(None);
                button.set_label("Unloading…");
                button.set_sensitive(false);
                fleet.act(LocalAction::StopPort { controller: target.clone(), port });
            } else {
                fleet.armed.replace(Some((target.clone(), port)));
                button.set_label("Confirm unload");
                button.add_css_class("destructive-action");
            }
        });
        endpoint_row.add_suffix(&unload);
        let share = gtk::Button::with_label("Share");
        share.add_css_class("flat");
        share.set_valign(gtk::Align::Center);
        let weak = Rc::downgrade(self);
        let target = controller.target.clone();
        share.connect_clicked(move |_| act_on(&weak, LocalAction::PreviewShare { controller: target.clone(), port }));
        endpoint_row.add_suffix(&share);
        endpoint_row
    }

    fn is_armed(&self, controller: &str, port: u16) -> bool {
        self.armed.borrow().as_ref().is_some_and(|(target, armed)| target == controller && *armed == port)
    }

    fn job_row(self: &Rc<Self>, controller: &LocalController, job: &local_studio_core::LocalJob) -> adw::ActionRow {
        let job_row = adw::ActionRow::builder()
            .title(format::escape(&job.recipe_id))
            .subtitle(format::escape(&job.detail))
            .build();
        if job.failed {
            job_row.add_css_class("error");
        }
        let cancel = gtk::Button::with_label(if job.failed { "Dismiss" } else { "Cancel" });
        cancel.add_css_class("flat");
        cancel.set_valign(gtk::Align::Center);
        let weak = Rc::downgrade(self);
        let target = controller.target.clone();
        let run = job.id.clone();
        cancel.connect_clicked(move |_| {
            act_on(&weak, LocalAction::StopRun { controller: target.clone(), run: run.clone() });
        });
        job_row.add_suffix(&cancel);
        job_row
    }

    fn loader(self: &Rc<Self>, controller: &LocalController) -> Option<adw::ComboRow> {
        let ready: Vec<_> =
            controller.recipes.iter().filter(|recipe| recipe.fits && recipe.blocked.is_none()).collect();
        let first = ready.first()?;
        let names = gtk::StringList::new(&[]);
        for recipe in &ready {
            names.append(&format!("{} · {}", recipe.model, recipe.engine));
        }
        let combo = adw::ComboRow::builder().title("Load a model").model(&names).build();
        let (index, chosen) = {
            let picked = self.picked.borrow();
            let kept = picked.get(&controller.target);
            (0..).zip(&ready).find(|(_, recipe)| kept == Some(&recipe.id)).unwrap_or((0, first))
        };
        combo.set_selected(index);
        combo.set_subtitle(&format::escape(&chosen.detail));
        let choices: Rc<[(String, String)]> =
            ready.iter().map(|recipe| (recipe.id.clone(), recipe.detail.clone())).collect();
        let (weak, target, listed) = (Rc::downgrade(self), controller.target.clone(), Rc::clone(&choices));
        combo.connect_selected_notify(move |combo| {
            let chosen = usize::try_from(combo.selected()).ok().and_then(|index| listed.get(index));
            let (Some(fleet), Some((recipe, detail))) = (weak.upgrade(), chosen) else { return };
            combo.set_subtitle(&format::escape(detail));
            fleet.picked.borrow_mut().insert(target.clone(), recipe.clone());
        });
        let load = gtk::Button::with_label("Load");
        load.add_css_class("suggested-action");
        load.set_valign(gtk::Align::Center);
        let weak = Rc::downgrade(self);
        let target = controller.target.clone();
        let replace = controller.endpoints.iter().any(crate::dashboard::is_serving);
        let picker = combo.clone();
        load.connect_clicked(move |button| {
            let Some(fleet) = weak.upgrade() else { return };
            let chosen = usize::try_from(picker.selected()).ok().and_then(|index| choices.get(index));
            let Some((recipe, _)) = chosen else { return };
            button.set_label("Loading…");
            button.set_sensitive(false);
            fleet.act(LocalAction::RunRecipe { controller: target.clone(), recipe: recipe.clone(), replace });
        });
        combo.add_suffix(&load);
        Some(combo)
    }

    fn extras_box(self: &Rc<Self>, snapshot: &LocalSnapshot) -> gtk::Box {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 24);
        if let Some(tailnet) = &snapshot.tailnet {
            let group = adw::PreferencesGroup::builder().title("Tailnet").build();
            if !tailnet.available {
                group.set_description(Some("Tailscale is not available on this machine."));
            }
            for device in &tailnet.devices {
                let row = adw::ActionRow::builder()
                    .title(format::escape(&device.name))
                    .subtitle(format::escape(&format!("{} · {}", device.ip, device.os)))
                    .build();
                let (label, action) = match (&device.controller_url, device.linked) {
                    (Some(url), true) => ("Disconnect", LocalAction::Disconnect { url: url.clone() }),
                    (Some(url), false) => ("Connect", LocalAction::Connect { url: url.clone() }),
                    (None, _) => ("Deploy", LocalAction::Deploy { ip: device.ip.clone(), name: device.name.clone() }),
                };
                let button = gtk::Button::with_label(label);
                button.add_css_class("flat");
                button.set_valign(gtk::Align::Center);
                let weak = Rc::downgrade(self);
                button.connect_clicked(move |button| {
                    button.set_sensitive(false);
                    act_on(&weak, action.clone());
                });
                row.add_suffix(&button);
                group.add(&row);
            }
            column.append(&group);
        }
        if let Some(record) = &snapshot.record {
            column.append(&record_group(record));
        }
        if let Some(share) = &snapshot.share {
            column.append(&self.share_group(share));
        }
        column
    }

    fn share_group(self: &Rc<Self>, share: &LocalShare) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder()
            .title("Share to the registry")
            .description(format::escape(&share.title))
            .build();
        let files = share.files.join(", ");
        for (title, value) in [("Target", share.target.as_str()), ("Branch", share.branch.as_str()), ("Files", &files)]
        {
            group.add(&adw::ActionRow::builder().title(title).subtitle(format::escape(value)).build());
        }
        let lists = [("Scrubbed", &share.redactions), ("Issues", &share.issues), ("Blockers", &share.blockers)];
        for (title, values) in lists.into_iter().filter(|(_, values)| !values.is_empty()) {
            group.add(&adw::ActionRow::builder().title(title).subtitle(format::escape(&values.join("\n"))).build());
        }
        if let Some(url) = &share.pull_request_url {
            let link = gtk::LinkButton::with_label(url, "Pull request opened");
            group.add(&link);
        } else if share.blockers.is_empty() {
            let create = gtk::Button::with_label("Create PR");
            create.add_css_class("suggested-action");
            create.add_css_class("pill");
            create.set_halign(gtk::Align::Start);
            create.set_margin_top(8);
            let weak = Rc::downgrade(self);
            let (controller, port) = (share.controller.clone(), share.port);
            create.connect_clicked(move |button| {
                button.set_label("Creating PR…");
                button.set_sensitive(false);
                act_on(&weak, LocalAction::Share { controller: controller.clone(), port });
            });
            group.add(&create);
        }
        group
    }

    fn render_registry(self: &Rc<Self>, snapshot: Option<&LocalSnapshot>) {
        let group = adw::PreferencesGroup::new();
        let Some(registry) = snapshot.and_then(|snapshot| snapshot.registry.as_ref()) else {
            self.registry_status.set_label("The registry loads with the first snapshot.");
            self.registry.set_child(Some(&group));
            return;
        };
        let models = matching_models(registry, &self.filter.text());
        let mut status = String::new();
        let mut lead = "Matched ";
        for entry in &registry.matches {
            write!(status, "{lead}{}× {}", entry.count, entry.name).ok();
            lead = ", ";
        }
        if !status.is_empty() {
            status.push_str(" · ");
        }
        write!(status, "{} of {} models", models.len(), registry.total).ok();
        if let Some(commit) = &registry.commit {
            status.push_str(" · ");
            status.extend(commit.chars().take(7));
        }
        if let Some(error) = &registry.error {
            status.push_str(" · ");
            status.push_str(error);
        }
        self.registry_status.set_label(&status);
        let limit = self.registry_limit.get();
        for model in models.iter().take(limit) {
            let fits = model.variants.iter().filter(|variant| variant.fits).count();
            let row = adw::ExpanderRow::builder()
                .title(format::escape(&model.repo))
                .subtitle(format!("{} variants · {fits} fit", model.variants.len()))
                .build();
            self.keep_expanded(&row, model.repo.clone());
            for variant in &model.variants {
                let download = registry.downloads.iter().find(|download| download.recipe == variant.id);
                row.add_row(&self.variant_row(&registry.controller, variant, download.map(|download| &download.state)));
            }
            group.add(&row);
        }
        if models.len() > limit {
            let more = gtk::Button::with_label(&format!("Show more ({} left)", models.len() - limit));
            more.add_css_class("flat");
            more.set_margin_top(6);
            let weak = Rc::downgrade(self);
            more.connect_clicked(move |_| {
                let Some(fleet) = weak.upgrade() else { return };
                let Some(app) = fleet.app.upgrade() else { return };
                fleet.registry_limit.set(fleet.registry_limit.get() + REGISTRY_PAGE);
                fleet.render_registry(app.state.borrow().local.as_ref());
            });
            group.add(&more);
        }
        self.registry.set_child(Some(&group));
    }

    fn keep_expanded(self: &Rc<Self>, row: &adw::ExpanderRow, key: String) {
        row.set_expanded(self.expanded.borrow().contains(&key));
        let weak = Rc::downgrade(self);
        row.connect_expanded_notify(move |row| {
            let Some(fleet) = weak.upgrade() else { return };
            let mut expanded = fleet.expanded.borrow_mut();
            if row.is_expanded() {
                expanded.insert(key.clone());
            } else {
                expanded.remove(&key);
            }
        });
    }

    fn variant_row(
        self: &Rc<Self>,
        controller: &str,
        variant: &local_studio_core::RegistryVariant,
        download: Option<&DownloadState>,
    ) -> adw::ActionRow {
        let mut detail = format!("{} × {}", variant.hardware_count, variant.hardware_id);
        for part in [&variant.format, &variant.precision].into_iter().flatten() {
            detail.push_str(" · ");
            detail.push_str(part);
        }
        if let Some(size) = variant.size_gb {
            write!(detail, " · {size:.0} GB").ok();
        }
        if let Some(DownloadState::Failed { reason }) = download {
            write!(detail, " · Download failed: {reason}").ok();
        }
        let (label, idle) = match download {
            Some(DownloadState::Downloading) => ("Downloading…", false),
            Some(DownloadState::Downloaded) => ("Downloaded", false),
            Some(DownloadState::Failed { .. }) | None => ("Download", true),
        };
        let child = adw::ActionRow::builder()
            .title(format::escape(&format!("{} · {}", variant.engine, variant.status)))
            .subtitle(format::escape(&detail))
            .build();
        let pills = [(variant.recommended, "Recommended"), (variant.fits, "Fits")];
        for (_, text) in pills.into_iter().filter(|(shown, _)| *shown) {
            child.add_suffix(&pill(text));
        }
        let inspect = gtk::Button::with_label("Inspect");
        inspect.add_css_class("flat");
        inspect.set_valign(gtk::Align::Center);
        let weak = Rc::downgrade(self);
        let (target, record) = (controller.to_string(), variant.id.clone());
        inspect.connect_clicked(move |_| {
            act_on(&weak, LocalAction::Inspect { controller: target.clone(), record: record.clone() });
        });
        child.add_suffix(&inspect);
        let download = gtk::Button::with_label(label);
        download.add_css_class("flat");
        download.set_valign(gtk::Align::Center);
        download.set_sensitive(idle);
        let weak = Rc::downgrade(self);
        let (target, record) = (controller.to_string(), variant.id.clone());
        download.connect_clicked(move |button| {
            button.set_label("Downloading…");
            button.set_sensitive(false);
            act_on(&weak, LocalAction::Download { controller: target.clone(), record: record.clone() });
        });
        child.add_suffix(&download);
        child
    }
}

fn act_on(fleet: &Weak<Inner>, action: LocalAction) {
    if let Some(fleet) = fleet.upgrade() {
        fleet.act(action);
    }
}

#[expect(clippy::disallowed_methods, reason = "folds case for a search match")]
fn matching_models<'a>(
    registry: &'a local_studio_core::LocalRegistry,
    filter: &str,
) -> Vec<&'a local_studio_core::RegistryModel> {
    let query = filter.to_lowercase();
    registry
        .models
        .iter()
        .filter(|model| {
            query.is_empty()
                || model.repo.to_lowercase().contains(&query)
                || model.variants.iter().any(|variant| {
                    variant.engine.to_lowercase().contains(&query)
                        || variant.hardware_id.to_lowercase().contains(&query)
                })
        })
        .collect()
}

fn memory_meter(controller: &LocalController) -> Option<gtk::Box> {
    let hardware = controller.hardware.as_ref().filter(|hardware| hardware.memory_capacity_bytes > 0)?;
    let meter = gtk::Box::new(gtk::Orientation::Vertical, 2);
    meter.set_valign(gtk::Align::Center);
    #[expect(clippy::cast_precision_loss, reason = "a memory fraction needs no exact bytes")]
    let fraction = hardware.memory_used_bytes as f64 / hardware.memory_capacity_bytes as f64;
    let bar = gtk::LevelBar::for_interval(0.0, 1.0);
    bar.set_value(fraction.clamp(0.0, 1.0));
    bar.set_size_request(96, 4);
    let label = gtk::Label::new(Some(&format!(
        "{} {} / {}",
        hardware.memory_label,
        format::gigabytes(hardware.memory_used_bytes),
        format::gigabytes(hardware.memory_capacity_bytes)
    )));
    label.add_css_class("ls-meta");
    meter.append(&label);
    meter.append(&bar);
    Some(meter)
}

fn facts(controller: &LocalController) -> Vec<adw::ActionRow> {
    let address = adw::ActionRow::builder().title("Address").subtitle(format::escape(&controller.url)).build();
    if let Some(version) = &controller.version {
        address.add_suffix(&meta(&format!("v{version}")));
    }
    let served = adw::ActionRow::builder()
        .title("Served")
        .subtitle(format!(
            "{} tokens · {} requests",
            format::tokens(controller.tokens),
            format::tokens(controller.requests)
        ))
        .build();
    let mut rows = vec![address, served];
    if let Some(hardware) = &controller.hardware {
        rows.push(
            adw::ActionRow::builder()
                .title("Hardware")
                .subtitle(format::escape(&format!("{} · {} CPUs", hardware.gpu_summary, hardware.cpus)))
                .build(),
        );
    }
    rows
}

fn record_group(record: &LocalRecord) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(format::escape(&format!("Record {}", record.id))).build();
    if let Some(command) = &record.command {
        let label = gtk::Label::new(Some(command));
        label.add_css_class("ls-mono");
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_selectable(true);
        label.set_xalign(0.0);
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 6);
        frame.add_css_class("ls-code");
        frame.append(&label);
        let copy = gtk::Button::with_label("Use config");
        copy.add_css_class("flat");
        copy.set_halign(gtk::Align::Start);
        let text = command.clone();
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&text);
            button.set_label("Copied");
        });
        frame.append(&copy);
        group.add(&frame);
    }
    if let Some(repo) = &record.weights_repo {
        let weights = record
            .weights_revision
            .as_deref()
            .map_or_else(|| format::escape(repo), |revision| format::escape(&format!("{repo} @ {revision}")));
        group.add(&adw::ActionRow::builder().title("Weights").subtitle(weights).build());
    }
    let documents = [
        ("Recipe", &record.recipe_json),
        ("Model instance", &record.model_instance_json),
        ("Model", &record.model_json),
        ("Hardware", &record.hardware_json),
    ];
    for (title, json) in documents.into_iter().filter(|(_, json)| !json.trim().is_empty()) {
        let row = adw::ExpanderRow::builder().title(title).build();
        let label = gtk::Label::new(Some(json));
        label.add_css_class("ls-mono");
        label.set_selectable(true);
        label.set_xalign(0.0);
        label.set_margin_start(12);
        label.set_margin_end(12);
        label.set_margin_top(8);
        label.set_margin_bottom(8);
        row.add_row(&label);
        group.add(&row);
    }
    group
}

fn usage_group(usage: Option<&LocalUsage>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title("Usage").build();
    let Some(usage) = usage else { return group };
    let metrics = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    metrics.set_homogeneous(true);
    metrics.append(&metric("Today", &format::tokens(usage.today_tokens), "tokens"));
    metrics.append(&metric("This week", &format::tokens(usage.week_tokens), "tokens"));
    metrics.append(&metric("All time", &format::tokens(usage.all_tokens), "tokens"));
    metrics.append(&metric(
        "Requests",
        &format::tokens(usage.requests),
        &format!("{} measured", format::tokens(usage.measured_requests)),
    ));
    group.add(&metrics);
    let chart = chart_card("Daily processed tokens", &usage.daily);
    chart.set_margin_top(10);
    group.add(&chart);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_margin_top(10);
    for model in &usage.models {
        let row = adw::ActionRow::builder()
            .title(format::escape(&model.model))
            .subtitle(format!(
                "{} requests · {:.0}% share{}",
                format::tokens(model.requests),
                model.share_percent,
                if model.measured { "" } else { " · estimated" }
            ))
            .build();
        row.add_suffix(&meta(&format!("{} tokens", format::tokens(model.tokens))));
        list.append(&row);
    }
    if !usage.models.is_empty() {
        group.add(&list);
    }
    group
}
