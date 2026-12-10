use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Weak;

use adw::prelude::*;
use gtk::{gdk, glib};
use local_studio_core::{Connection, ModelKey, PromptDraft, SendShortcut, Suggestion};

use crate::app::{App, Dirty};
use crate::extras::Extras;
use crate::format;
use crate::icons;
use crate::picker::{Picker, Row, Spec};
use crate::state::State;

const PLACEHOLDER: &str = "Ask anything, @tag files/folders, or / for commands";

#[derive(Clone, Copy)]
pub enum Pick {
    Model,
    Thinking,
}

#[derive(Clone, PartialEq)]
enum Choice {
    Default,
    Model(ModelKey),
    AddProvider,
}

impl Choice {
    fn is(&self, active: Option<&ModelKey>) -> bool {
        match (self, active) {
            (Self::Default, None) => true,
            (Self::Model(key), Some(active)) => key == active,
            _ => false,
        }
    }
}

pub struct Composer {
    pub root: adw::Clamp,
    working: gtk::Label,
    queue: gtk::Box,
    view: gtk::TextView,
    placeholder: gtk::Label,
    ghost: gtk::Label,
    suggestion: RefCell<Option<Suggestion>>,
    model: gtk::DropDown,
    models: gtk::StringList,
    model_keys: RefCell<Vec<Choice>>,
    thinking: Picker,
    stop: gtk::Button,
    run_started: Cell<Option<i64>>,
    shortcut: Cell<SendShortcut>,
    app: Weak<App>,
    pub extras: Extras,
    pub vim: crate::vim::Vim,
    pub tools: crate::tools::Tools,
    setup: crate::setup::SetupCard,
    pub options: crate::options::Options,
    markdown: Cell<bool>,
}

impl Composer {
    #[expect(clippy::too_many_lines, reason = "one composer layout built in place")]
    pub fn new(app: Weak<App>) -> Self {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let working = gtk::Label::new(None);
        working.add_css_class("ls-working");
        working.set_xalign(0.0);
        working.set_margin_start(6);
        working.set_visible(false);
        let queue = gtk::Box::new(gtk::Orientation::Vertical, 4);
        queue.set_visible(false);

        let view = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .accepts_tab(false)
            .top_margin(6)
            .bottom_margin(6)
            .left_margin(6)
            .right_margin(6)
            .build();
        let vim = crate::vim::Vim::new(&view);
        let placeholder = gtk::Label::new(Some(PLACEHOLDER));
        placeholder.add_css_class("ls-placeholder");
        placeholder.set_halign(gtk::Align::Start);
        placeholder.set_valign(gtk::Align::Start);
        placeholder.set_margin_start(8);
        placeholder.set_margin_top(6);
        placeholder.set_can_target(false);
        placeholder.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let ghost = gtk::Label::new(None);
        ghost.add_css_class("ls-ghost");
        ghost.set_can_target(false);
        ghost.set_visible(false);
        view.add_overlay(&ghost, 0, 0);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .min_content_height(44)
            .max_content_height(240)
            .child(&view)
            .build();
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&scroller));
        overlay.add_overlay(&placeholder);

        let models = gtk::StringList::new(&[]);
        let model = picker(&models, "Model");
        model.set_enable_search(true);
        model.set_expression(Some(gtk::PropertyExpression::new(
            gtk::StringObject::static_type(),
            None::<&gtk::Expression>,
            "string",
        )));
        let thinking = thinking_picker(&app);
        let stop = icons::button(icons::STOP, "Stop Generation");
        stop.add_css_class("ls-stop");
        stop.set_visible(false);
        let send = icons::button(icons::UP, "Send Message");
        send.add_css_class("ls-send");
        send.add_css_class("suggested-action");
        let extras = Extras::new(Weak::clone(&app));
        let tools = crate::tools::Tools::new(&app);
        let setup = crate::setup::SetupCard::new(&app);
        let options = crate::options::Options::new(&app);
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        footer.append(&extras.attach);
        footer.append(&model);
        footer.append(&options.compare);
        footer.append(&thinking.button);
        footer.append(&options.tier.button);
        footer.append(&tools.meter);
        footer.append(&tools.stash.button);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        footer.append(&spacer);
        footer.append(&vim.label);
        footer.append(&stop);
        footer.append(&send);

        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        card.add_css_class("ls-composer");
        card.append(&extras.menu);
        card.append(&extras.chips);
        card.append(&overlay);
        card.append(&footer);
        column.append(&working);
        column.append(&setup.root);
        column.append(&queue);
        column.append(&card);
        let root = adw::Clamp::builder().maximum_size(820).tightening_threshold(640).child(&column).build();
        root.set_margin_start(20);
        root.set_margin_end(20);
        root.set_margin_bottom(16);
        root.set_margin_top(4);

        let buffer = view.buffer();
        let hint = placeholder.clone();
        let weak = Weak::clone(&app);
        let watched = view.clone();
        buffer.connect_changed(move |buffer| {
            hint.set_visible(buffer.char_count() == 0);
            if let Some(app) = weak.upgrade() {
                app.composer.extras.changed(&app, &watched);
                app.composer.ask(&app);
            }
        });
        let weak = Weak::clone(&app);
        buffer.connect_cursor_position_notify(move |_| {
            if let Some(app) = weak.upgrade() {
                app.composer.ask(&app);
            }
        });
        let weak = Weak::clone(&app);
        view.connect_paste_clipboard(move |view| {
            let clipboard = view.clipboard();
            if !clipboard.formats().contains_type(gdk::Texture::static_type()) {
                return;
            }
            view.stop_signal_emission_by_name("paste-clipboard");
            let weak = Weak::clone(&weak);
            clipboard.read_texture_async(None::<&gtk::gio::Cancellable>, move |result| {
                if let (Some(app), Ok(Some(texture))) = (weak.upgrade(), result) {
                    app.composer.extras.attach_texture(&texture);
                }
            });
        });

        let weak = Weak::clone(&app);
        send.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.composer.submit(&app);
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Weak::clone(&app);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(app) = weak.upgrade() else { return glib::Propagation::Proceed };
            let view = &app.composer.view;
            if app.composer.extras.key(&app, view, key) == glib::Propagation::Stop {
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Tab && crate::keyboard::plain(modifiers) && app.composer.take_ghost(&app) {
                return glib::Propagation::Stop;
            }
            if app.composer.vim.key(view, key, modifiers) == glib::Propagation::Stop {
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape && crate::keyboard::plain(modifiers) && crate::keyboard::composer_escape(&app) {
                return glib::Propagation::Stop;
            }
            let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
            if control && !shift && app.composer.markdown.get() {
                let marker = match key.to_lower() {
                    gdk::Key::b => Some("**"),
                    gdk::Key::i => Some("_"),
                    gdk::Key::e => Some("`"),
                    _ => None,
                };
                if let Some(marker) = marker {
                    app.composer.wrap_selection(marker);
                    return glib::Propagation::Stop;
                }
            }
            if !matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) {
                return glib::Propagation::Proceed;
            }
            let sends = match app.composer.shortcut.get() {
                SendShortcut::Enter => !shift && !control,
                SendShortcut::ModEnterMultiline | SendShortcut::ModEnter => control,
            };
            if sends {
                app.composer.submit(&app);
                return glib::Propagation::Stop;
            }
            if app.composer.shortcut.get() == SendShortcut::ModEnter && !shift {
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        view.add_controller(keys);
        let weak = Weak::clone(&app);
        stop.connect_clicked(move |_| {
            let Some(app) = weak.upgrade() else { return };
            let thread = app.state.borrow().selected.clone();
            if let Some(thread) = thread {
                app.core.run(|studio| studio.abort(thread));
            }
        });
        let weak = Weak::clone(&app);
        model.connect_selected_notify(move |dropdown| {
            let Some(app) = weak.upgrade() else { return };
            if app.syncing.get() {
                return;
            }
            let Some(choice) = usize::try_from(dropdown.selected())
                .ok()
                .and_then(|index| app.composer.model_keys.borrow().get(index).cloned())
            else {
                return;
            };
            let key = match choice {
                Choice::AddProvider => {
                    app.render(Dirty { composer: true, ..Dirty::default() });
                    app.open_settings(Some("providers"));
                    return;
                }
                Choice::Default => None,
                Choice::Model(key) => Some(key),
            };
            let thread = app.state.borrow().selected.clone();
            match thread {
                Some(thread) => {
                    if let Some(key) = key {
                        app.core.run(|studio| studio.set_model(thread, key.provider, key.model));
                    }
                }
                None => app.state.borrow_mut().draft_settings.model = key,
            }
            app.render(Dirty { composer: true, ..Dirty::default() });
        });
        let weak = Weak::clone(&app);
        let label = working.clone();
        glib::timeout_add_seconds_local(1, move || {
            let Some(app) = weak.upgrade() else { return glib::ControlFlow::Break };
            if let Some(started) = app.composer.run_started.get() {
                label.set_label(&format!(
                    "Working for {}",
                    format::duration(u64::try_from(format::now_ms() - started).unwrap_or(0))
                ));
            }
            glib::ControlFlow::Continue
        });

        Self {
            root,
            working,
            queue,
            view,
            placeholder,
            ghost,
            suggestion: RefCell::new(None),
            model,
            models,
            model_keys: RefCell::new(Vec::new()),
            thinking,
            stop,
            run_started: Cell::new(None),
            shortcut: Cell::new(SendShortcut::Enter),
            app,
            extras,
            vim,
            tools,
            setup,
            options,
            markdown: Cell::new(true),
        }
    }

    pub fn wrap_selection(&self, marker: &str) {
        let buffer = self.view.buffer();
        let (start, end) = buffer.selection_bounds().unwrap_or_else(|| {
            let cursor = buffer.iter_at_mark(&buffer.get_insert());
            (cursor, cursor)
        });
        let selected = buffer.text(&start, &end, false);
        let empty = selected.is_empty();
        let (mut start, mut end) = (start, end);
        buffer.begin_user_action();
        buffer.delete(&mut start, &mut end);
        buffer.insert(&mut start, &format!("{marker}{selected}{marker}"));
        if empty {
            let mut cursor = start;
            cursor.backward_chars(i32::try_from(marker.chars().count()).unwrap_or(0));
            buffer.place_cursor(&cursor);
        }
        buffer.end_user_action();
    }

    fn composer_id(app: &App) -> String {
        app.state.borrow().selected.clone().unwrap_or_default()
    }

    fn around_cursor(&self) -> (glib::GString, glib::GString) {
        let buffer = self.view.buffer();
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        (buffer.text(&buffer.start_iter(), &cursor, false), buffer.text(&cursor, &buffer.end_iter(), false))
    }

    fn ask(&self, app: &App) {
        self.paint();
        let (before, after) = self.around_cursor();
        let composer = Self::composer_id(app);
        app.core.run(|studio| studio.suggest(composer, before.into(), after.into()));
    }

    pub fn suggested(&self, app: &App, composer: &str, suggestion: Option<Suggestion>) {
        if app.state.borrow().selected.as_deref().unwrap_or_default() == composer {
            self.suggestion.replace(suggestion);
            self.paint();
        }
    }

    fn ghost(&self) -> Option<String> {
        let (before, after) = self.around_cursor();
        let suggestion = self.suggestion.borrow();
        local_studio_core::ghost_text(suggestion.as_ref()?, &before, &after)
    }

    fn paint(&self) {
        let Some(text) = self.ghost() else {
            self.ghost.set_visible(false);
            return;
        };
        let buffer = self.view.buffer();
        let spot = self.view.iter_location(&buffer.iter_at_mark(&buffer.get_insert()));
        self.ghost.set_label(&text);
        self.view.move_overlay(&self.ghost, spot.x(), spot.y());
        self.ghost.set_visible(true);
    }

    pub fn shown_ghost(&self) -> Option<String> {
        self.ghost.is_visible().then(|| self.ghost.label().to_string())
    }

    pub fn take_ghost(&self, app: &App) -> bool {
        let Some(text) = self.ghost() else { return false };
        let composer = Self::composer_id(app);
        app.core.run(|studio| studio.accept_suggestion(composer));
        self.view.buffer().insert_at_cursor(&text);
        true
    }

    pub fn text(&self) -> String {
        let buffer = self.view.buffer();
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string()
    }

    pub fn set_text(&self, text: &str) {
        self.view.buffer().set_text(text);
    }

    pub fn view(&self) -> &gtk::TextView {
        &self.view
    }

    pub fn reset(&self) {
        self.set_text("");
        self.extras.reset();
        self.vim.reset(&self.view);
    }

    pub fn type_text(&self, app: &std::rc::Rc<App>, text: &str) {
        let buffer = self.view.buffer();
        buffer.set_text(text);
        buffer.place_cursor(&buffer.end_iter());
        self.extras.changed(app, &self.view);
    }

    pub fn open_picker(&self, which: Pick) {
        match which {
            Pick::Model => {
                if self.model.is_visible() {
                    self.model.activate();
                }
            }
            Pick::Thinking => self.thinking.popup(),
        }
    }

    pub fn submit_steer(&self, app: &std::rc::Rc<App>) {
        app.force_steer.set(true);
        self.submit(app);
        app.force_steer.set(false);
    }

    pub fn focus(&self) {
        self.view.grab_focus();
    }

    pub fn submit(&self, app: &std::rc::Rc<App>) {
        let text = self.text().trim().to_string();
        if text.is_empty() && !self.extras.has_attachments() {
            return;
        }
        let (images, files, contexts) = self.extras.take();
        self.extras.remember(&text);
        self.set_text("");
        let mut prompt = String::new();
        for (label, body) in &contexts {
            if !prompt.is_empty() {
                prompt.push_str("\n\n");
            }
            write!(prompt, "{label}:\n```\n{body}\n```").ok();
        }
        if !text.is_empty() {
            if !prompt.is_empty() {
                prompt.push_str("\n\n");
            }
            prompt.push_str(&text);
        }
        app.send(PromptDraft { text: prompt, images, files }, text);
    }

    #[expect(clippy::too_many_lines, reason = "one pass over every composer control")]
    pub fn render(&self, state: &State) {
        self.shortcut.set(state.settings.send_shortcut);
        self.vim.render(&self.view, state);
        self.markdown.set(state.settings.rich_text_composer);
        self.tools.render(state);
        self.setup.render(state);
        self.options.render(state);
        let info = state.selected.as_ref().and(state.info.as_ref());
        let busy = info.is_some_and(|info| info.busy);
        self.stop.set_visible(busy);
        let status = info.and_then(|info| {
            if info.compacting {
                Some(Cow::Borrowed("Compacting…"))
            } else if info.retry_attempt > 0 {
                Some(Cow::Owned(format!("Retrying (attempt {})…", info.retry_attempt)))
            } else if info.busy {
                let started = info.run_started_at.unwrap_or_else(format::now_ms);
                Some(Cow::Owned(format!(
                    "Working for {}",
                    format::duration(u64::try_from(format::now_ms() - started).unwrap_or(0))
                )))
            } else {
                None
            }
        });
        self.run_started.set(
            info.filter(|info| info.busy && !info.compacting && info.retry_attempt == 0)
                .map(|info| info.run_started_at.unwrap_or_else(format::now_ms)),
        );
        self.working.set_visible(status.is_some());
        self.working.set_label(status.as_deref().unwrap_or_default());

        while let Some(child) = self.queue.first_child() {
            self.queue.remove(&child);
        }
        let sending = state
            .pending
            .iter()
            .filter(|pending| pending.queued && state.selected.as_deref() == Some(pending.thread.as_str()))
            .map(|pending| pending.text.as_str());
        self.queue.set_visible(!state.queue.is_empty() || sending.clone().next().is_some());
        for queued in &state.queue {
            self.queue.append(&queued_row(&self.app, state, &queued.id, &queued.text, queued.sending, queued.steering));
        }
        for text in sending {
            self.queue.append(&sending_row(text));
        }

        let connected = matches!(state.connection, Some(Connection::Ready)) || state.connection.is_none();
        self.placeholder.set_label(if !connected {
            "Waiting for the Eukhe daemon…"
        } else if busy {
            "Queue a follow-up…"
        } else {
            PLACEHOLDER
        });

        let active_model = state.active_model();
        let active = active_model.as_deref();
        let mut keys: Vec<Choice> = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        if state.selected.is_none() && !state.models.is_empty() {
            keys.push(Choice::Default);
            names.push("Default model");
        }
        let mut models: Vec<_> = state
            .models
            .iter()
            .filter(|model| !state.hidden.iter().any(|key| key.provider == model.provider && key.model == model.id))
            .collect();
        let rank = |model: &local_studio_core::ModelOption| {
            let favorite = state.favorites.iter().any(|key| key.provider == model.provider && key.model == model.id);
            (!favorite, !model.configured)
        };
        models.sort_by(|left, right| {
            rank(left)
                .cmp(&rank(right))
                .then_with(|| left.provider.cmp(&right.provider))
                .then_with(|| left.name.cmp(&right.name))
        });
        for model in models {
            keys.push(Choice::Model(ModelKey { provider: model.provider.clone(), model: model.id.clone() }));
            names.push(if model.name.is_empty() { &model.id } else { &model.name });
        }
        if let Some(active) = active.filter(|active| !keys.iter().any(|key| key.is(Some(active)))) {
            let name = info
                .and_then(|info| info.model.as_ref())
                .and_then(|model| model.name.as_deref())
                .unwrap_or(&active.model);
            keys.push(Choice::Model(active.clone()));
            names.push(name);
        }
        keys.push(Choice::AddProvider);
        names.push("Add Provider…");
        let selected = keys
            .iter()
            .position(|key| key.is(active))
            .and_then(|index| u32::try_from(index).ok())
            .unwrap_or(gtk::INVALID_LIST_POSITION);
        if *self.model_keys.borrow() != keys {
            self.models.splice(0, self.models.n_items(), &names);
            self.model_keys.replace(keys);
        }
        self.model.set_selected(selected);
        self.model.set_visible(true);

        let levels = state.thinking_levels();
        self.thinking.button.set_visible(!levels.is_empty());
        let active = state.active_thinking();
        let current = active
            .filter(|level| levels.iter().any(|known| known.as_str() == *level))
            .or_else(|| levels.first().map(String::as_str));
        let rows: Vec<Row> = levels
            .iter()
            .map(|level| Row::new(level, level_title(level)).checked(current == Some(level.as_str())))
            .collect();
        self.thinking.set_rows(rows);
        self.thinking.set_label(&current.map(level_title).unwrap_or_default());
    }
}

fn picker(model: &gtk::StringList, tooltip: &str) -> gtk::DropDown {
    let dropdown = gtk::DropDown::new(Some(model.clone()), None::<gtk::Expression>);
    dropdown.set_tooltip_text(Some(tooltip));
    dropdown.add_css_class("flat");
    dropdown.set_show_arrow(true);
    dropdown
}

fn thinking_picker(app: &Weak<App>) -> Picker {
    let weak = Weak::clone(app);
    let spec = Spec { tooltip: "Thinking", title: Some("Thinking"), width: 220, ..Spec::default() };
    Picker::new(&spec, move |level| {
        let Some(app) = weak.upgrade() else { return };
        if app.syncing.get() {
            return;
        }
        let level = level.to_string();
        let thread = app.state.borrow().selected.clone();
        match thread {
            Some(thread) => app.core.run(|studio| studio.set_thinking_level(thread, level)),
            None => app.state.borrow_mut().draft_settings.thinking = Some(level),
        }
        app.render(Dirty { composer: true, ..Dirty::default() });
    })
}

fn level_title(level: &str) -> Cow<'static, str> {
    match level {
        "off" => Cow::Borrowed("Thinking off"),
        "xhigh" => Cow::Borrowed("Extra high"),
        other => Cow::Owned(format::capitalize(other)),
    }
}

fn sending_row(text: &str) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("ls-bubble");
    row.add_css_class("queued");
    row.set_halign(gtk::Align::End);
    let icon = icons::styled(icons::TIME, "dim-label");
    row.append(&icon);
    let label = gtk::Label::new(Some(text));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_max_width_chars(60);
    label.set_xalign(0.0);
    row.append(&label);
    let status = gtk::Label::new(Some("Sending"));
    status.add_css_class("ls-meta");
    row.append(&status);
    row.upcast()
}

fn queued_row(app: &Weak<App>, state: &State, id: &str, text: &str, sending: bool, steering: bool) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("ls-bubble");
    row.add_css_class("queued");
    row.set_halign(gtk::Align::End);
    let icon = icons::styled(icons::TIME, "dim-label");
    row.append(&icon);
    let label = gtk::Label::new(Some(text));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_max_width_chars(60);
    label.set_xalign(0.0);
    row.append(&label);
    let status = gtk::Label::new(Some(if sending {
        "Sending"
    } else if steering {
        "Steering"
    } else {
        "Queued"
    }));
    status.add_css_class("ls-meta");
    row.append(&status);
    let thread = state.selected.clone().unwrap_or_default();
    for (icon, tooltip, now) in
        [(icons::UP, "Send Now", true), (icons::CLOSE, "Cancel and Return to the Composer", false)]
    {
        let button = icons::flat(icon, tooltip);
        button.add_css_class("circular");
        let thread = thread.clone();
        let id = id.to_string();
        let text = text.to_string();
        let weak = Weak::clone(app);
        button.connect_clicked(move |_| {
            let Some(app) = weak.upgrade() else { return };
            let (thread, id) = (thread.clone(), id.clone());
            if now {
                app.core.run(|studio| studio.send_queued_now(thread, id));
            } else {
                app.core.run(|studio| studio.remove_queued(thread, id));
                app.composer.set_text(&text);
            }
        });
        row.append(&button);
    }
    row.upcast()
}
