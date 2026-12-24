use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use local_studio_core::{DiffScope, FileDiff};

use crate::app::{App, Target};
use crate::format;

struct Open {
    dialog: adw::Dialog,
    list: gtk::ListBox,
    summary: gtk::Label,
    error: gtk::Label,
    commit: gtk::Button,
    label: String,
    listing: String,
    committing: Option<String>,
}

impl Open {
    fn show(&self, files: &[FileDiff]) {
        self.list.remove_all();
        let (additions, deletions) =
            files.iter().fold((0, 0), |(add, del), file| (add + file.additions, del + file.deletions));
        match files.len() {
            0 => self.summary.set_label("No changes to commit"),
            1 => self.summary.set_label(&format!("1 file changed · +{additions} −{deletions}")),
            count => self.summary.set_label(&format!("{count} files changed · +{additions} −{deletions}")),
        }
        self.commit.set_sensitive(!files.is_empty());
        for file in files {
            let row = adw::ActionRow::builder()
                .title(format::escape(&file.path))
                .subtitle(format::escape(&format::capitalize(&file.status)))
                .build();
            let stats = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            stats.set_valign(gtk::Align::Center);
            let add = gtk::Label::new(Some(&format!("+{}", file.additions)));
            add.add_css_class("ls-add");
            let del = gtk::Label::new(Some(&format!("−{}", file.deletions)));
            del.add_css_class("ls-del");
            stats.append(&add);
            stats.append(&del);
            row.add_suffix(&stats);
            self.list.append(&row);
        }
    }

    fn fail(&self, message: &str) {
        self.error.set_label(message);
        self.error.set_visible(true);
    }
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

pub fn present(app: &Rc<App>) {
    let Some(dir) = app.state.borrow().workspace_dir().map(str::to_owned) else { return };
    let label = match app.state.borrow().git.get(&dir).and_then(|status| status.branch.as_deref()) {
        Some(branch) if !branch.is_empty() => format!("Commit to {branch}"),
        _ => "Commit".to_owned(),
    };
    let commit = gtk::Button::with_label(&label);
    let dialog = adw::Dialog::builder().title("Commit Changes").content_width(560).content_height(520).build();
    let message = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(8)
        .bottom_margin(8)
        .left_margin(8)
        .right_margin(8)
        .build();
    message.add_css_class("ls-commit-message");
    let message_box = gtk::ScrolledWindow::builder().min_content_height(88).child(&message).build();
    message_box.add_css_class("ls-commit-box");
    let hint = gtk::Label::new(Some("Leave empty to generate a message from the changes and your writing style."));
    hint.add_css_class("ls-meta");
    hint.set_xalign(0.0);
    hint.set_wrap(true);
    let summary = gtk::Label::new(Some("Loading changes…"));
    summary.add_css_class("heading");
    summary.set_xalign(0.0);
    let error = gtk::Label::builder().wrap(true).selectable(true).xalign(0.0).visible(false).build();
    error.add_css_class("error");
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let files =
        gtk::ScrolledWindow::builder().vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).child(&list).build();
    let note = gtk::Label::new(Some("Every change in the working tree is staged (git add -A)."));
    note.add_css_class("ls-meta");
    note.set_xalign(0.0);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    column.set_margin_top(12);
    column.set_margin_bottom(12);
    column.set_margin_start(16);
    column.set_margin_end(16);
    column.append(&message_box);
    column.append(&hint);
    column.append(&error);
    column.append(&summary);
    column.append(&files);
    column.append(&note);
    let header = adw::HeaderBar::new();
    commit.add_css_class("suggested-action");
    commit.set_sensitive(false);
    header.pack_end(&commit);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&column));
    dialog.set_child(Some(&view));
    let listing = app.ask(Target::CommitFiles);
    let (request, project) = (listing.clone(), dir.clone());
    app.core.run(|studio| studio.load_diff(request, project, DiffScope::Uncommitted));
    let weak = Rc::downgrade(app);
    commit.connect_clicked(move |button| {
        let Some(app) = weak.upgrade() else { return };
        let buffer = message.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).trim().to_string();
        let (request, dir) = (app.ask(Target::Commit), dir.clone());
        OPEN.with_borrow_mut(|slot| {
            if let Some(open) = slot {
                open.error.set_visible(false);
                open.committing = Some(request.clone());
            }
        });
        button.set_label("Committing…");
        button.set_sensitive(false);
        app.core.run(|studio| studio.commit(request, dir, Some(text).filter(|text| !text.is_empty())));
    });
    dialog.connect_closed(|dialog| {
        OPEN.with_borrow_mut(|slot| slot.take_if(|open| open.dialog == *dialog));
    });
    let shown = dialog.clone();
    OPEN.set(Some(Open { dialog: shown, list, summary, error, commit, label, listing, committing: None }));
    dialog.present(Some(&app.window));
}

fn asked<T>(request: &str, answer: impl FnOnce(&Open) -> T) -> Option<T> {
    OPEN.with_borrow(|slot| {
        slot.as_ref().filter(|open| open.listing == request || open.committing.as_deref() == Some(request)).map(answer)
    })
}

pub fn files_loaded(request: &str, files: &[FileDiff]) {
    asked(request, |open| open.show(files));
}

pub fn list_failed(request: &str, message: &str) {
    asked(request, |open| {
        open.summary.set_label("The changes could not be listed");
        open.fail(message);
    });
}

pub fn done(app: &App, request: &str, message: &str) {
    if let Some(dialog) = asked(request, |open| open.dialog.clone()) {
        dialog.close();
    }
    app.toast(message);
}

pub fn failed(app: &App, request: &str, message: &str) {
    let shown = asked(request, |open| {
        open.commit.set_label(&open.label);
        open.commit.set_sensitive(true);
        open.fail(message);
    });
    if shown.is_none() {
        app.show_notice(message);
    }
}

pub fn set_fixture(files: &[FileDiff]) {
    OPEN.with_borrow(|slot| slot.iter().for_each(|open| open.show(files)));
}
