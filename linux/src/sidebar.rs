use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use local_studio_core::{Shelf, ThreadRow, ThreadSearchHit, ThreadStatus};

use crate::actions;
use crate::app::{App, Dirty};
use crate::format;
use crate::icons;
use crate::pulls::{state_label, PullState};
use crate::state::{initials, Page, State};

const SETTLED_PAGE: usize = 8;

#[derive(Clone, PartialEq)]
struct Card {
    row: ThreadRow,
    project: Option<String>,
    selected: bool,
    marked: bool,
    renaming: bool,
    hint: Option<u8>,
    when: String,
    since: Option<i64>,
    computer: Option<String>,
}

#[derive(Clone, PartialEq)]
enum Entry {
    Shelf { shelf: Shelf, label: &'static str, count: usize, collapsed: bool },
    Thread(Box<Card>),
    Hit { hit: ThreadSearchHit, project: Option<String>, query: Rc<str>, selected: bool },
    More { remaining: usize },
    Empty(Cow<'static, str>),
}

impl Entry {
    fn card(&self) -> Option<&Card> {
        if let Self::Thread(card) = self {
            Some(card)
        } else {
            None
        }
    }

    fn drop_shelf(&self) -> Option<Shelf> {
        match self {
            Self::Thread(card) => Some(card.row.shelf),
            Self::Shelf { shelf, .. } => Some(*shelf),
            Self::Hit { .. } | Self::More { .. } | Self::Empty(_) => None,
        }
    }
}

pub struct Sidebar {
    pub header: adw::HeaderBar,
    pub root: gtk::Box,
    toggle: gtk::ToggleButton,
    search: gtk::SearchEntry,
    filter: gtk::MenuButton,
    projects: gtk::ListBox,
    store: gio::ListStore,
    list: gtk::ListView,
    cursor: RefCell<Option<String>>,
    ring: Cell<bool>,
    bulk: gtk::Box,
    bulk_label: gtk::Label,
    bulk_unpin: gtk::Button,
    entries: RefCell<Vec<Entry>>,
    collapsed: RefCell<Vec<Shelf>>,
    show_all_settled: Cell<bool>,
    footer: Vec<(Page, gtk::Button)>,
    update: gtk::Button,
    hits: RefCell<Option<(String, Vec<ThreadSearchHit>)>>,
    marked: RefCell<Vec<String>>,
    anchor: RefCell<Option<String>>,
    renaming: RefCell<Option<String>>,
    hints: Cell<bool>,
    pressed: Cell<Press>,
    clicked: RefCell<Option<String>>,
}

impl Sidebar {
    #[expect(clippy::too_many_lines, reason = "one sidebar layout built in place")]
    pub fn new(app: Weak<App>) -> Self {
        let header = adw::HeaderBar::new();
        header.set_show_end_title_buttons(false);
        let toggle = gtk::ToggleButton::builder().icon_name(icons::SIDEBAR).active(true).build();
        icons::describe(&toggle, "Toggle Sidebar (Ctrl+B)");
        let new_thread = icons::button(icons::ADD, "New Thread (Ctrl+N)");
        new_thread.set_action_name(Some("win.new-thread"));
        header.pack_start(&toggle);
        header.pack_start(&new_thread);
        crate::flows::new_thread_in_on_shift(&app, &new_thread);
        let brand = gtk::Label::new(Some("Local Studio"));
        brand.add_css_class("ls-brand");
        header.set_title_widget(Some(&brand));

        let search = gtk::SearchEntry::builder().placeholder_text("Search").search_delay(0).hexpand(true).build();
        search.add_css_class("ls-search");
        let projects = gtk::ListBox::new();
        projects.set_selection_mode(gtk::SelectionMode::None);
        projects.add_css_class("navigation-sidebar");
        let popover = gtk::Popover::new();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(360)
            .min_content_width(240)
            .child(&projects)
            .build();
        popover.set_child(Some(&scroller));
        let filter = gtk::MenuButton::builder().icon_name(icons::FOLDER).popover(&popover).build();
        let weak = Weak::clone(&app);
        filter.set_create_popup_func(move |_| {
            if let Some(app) = weak.upgrade() {
                app.sidebar.render_projects(&app.state.borrow());
            }
        });
        icons::describe(&filter, "Filter by Project");
        filter.add_css_class("flat");
        let add_menu = gio::Menu::new();
        add_menu.append(Some("Add Folder…"), Some("win.add-project"));
        add_menu.append(Some("Clone Repository…"), Some("win.clone-project"));
        let add = gtk::MenuButton::builder().icon_name(icons::FOLDER_NEW).menu_model(&add_menu).build();
        icons::describe(&add, "Add Project");
        add.add_css_class("flat");
        let search_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        search_row.set_margin_start(8);
        search_row.set_margin_end(8);
        search_row.set_margin_bottom(6);
        search_row.append(&search);
        search_row.append(&filter);
        search_row.append(&add);

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        let weak = Weak::clone(&app);
        factory.connect_setup(move |_, object| {
            let Some(item) = object.downcast_ref::<gtk::ListItem>() else { return };
            let holder = adw::Bin::new();
            install_row_controllers(&weak, item, &holder);
            item.set_child(Some(&holder));
            item.set_focusable(false);
        });
        let weak = Weak::clone(&app);
        factory.connect_bind(move |_, object| {
            let Some(item) = object.downcast_ref::<gtk::ListItem>() else { return };
            let Some(holder) = item.child().and_downcast::<adw::Bin>() else { return };
            let widget = with_entry(item, |entry| {
                item.set_activatable(!matches!(entry, Entry::Empty(_)));
                let widget = entry_widget(&weak, entry);
                if weak.upgrade().is_some_and(|app| app.sidebar.ringed(entry)) {
                    widget.add_css_class("ls-focus-ring");
                }
                widget
            });
            if let Some(widget) = widget {
                holder.set_child(Some(&widget));
            }
        });
        let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory));
        list.add_css_class("ls-list");
        list.set_focusable(true);
        install_list_keys(&app, &list, &search);
        let presses = gtk::GestureClick::builder().button(1).propagation_phase(gtk::PropagationPhase::Capture).build();
        let weak = Weak::clone(&app);
        presses.connect_pressed(move |gesture, _, x, y| {
            let (Some(app), Some(list)) = (weak.upgrade(), gesture.widget()) else { return };
            let press = Press { at: gesture.current_event_time(), x, y };
            let before = app.sidebar.pressed.replace(press);
            let Some(thread) = app.sidebar.clicked.take() else { return };
            if press.doubles(before, &list.settings()) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                rename(&app, &thread);
            }
        });
        list.add_controller(presses);
        let weak = Weak::clone(&app);
        list.connect_activate(move |list, position| {
            let Some(app) = weak.upgrade() else { return };
            let entry = list
                .model()
                .and_then(|model| model.item(position))
                .and_downcast::<glib::BoxedAnyObject>()
                .map(|object| object.borrow::<Entry>().clone());
            if let Some(entry) = entry {
                activate(&app, &entry, gdk::ModifierType::empty());
            }
        });
        let scroller =
            gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&list).build();

        let bulk = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        bulk.add_css_class("ls-bulk");
        bulk.set_visible(false);
        let bulk_label = gtk::Label::new(None);
        bulk_label.set_hexpand(true);
        bulk_label.set_xalign(0.0);
        bulk_label.add_css_class("ls-meta");
        bulk.append(&bulk_label);
        let bulk_button = |icon: &str, tooltip: &str, action: &str| {
            let button = icons::flat(icon, tooltip);
            button.set_action_name(Some(&format!("win.{action}")));
            button
        };
        bulk.append(&bulk_button(icons::UNREAD, "Mark Unread", "bulk-unread"));
        let bulk_unpin = bulk_button(icons::PIN, "Unpin", "bulk-unpin");
        bulk.append(&bulk_unpin);
        for (icon, tooltip, action) in [
            (icons::DONE, "Settle", "bulk-settle"),
            (icons::ARCHIVE, "Archive", "bulk-archive"),
            (icons::DELETE, "Delete", "bulk-delete"),
            (icons::CLOSE, "Clear Selection (Esc)", "bulk-clear"),
        ] {
            bulk.append(&bulk_button(icon, tooltip, action));
        }

        let footer_box = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        footer_box.add_css_class("ls-footer");
        let settings = icons::flat(icons::SETTINGS, "Settings (Ctrl+,)");
        settings.set_action_name(Some("win.settings"));
        footer_box.append(&settings);
        let mut footer = Vec::new();
        for (page, icon, tooltip) in [
            (Page::Usage, icons::USAGE, "Usage (Ctrl+U)"),
            (Page::PullRequests, icons::PULL_REQUESTS, "Pull Requests"),
            (Page::Local, icons::SERVER, "Local"),
        ] {
            let button = icons::flat(icon, tooltip);
            crate::providers::clicked(&button, &app, move |app| {
                let current = app.state.borrow().page;
                app.open_page(if current == page { Page::Thread } else { page });
            });
            footer_box.append(&button);
            footer.push((page, button));
        }
        let update = gtk::Button::builder().hexpand(true).halign(gtk::Align::End).visible(false).build();
        update.add_css_class("suggested-action");
        footer_box.append(&update);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&search_row);
        root.append(&scroller);
        root.append(&bulk);
        root.append(&footer_box);

        let weak = Weak::clone(&app);
        search.connect_search_changed(move |entry| {
            let Some(app) = weak.upgrade() else { return };
            let query = entry.text().trim().to_string();
            app.state.borrow_mut().search.clone_from(&query);
            if !query.is_empty() {
                let request = app.core.request();
                app.core.run(|studio| studio.search_threads(request, query, 50));
            }
            app.render(Dirty { sidebar: true, ..Dirty::default() });
        });
        let weak = app;
        projects.connect_row_activated(move |_, row| {
            let Some(app) = weak.upgrade() else { return };
            let project = row.widget_name().to_string();
            app.sidebar.filter.popdown();
            if project == "add" {
                app.add_project();
                return;
            }
            app.state.borrow_mut().filter = Some(project).filter(|project| !project.is_empty());
            app.render(Dirty { sidebar: true, ..Dirty::default() });
        });

        Self {
            header,
            root,
            toggle,
            search,
            filter,
            projects,
            store,
            list,
            cursor: RefCell::new(None),
            ring: Cell::new(false),
            bulk,
            bulk_label,
            bulk_unpin,
            entries: RefCell::new(Vec::new()),
            collapsed: RefCell::new(Vec::new()),
            show_all_settled: Cell::new(false),
            footer,
            update,
            hits: RefCell::new(None),
            marked: RefCell::new(Vec::new()),
            anchor: RefCell::new(None),
            renaming: RefCell::new(None),
            hints: Cell::new(false),
            pressed: Cell::new(Press::default()),
            clicked: RefCell::new(None),
        }
    }

    pub fn bind_split(&self, split: &adw::OverlaySplitView) {
        split.bind_property("show-sidebar", &self.toggle, "active").bidirectional().sync_create().build();
    }

    pub fn focus_search(&self) {
        self.search.grab_focus();
    }

    pub fn type_search(&self, input: char) {
        let mut text = String::from(self.search.text());
        text.push(input);
        self.search.set_text(&text);
        self.search.grab_focus();
        self.search.set_position(-1);
    }

    pub fn focus_list(&self, app: &App) {
        let pick = self.with_order(|order| {
            let keep = self.cursor.borrow().as_deref().is_some_and(|cursor| order.contains(&cursor));
            (!keep).then(|| {
                let state = app.state.borrow();
                let selected = state.selected.as_deref().filter(|selected| order.contains(selected));
                selected.or_else(|| order.first().copied()).map(str::to_owned)
            })
        });
        if let Some(next) = pick {
            self.set_cursor(next);
        }
        self.set_ring(true);
        gtk::prelude::RootExt::set_focus(&app.window, Some(&self.list));
        self.scroll_to_cursor();
    }

    pub fn set_ring(&self, on: bool) {
        if self.ring.replace(on) != on {
            self.refresh_row(self.cursor.borrow().as_deref());
        }
    }

    pub fn cursor_thread(&self) -> Option<String> {
        self.cursor.borrow().clone()
    }

    pub fn move_cursor(&self, offset: isize) {
        let next = self.with_order(|order| {
            let last = order.len().checked_sub(1)?;
            let index =
                self.cursor.borrow().as_deref().and_then(|cursor| order.iter().position(|known| *known == cursor));
            let next =
                index.map_or(if offset > 0 { 0 } else { last }, |index| index.saturating_add_signed(offset).min(last));
            Some(order.get(next).map(|id| (*id).to_owned()))
        });
        if let Some(next) = next {
            self.set_cursor(next);
        }
    }

    pub fn cursor_edge(&self, top: bool) {
        let target = self.with_order(|order| if top { order.first() } else { order.last() }.map(|id| (*id).to_owned()));
        self.set_cursor(target);
    }

    fn ringed(&self, entry: &Entry) -> bool {
        self.ring.get() && entry_thread(entry).is_some_and(|id| self.cursor.borrow().as_deref() == Some(id))
    }

    fn with_order<R>(&self, read: impl FnOnce(&[&str]) -> R) -> R {
        let Ok(entries) = self.entries.try_borrow() else { return read(&[]) };
        let order: Vec<&str> = entries.iter().filter_map(entry_thread).collect();
        read(&order)
    }

    fn set_cursor(&self, next: Option<String>) {
        let previous = self.cursor.replace(next);
        let cursor = self.cursor.borrow();
        if previous != *cursor {
            self.refresh_row(previous.as_deref());
            self.refresh_row(cursor.as_deref());
        }
        drop(cursor);
        self.scroll_to_cursor();
    }

    fn find<R>(&self, thread: Option<&str>, read: impl FnOnce(&Entry) -> R) -> Option<(u32, R)> {
        let thread = thread?;
        let entries = self.entries.try_borrow().ok()?;
        (0..)
            .zip(entries.iter())
            .find(|(_, entry)| entry_thread(entry) == Some(thread))
            .map(|(position, entry)| (position, read(entry)))
    }

    fn refresh_row(&self, thread: Option<&str>) {
        if let Some((position, entry)) = self.find(thread, Entry::clone) {
            self.store.splice(position, 1, &[glib::BoxedAnyObject::new(entry)]);
        }
    }

    fn scroll_to_cursor(&self) {
        if let Some((position, ())) = self.find(self.cursor.borrow().as_deref(), |_| ()) {
            self.list.scroll_to(position, gtk::ListScrollFlags::NONE, None);
        }
    }

    pub fn search_loaded(&self, hits: Vec<ThreadSearchHit>) {
        self.hits.replace(Some((folded(self.search.text().trim()), hits)));
    }

    pub fn search_text(&self, query: &str) {
        self.search.set_text(query);
    }

    pub fn hit_count(&self) -> usize {
        self.hits.borrow().as_ref().map_or(0, |(_, hits)| hits.len())
    }

    pub fn marked(&self) -> Vec<String> {
        self.marked.borrow().clone()
    }

    pub fn clear_marks(&self) -> bool {
        let had = !self.marked.borrow().is_empty();
        self.marked.borrow_mut().clear();
        had
    }

    pub fn set_hints(&self, on: bool) -> bool {
        self.hints.replace(on) != on
    }

    pub fn start_rename(&self, thread: &str) {
        self.renaming.replace(Some(thread.to_string()));
    }

    pub fn finish_rename(&self) -> Option<String> {
        self.renaming.take()
    }

    pub fn thread_at(&self, index: usize) -> Option<String> {
        self.entries.borrow().iter().filter_map(entry_thread).nth(index).map(str::to_owned)
    }

    pub fn visible_threads(&self) -> Vec<String> {
        self.entries.borrow().iter().filter_map(Entry::card).map(|card| card.row.id.clone()).collect()
    }

    pub fn reset(&self) {
        self.marked.borrow_mut().clear();
        self.renaming.replace(None);
        self.hints.set(false);
        self.cursor.replace(None);
        self.ring.set(false);
        self.hits.replace(None);
        self.search.set_text("");
    }

    pub fn set_fixture_marks(&self, marked: &[&str]) {
        self.marked.replace(marked.iter().map(ToString::to_string).collect());
    }

    pub fn set_fixture_search(&self, query: &str, hits: Vec<ThreadSearchHit>) {
        self.search.set_text(query);
        self.hits.replace(Some((folded(query), hits)));
    }

    pub fn render(&self, state: &State) {
        let entries = self.entries_for(state);
        let mut current = self.entries.borrow_mut();
        let edited = edited_row(&current).zip(edited_row(&entries)).filter(|((_, old), (_, new))| old == new);
        if let Some(((old, _), (new, _))) = edited {
            self.replace_rows(old + 1, tail(&current, old + 1), tail(&entries, new + 1));
            self.replace_rows(0, current.get(..old).unwrap_or_default(), entries.get(..new).unwrap_or_default());
        } else {
            self.replace_rows(0, &current, &entries);
        }
        *current = entries;
        drop(current);
        for (page, button) in &self.footer {
            crate::dashboard_parts::mark(button, "active", state.page == *page);
        }
        let offered = state.app_update.as_ref().filter(|update| crate::updates::shown_in_sidebar(update));
        self.update.set_visible(offered.is_some());
        if let Some(offered) = offered {
            crate::updates::render(&self.update, offered);
        }
        self.filter.set_icon_name(if state.filter.is_some() { icons::FOLDER_OPEN } else { icons::FOLDER });
        let marked = self.marked.borrow();
        self.bulk.set_visible(!marked.is_empty());
        self.bulk_label.set_label(&format!("{} selected", marked.len()));
        self.bulk_unpin.set_visible(marked.iter().any(|id| state.row(id).is_some_and(|row| row.pinned)));
    }

    fn replace_rows(&self, start: usize, old: &[Entry], new: &[Entry]) {
        let prefix = old.iter().zip(new).take_while(|(old, new)| old == new).count();
        let (old, new) = (tail(old, prefix), tail(new, prefix));
        let suffix = old.iter().rev().zip(new.iter().rev()).take_while(|(old, new)| old == new).count();
        let removed = old.len() - suffix;
        let added: Vec<glib::BoxedAnyObject> =
            new.iter().take(new.len() - suffix).map(|entry| glib::BoxedAnyObject::new(entry.clone())).collect();
        if removed > 0 || !added.is_empty() {
            self.store.splice(
                u32::try_from(start + prefix).unwrap_or(u32::MAX),
                u32::try_from(removed).unwrap_or(u32::MAX),
                &added,
            );
        }
    }

    fn entries_for(&self, state: &State) -> Vec<Entry> {
        let now = format::now_ms();
        let query: Rc<str> = folded(state.search.trim()).into();
        let selected = |id: &str| state.page == Page::Thread && state.selected.as_deref() == Some(id);
        let listed = |project: Option<&str>| state.filter.is_none() || project == state.filter.as_deref();
        if let Some((_, hits)) =
            self.hits.borrow().as_ref().filter(|(searched, _)| !query.is_empty() && **searched == *query)
        {
            let mut entries: Vec<Entry> = hits
                .iter()
                .filter(|hit| listed(hit.project.as_deref()))
                .map(|hit| Entry::Hit {
                    hit: hit.clone(),
                    project: state.project_name(hit.project.as_deref()).map(Cow::into_owned),
                    query: Rc::clone(&query),
                    selected: selected(&hit.thread),
                })
                .collect();
            if entries.is_empty() {
                entries.push(Entry::Empty(Cow::Borrowed("No threads found")));
            }
            return entries;
        }
        let collapsed = self.collapsed.borrow();
        let marked = self.marked.borrow();
        let renaming = self.renaming.borrow();
        let visible: Vec<&ThreadRow> = state
            .threads
            .iter()
            .filter(|row| listed(row.project.as_deref()))
            .filter(|row| query.is_empty() || folded(&row.title).contains(&*query))
            .collect();
        if visible.is_empty() {
            let text = if state.projects.is_empty() {
                Cow::Borrowed("No projects yet")
            } else if !query.is_empty() {
                Cow::Borrowed("No threads found")
            } else if let Some(name) = state.project_name(state.filter.as_deref()) {
                Cow::Owned(format!("No threads in {name} yet"))
            } else {
                Cow::Borrowed("No threads yet")
            };
            return vec![Entry::Empty(text)];
        }
        let mut entries = Vec::new();
        let mut hint = 0_u8;
        for (shelf, label) in [
            (Shelf::Pinned, ""),
            (Shelf::Active, ""),
            (Shelf::Working, "Working"),
            (Shelf::Snoozed, "Snoozed"),
            (Shelf::Settled, "Settled"),
        ] {
            let rows: Vec<&&ThreadRow> = visible.iter().filter(|row| row.shelf == shelf).collect();
            if rows.is_empty() {
                continue;
            }
            let is_collapsed = collapsed.contains(&shelf);
            if !label.is_empty() {
                entries.push(Entry::Shelf { shelf, label, count: rows.len(), collapsed: is_collapsed });
            }
            if is_collapsed {
                continue;
            }
            let limit = if shelf == Shelf::Settled && !self.show_all_settled.get() && query.is_empty() {
                SETTLED_PAGE
            } else {
                usize::MAX
            };
            for row in rows.iter().take(limit) {
                let when = if row.shelf == Shelf::Snoozed {
                    row.snoozed_until.map(|until| format::countdown(until, now).to_string()).unwrap_or_default()
                } else {
                    format::relative(row.status_since.unwrap_or(row.updated_at).max(row.updated_at), now)
                };
                hint += 1;
                entries.push(Entry::Thread(Box::new(Card {
                    row: (**row).clone(),
                    project: state.project_name(row.project.as_deref()).map(Cow::into_owned),
                    selected: selected(&row.id),
                    marked: marked.contains(&row.id),
                    renaming: renaming.as_deref() == Some(row.id.as_str()),
                    hint: (self.hints.get() && hint <= 9).then_some(hint),
                    when,
                    since: (row.status == ThreadStatus::Working)
                        .then(|| state.run_start(&row.id, row.status_since))
                        .flatten(),
                    computer: state.computer.get(&row.id).map(|driving| driving.label.clone()),
                })));
            }
            if rows.len() > limit {
                entries.push(Entry::More { remaining: rows.len() - limit });
            }
        }
        entries
    }

    pub fn refresh_projects(&self, state: &State) {
        if self.projects.is_mapped() {
            self.render_projects(state);
        }
    }

    fn render_projects(&self, state: &State) {
        self.projects.remove_all();
        let filter = state.filter.as_deref().unwrap_or_default();
        let new_row = |id: &str, name: &str| {
            let row = adw::ActionRow::builder().title(format::escape(name)).activatable(true).build();
            row.set_widget_name(id);
            row
        };
        let append = |row: &adw::ActionRow, id: &str| {
            if filter == id {
                row.add_suffix(&icons::image(icons::DONE));
            }
            self.projects.append(row);
        };
        let all = new_row("", "All projects");
        all.add_prefix(&icons::image(icons::ALL));
        append(&all, "");
        for project in &state.projects {
            let (id, name) = (project.id.as_str(), project.name.as_str());
            let row = new_row(id, name);
            row.set_subtitle(&format::escape(&project.path));
            row.set_subtitle_lines(1);
            let tile = gtk::Label::new(Some(&initials(name)));
            tile.add_css_class("ls-tile");
            tile.set_valign(gtk::Align::Center);
            row.add_prefix(&tile);
            let menu = gio::Menu::new();
            for (label, action) in [
                ("New Thread", "win.project-new-thread"),
                ("Remove Project", "win.project-remove"),
                ("Project Settings…", "win.project-settings"),
            ] {
                let item = gio::MenuItem::new(Some(label), None);
                item.set_action_and_target_value(Some(action), Some(&id.to_variant()));
                menu.append_item(&item);
            }
            let more = gtk::MenuButton::builder().icon_name(icons::MORE).menu_model(&menu).build();
            icons::describe(&more, &format!("{name} Actions"));
            more.add_css_class("flat");
            more.set_valign(gtk::Align::Center);
            row.add_suffix(&more);
            append(&row, id);
        }
        let add = adw::ActionRow::builder().title("Add Project…").activatable(true).build();
        add.set_widget_name("add");
        add.add_prefix(&icons::image(icons::FOLDER_NEW));
        self.projects.append(&add);
    }
}

fn install_row_controllers(app: &Weak<App>, item: &gtk::ListItem, holder: &adw::Bin) {
    let menu = gtk::GestureClick::builder().button(3).build();
    let (weak, item_ref, holder_ref) = (Weak::clone(app), item.downgrade(), holder.downgrade());
    menu.connect_pressed(move |_, _, x, y| {
        let (Some(app), Some(item), Some(holder)) = (weak.upgrade(), item_ref.upgrade(), holder_ref.upgrade()) else {
            return;
        };
        let Some(id) = with_entry(&item, |entry| entry_thread(entry).map(str::to_owned)).flatten() else { return };
        let bulk = {
            let marked = app.sidebar.marked.borrow();
            marked.len() > 1 && marked.contains(&id)
        };
        let menu = if bulk { crate::commands::bulk_menu() } else { actions::thread_menu(&app.state.borrow(), &id) };
        actions::popup_menu(&holder, &menu, x, y);
    });
    holder.add_controller(menu);
    let click = gtk::GestureClick::builder().button(1).build();
    let (weak, item_ref) = (Weak::clone(app), item.downgrade());
    click.connect_released(move |gesture, _, _, _| {
        let (Some(app), Some(item)) = (weak.upgrade(), item_ref.upgrade()) else { return };
        let Some(entry) = entry_of(&item) else { return };
        if entry.card().is_some_and(|card| card.renaming) {
            return;
        }
        app.sidebar.clicked.replace(entry.card().map(|card| card.row.id.clone()));
        activate(&app, &entry, gesture.current_event_state());
    });
    holder.add_controller(click);
    install_row_dnd(app, item, holder);
}

fn install_row_dnd(app: &Weak<App>, item: &gtk::ListItem, holder: &adw::Bin) {
    let drag = gtk::DragSource::new();
    drag.set_actions(gdk::DragAction::MOVE);
    let item_ref = item.downgrade();
    drag.connect_prepare(move |_, _, _| {
        let item = item_ref.upgrade()?;
        with_entry(&item, |entry| entry.card().filter(|card| !card.renaming).map(|card| card.row.id.to_value()))
            .flatten()
            .map(|id| gdk::ContentProvider::for_value(&id))
    });
    holder.add_controller(drag);
    let drop = gtk::DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
    let item_ref = item.downgrade();
    let badge_holder = holder.downgrade();
    drop.connect_enter(move |_, _, _| {
        let (Some(item), Some(holder)) = (item_ref.upgrade(), badge_holder.upgrade()) else {
            return gdk::DragAction::empty();
        };
        let verb = with_entry(&item, Entry::drop_shelf).flatten().map(drop_verb);
        verb.map_or(gdk::DragAction::empty(), |verb| {
            holder.set_tooltip_text(Some(verb));
            holder.add_css_class("ls-drop-target");
            gdk::DragAction::MOVE
        })
    });
    let badge_holder = holder.downgrade();
    drop.connect_leave(move |_| clear_drop_badge(&badge_holder));
    let (weak, item_ref, badge_holder) = (Weak::clone(app), item.downgrade(), holder.downgrade());
    drop.connect_drop(move |_, value, _, _| {
        clear_drop_badge(&badge_holder);
        let (Some(app), Some(item), Ok(dragged)) = (weak.upgrade(), item_ref.upgrade(), value.get::<String>()) else {
            return false;
        };
        let source = app.state.borrow().row(&dragged).map(|row| row.shelf);
        let Some(source) = source else { return false };
        let Some(entry) = entry_of(&item) else { return false };
        let Some(to) = entry.drop_shelf() else { return false };
        let card = entry.card();
        if card.is_some_and(|card| card.row.id == dragged) {
            return false;
        }
        if let Some(card) = card.filter(|card| card.row.pinned && source == Shelf::Pinned) {
            crate::commands::move_pinned(&app, &dragged, &card.row.id);
        } else {
            move_to_shelf(&app, &dragged, source, to);
        }
        true
    });
    holder.add_controller(drop);
}

fn clear_drop_badge(holder: &glib::WeakRef<adw::Bin>) {
    if let Some(holder) = holder.upgrade() {
        holder.remove_css_class("ls-drop-target");
        holder.set_tooltip_text(None);
    }
}

fn drop_verb(shelf: Shelf) -> &'static str {
    match shelf {
        Shelf::Pinned => "Pin",
        Shelf::Snoozed => "Snooze for a day",
        Shelf::Settled => "Settle",
        _ => "Move to Active",
    }
}

fn move_to_shelf(app: &Rc<App>, thread: &str, from: Shelf, to: Shelf) {
    if from == to {
        return;
    }
    let thread = thread.to_string();
    app.core.run(|studio| {
        shelve(studio, thread.clone(), from, false);
        shelve(studio, thread, to, true);
    });
}

fn shelve(studio: &local_studio_core::Studio, thread: String, shelf: Shelf, on: bool) {
    match shelf {
        Shelf::Pinned => studio.set_pinned(thread, on),
        Shelf::Settled => studio.set_settled(thread, on),
        Shelf::Snoozed => studio.snooze(thread, on.then(|| crate::format::now_ms() + 24 * 60 * 60 * 1000)),
        Shelf::Active | Shelf::Working => {}
    }
}

#[derive(Clone, Copy, Default)]
struct Press {
    at: u32,
    x: f64,
    y: f64,
}

impl Press {
    fn doubles(self, before: Self, settings: &gtk::Settings) -> bool {
        let distance = f64::from(settings.gtk_double_click_distance());
        i64::from(self.at.wrapping_sub(before.at)) <= i64::from(settings.gtk_double_click_time())
            && (self.x - before.x).abs() <= distance
            && (self.y - before.y).abs() <= distance
    }
}

fn rename(app: &Rc<App>, thread: &str) {
    app.sidebar.start_rename(thread);
    app.render(Dirty { sidebar: true, ..Dirty::default() });
}

fn activate(app: &Rc<App>, entry: &Entry, modifiers: gdk::ModifierType) {
    match entry {
        Entry::Thread(card) => {
            let id = card.row.id.clone();
            if modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
                {
                    let mut marked = app.sidebar.marked.borrow_mut();
                    if marked.is_empty() {
                        let state = app.state.borrow();
                        marked.extend(state.selected.as_deref().filter(|selected| *selected != id).map(str::to_owned));
                    }
                    toggle_member(&mut marked, &id);
                }
                app.sidebar.anchor.replace(Some(id));
                app.render(Dirty { sidebar: true, ..Dirty::default() });
                return;
            }
            if modifiers.contains(gdk::ModifierType::SHIFT_MASK) {
                let order = app.sidebar.visible_threads();
                let from = {
                    let anchor = app.sidebar.anchor.borrow();
                    let state = app.state.borrow();
                    anchor
                        .as_deref()
                        .or(state.selected.as_deref())
                        .and_then(|anchor| order.iter().position(|known| known == anchor))
                };
                let (Some(from), Some(to)) = (from, order.iter().position(|known| *known == id)) else {
                    return;
                };
                let (low, high) = (from.min(to), from.max(to));
                app.sidebar.marked.replace(order.into_iter().skip(low).take(high - low + 1).collect());
                app.render(Dirty { sidebar: true, ..Dirty::default() });
                return;
            }
            app.sidebar.clear_marks();
            app.sidebar.anchor.replace(Some(id.clone()));
            app.select_thread(Some(id));
            app.render(Dirty { sidebar: true, ..Dirty::default() });
        }
        Entry::Hit { hit, .. } => app.select_thread(Some(hit.thread.clone())),
        Entry::Shelf { shelf, .. } => {
            toggle_member(&mut app.sidebar.collapsed.borrow_mut(), shelf);
            app.render(Dirty { sidebar: true, ..Dirty::default() });
        }
        Entry::More { .. } => {
            app.sidebar.show_all_settled.set(true);
            app.render(Dirty { sidebar: true, ..Dirty::default() });
        }
        Entry::Empty(_) => {}
    }
}

fn toggle_member<T: PartialEq + Clone>(list: &mut Vec<T>, value: &T) {
    if let Some(index) = list.iter().position(|known| known == value) {
        list.remove(index);
    } else {
        list.push(value.clone());
    }
}

fn entry_of(item: &gtk::ListItem) -> Option<Entry> {
    with_entry(item, Entry::clone)
}

fn with_entry<R>(item: &gtk::ListItem, read: impl FnOnce(&Entry) -> R) -> Option<R> {
    let object = item.item().and_downcast::<glib::BoxedAnyObject>()?;
    let entry = object.borrow::<Entry>();
    Some(read(&entry))
}

fn tail(entries: &[Entry], start: usize) -> &[Entry] {
    entries.get(start..).unwrap_or_default()
}

fn edited_row(entries: &[Entry]) -> Option<(usize, &str)> {
    entries
        .iter()
        .enumerate()
        .find_map(|(index, entry)| entry.card().filter(|card| card.renaming).map(|card| (index, card.row.id.as_str())))
}

fn entry_thread(entry: &Entry) -> Option<&str> {
    match entry {
        Entry::Thread(card) => Some(card.row.id.as_str()),
        Entry::Hit { hit, .. } => Some(hit.thread.as_str()),
        _ => None,
    }
}

fn install_list_keys(app: &Weak<App>, list: &gtk::ListView, search: &gtk::SearchEntry) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (weak, watched) = (Weak::clone(app), list.downgrade());
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let (Some(app), Some(_)) = (weak.upgrade(), watched.upgrade().filter(WidgetExt::is_focus)) else {
            return glib::Propagation::Proceed;
        };
        crate::keyboard::nav(key, modifiers)
            .map_or(glib::Propagation::Proceed, |nav| crate::keyboard::sidebar_key(&app, nav))
    });
    list.add_controller(keys);
    let focus = gtk::EventControllerFocus::new();
    let weak = Weak::clone(app);
    focus.connect_leave(move |_| {
        if let Some(app) = weak.upgrade() {
            app.sidebar.set_ring(false);
        }
    });
    list.add_controller(focus);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (weak, field) = (Weak::clone(app), search.downgrade());
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let (Some(app), Some(field)) = (weak.upgrade(), field.upgrade()) else { return glib::Propagation::Proceed };
        if !crate::keyboard::plain(modifiers) {
            return glib::Propagation::Proceed;
        }
        crate::keyboard::search_key(&app, key, field.text().is_empty())
    });
    search.add_controller(keys);
}

fn entry_widget(app: &Weak<App>, entry: &Entry) -> gtk::Widget {
    match entry {
        Entry::Shelf { label, count, collapsed, .. } => {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.add_css_class("ls-shelf");
            let text = gtk::Label::new(Some(&format!("{label} ({count})")));
            text.set_xalign(0.0);
            text.set_hexpand(true);
            row.append(&text);
            row.append(&icons::image(if *collapsed { icons::COLLAPSED } else { icons::EXPANDED }));
            row.upcast()
        }
        Entry::More { remaining } => {
            let label = gtk::Label::new(Some(&format!("Show {remaining} more")));
            label.add_css_class("ls-meta");
            label.set_xalign(0.0);
            label.set_margin_start(16);
            label.set_margin_top(4);
            label.set_margin_bottom(4);
            label.upcast()
        }
        Entry::Empty(text) => {
            let label = gtk::Label::new(Some(text));
            label.add_css_class("dim-label");
            label.set_margin_top(24);
            label.upcast()
        }
        Entry::Hit { hit, project, query, selected } => hit_widget(hit, project.as_deref(), query, *selected),
        Entry::Thread(card) => thread_widget(app, card),
    }
}

fn hit_widget(hit: &ThreadSearchHit, project: Option<&str>, query: &str, selected: bool) -> gtk::Widget {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 2);
    card.add_css_class("ls-thread");
    if selected {
        card.add_css_class("selected");
    }
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let badge = gtk::Label::new(Some(&initials(project.unwrap_or("·"))));
    badge.add_css_class("ls-tile");
    top.append(&badge);
    let title = gtk::Label::new(None);
    title.set_markup(&highlight(&hit.title, query));
    title.add_css_class("title");
    title.set_xalign(0.0);
    title.set_hexpand(true);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    top.append(&title);
    card.append(&top);
    if !hit.snippet.is_empty() {
        let snippet = gtk::Label::new(None);
        snippet.set_markup(&highlight(&hit.snippet, query));
        snippet.add_css_class("ls-meta");
        snippet.set_xalign(0.0);
        snippet.set_wrap(true);
        snippet.set_lines(2);
        snippet.set_ellipsize(gtk::pango::EllipsizeMode::End);
        card.append(&snippet);
    }
    card.upcast()
}

#[expect(clippy::disallowed_methods, reason = "folds case for a search match")]
fn folded(text: &str) -> String {
    text.to_lowercase()
}

fn highlight(text: &str, query: &str) -> String {
    let lower = folded(text);
    if lower.len() != text.len() {
        return format::escape(text);
    }
    let mut out = String::new();
    let mut rest = text;
    let mut lower_rest = lower.as_str();
    while let Some(start) = lower_rest.find(query) {
        let end = start + query.len();
        let (Some(before), Some(found), Some(after), Some(lower_after)) =
            (rest.get(..start), rest.get(start..end), rest.get(end..), lower_rest.get(end..))
        else {
            break;
        };
        out.push_str(&format::escape(before));
        out.push_str("<b>");
        out.push_str(&format::escape(found));
        out.push_str("</b>");
        rest = after;
        lower_rest = lower_after;
    }
    out.push_str(&format::escape(rest));
    out
}

#[expect(clippy::too_many_lines, reason = "one thread row built in place")]
fn thread_widget(app: &Weak<App>, card: &Card) -> gtk::Widget {
    let row = &card.row;
    let project = card.project.as_deref();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 3);
    column.add_css_class("ls-thread");
    let flags = [(card.selected, "selected"), (card.marked, "marked"), (row.unread, "unread")];
    for class in flags.into_iter().filter_map(|(on, class)| on.then_some(class)) {
        column.add_css_class(class);
    }
    let title: gtk::Widget = if card.renaming {
        rename_entry(app, row)
    } else {
        let title = gtk::Label::new(Some(&row.title));
        title.add_css_class("title");
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_hexpand(true);
        title.upcast()
    };
    let hint = card.hint.map(|hint| {
        let label = gtk::Label::new(Some(&format!("Ctrl+{hint}")));
        label.add_css_class("ls-pill");
        label.add_css_class("ls-hint");
        label
    });
    if matches!(row.shelf, Shelf::Snoozed | Shelf::Settled) {
        column.add_css_class("slim");
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let badge = gtk::Label::new(Some(&initials(project.unwrap_or("·"))));
        badge.add_css_class("ls-tile");
        badge.set_opacity(0.5);
        line.append(&badge);
        line.append(&title);
        if let Some(hint) = &hint {
            line.append(hint);
        } else if row.status == ThreadStatus::Woke {
            let woke = gtk::Label::new(Some("Woke"));
            woke.add_css_class("ls-pill");
            woke.add_css_class("status-woke");
            line.append(&woke);
        } else {
            let stamp = gtk::Label::new(Some(&card.when));
            stamp.add_css_class("ls-meta");
            line.append(&stamp);
        }
        column.append(&line);
        return column.upcast();
    }
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let badge = gtk::Label::new(Some(&initials(project.unwrap_or("·"))));
    badge.add_css_class("ls-tile");
    top.append(&badge);
    let project_label = gtk::Label::new(Some(project.unwrap_or("No project")));
    project_label.add_css_class("ls-meta");
    project_label.set_xalign(0.0);
    project_label.set_hexpand(true);
    project_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    top.append(&project_label);
    if row.pinned {
        top.append(&icons::image(icons::PIN));
    }
    if let Some(group) = &row.fan_out {
        let marker = icons::image(icons::SPLIT);
        marker.set_tooltip_text(Some(&format!("Part of a model comparison ({group})")));
        top.append(&marker);
    }
    if let Some(using) = &card.computer {
        let marker = icons::styled(icons::COMPUTER, "status-working");
        icons::describe(&marker, using);
        marker.set_tooltip_text(Some(using));
        top.append(&marker);
    }
    if row.live_agents > 0 {
        let agents = gtk::Label::new(Some(&format!("{} agents", row.live_agents)));
        agents.add_css_class("ls-meta");
        agents.add_css_class("status-working");
        top.append(&agents);
    }
    if let Some(hint) = &hint {
        top.append(hint);
    } else if let Some((icon, label, class)) = format::status(row.status) {
        top.append(&icons::styled(icon, class));
        let label = gtk::Label::new(Some(label));
        label.add_css_class("ls-meta");
        label.add_css_class(class);
        if let Some(since) = card.since {
            tick(&label, since);
        }
        top.append(&label);
    } else {
        let stamp = gtk::Label::new(Some(&card.when));
        stamp.add_css_class("ls-meta");
        top.append(&stamp);
    }
    column.append(&top);
    column.append(&title);
    let branch = row.branch.as_deref().filter(|branch| !branch.is_empty());
    if branch.is_some() || row.additions > 0 || row.deletions > 0 || row.pull_request.is_some() {
        let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let label = gtk::Label::new(branch);
        label.add_css_class("ls-meta");
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        label.set_tooltip_text(row.worktree.as_deref());
        bottom.append(&label);
        if let Some(pull) = &row.pull_request {
            let badge = gtk::Label::new(Some(&format!("#{}", pull.number)));
            badge.add_css_class("ls-pr-badge");
            badge.add_css_class(match PullState::of(&pull.state) {
                PullState::Merged => "merged",
                PullState::Closed => "closed",
                PullState::Open | PullState::Other => "open",
            });
            badge.set_tooltip_text(Some(&format!("{} · {}", pull.title, state_label(&pull.state))));
            bottom.append(&badge);
        }
        if row.additions > 0 || row.deletions > 0 {
            let add = gtk::Label::new(Some(&format!("+{}", row.additions)));
            add.add_css_class("ls-add");
            let del = gtk::Label::new(Some(&format!("−{}", row.deletions)));
            del.add_css_class("ls-del");
            bottom.append(&add);
            bottom.append(&del);
        }
        column.append(&bottom);
    }
    column.set_tooltip_text(row.note.as_deref());
    column.upcast()
}

fn rename_entry(app: &Weak<App>, row: &ThreadRow) -> gtk::Widget {
    let entry = gtk::Entry::builder().text(&row.title).hexpand(true).build();
    entry.add_css_class("ls-rename");
    let finish = {
        let weak = Weak::clone(app);
        let id = row.id.clone();
        let original = row.title.clone();
        Rc::new(move |entry: &gtk::Entry, commit: bool| {
            let Some(app) = weak.upgrade() else { return };
            let Some(_) = app.sidebar.finish_rename() else { return };
            let title = entry.text().trim().to_string();
            if commit && !title.is_empty() && title != original {
                let id = id.clone();
                app.core.run(|studio| studio.rename_thread(id, title));
            }
            let weak = Rc::downgrade(&app);
            glib::idle_add_local_once(move || {
                if let Some(app) = weak.upgrade() {
                    app.render(Dirty { sidebar: true, ..Dirty::default() });
                }
            });
        })
    };
    let on_activate = Rc::clone(&finish);
    entry.connect_activate(move |entry| on_activate(entry, true));
    let keys = gtk::EventControllerKey::new();
    let on_escape = Rc::clone(&finish);
    let escaped = entry.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            on_escape(&escaped, false);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    entry.add_controller(keys);
    let focus = gtk::EventControllerFocus::new();
    let left = entry.clone();
    focus.connect_leave(move |_| finish(&left, true));
    entry.add_controller(focus);
    let focused = entry.clone();
    glib::idle_add_local_once(move || {
        focused.grab_focus();
        focused.select_region(0, -1);
    });
    entry.upcast()
}

fn tick(label: &gtk::Label, since: i64) {
    let text = move || format!("Working {}", format::duration(u64::try_from(format::now_ms() - since).unwrap_or(0)));
    label.set_label(&text());
    label.add_css_class("ls-working-badge");
    let weak = label.downgrade();
    glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
        let Some(label) = weak.upgrade() else { return glib::ControlFlow::Break };
        label.set_label(&text());
        glib::ControlFlow::Continue
    });
}
