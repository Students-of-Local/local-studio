use adw::prelude::*;
use gtk::prelude::GtkWindowExt;

use crate::app::App;

pub const SCENE: &str = "quick-chat-return";
pub const DRAFT: &str = "Keep this draft while I search my threads.";

pub fn return_from_search(app: &App) -> Result<(), &'static str> {
    if !app.window.is_active() {
        return Err("the isolated window must receive focus to exercise Quick Chat");
    }
    GtkWindowExt::set_focus(&app.window, None::<&gtk::Widget>);
    app.application.activate_action("quick-chat", None);
    if !app.composer.view().has_focus() {
        return Err("Quick Chat did not focus the draft");
    }
    app.split.set_collapsed(true);
    app.sidebar.set_fixture_search("sidebar", Vec::new());
    app.window.lookup_action("search").ok_or("search action missing")?.activate(None);
    if !app.split.is_collapsed()
        || !app.split.shows_sidebar()
        || app.composer.view().has_focus()
        || GtkWindowExt::focus(&app.window).is_none()
    {
        return Err("search did not cover the composer");
    }
    app.application.activate_action("quick-chat", None);
    if GtkWindowExt::focus(&app.window).is_some() || !app.split.shows_sidebar() || app.composer.text() != DRAFT {
        return Err("Quick Chat did not restore focus with search open and the draft intact");
    }
    Ok(())
}
