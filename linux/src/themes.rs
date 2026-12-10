use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio};
use local_studio_core::Settings;
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};

use crate::app::App;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: Text,
    #[serde(default = "dark_default", deserialize_with = "lenient_bool")]
    pub dark: bool,
    pub canvas: Text,
    pub sidebar: Text,
    pub card: Text,
    pub text: Text,
    pub accent: Text,
}

type Text = Cow<'static, str>;

#[derive(Deserialize)]
#[serde(untagged)]
enum Lenient<T> {
    Value(T),
    Other(IgnoredAny),
}

impl<T> Lenient<T> {
    fn value(self) -> Option<T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Other(_) => None,
        }
    }

    fn get(&self) -> Option<&T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Other(_) => None,
        }
    }
}

fn dark_default() -> bool {
    true
}

fn lenient_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Ok(Lenient::deserialize(deserializer)?.value().unwrap_or(true))
}

#[derive(Deserialize)]
struct VsCodeTheme {
    name: Option<Lenient<String>>,
    #[serde(rename = "type")]
    kind: Option<Lenient<Kind>>,
    #[serde(default, deserialize_with = "present")]
    colors: Option<Lenient<HashMap<String, Lenient<String>>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Light,
    #[serde(other)]
    Other,
}

enum ImportError {
    Read(std::io::Error),
    Parse(serde_json::Error),
    NoColors,
    NoCanvas,
}

impl From<std::io::Error> for ImportError {
    fn from(error: std::io::Error) -> Self {
        Self::Read(error)
    }
}

impl From<serde_json::Error> for ImportError {
    fn from(error: serde_json::Error) -> Self {
        Self::Parse(error)
    }
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(error) => write!(formatter, "{error}"),
            Self::Parse(error) => write!(formatter, "Not a VS Code theme: {error}"),
            Self::NoColors => formatter.write_str("The theme has no \"colors\" section."),
            Self::NoCanvas => formatter.write_str("The theme has no editor.background colour."),
        }
    }
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

const BUILTIN: [(&str, bool, &str, &str, &str, &str, &str); 7] = [
    ("Local Studio", true, "#0a0a0a", "#111111", "#111111", "#ececec", "#346bf1"),
    (crate::colors::GILDRB, true, "#110b07", "#17100b", "#1e1711", "#f5eee0", "#d4af5d"),
    ("Midnight", true, "#0b1020", "#0f1529", "#121a33", "#e6e9f2", "#7aa2f7"),
    ("Graphite", true, "#161616", "#1c1c1c", "#202020", "#e8e8e8", "#6cc28b"),
    ("Nord", true, "#2e3440", "#3b4252", "#3b4252", "#eceff4", "#88c0d0"),
    ("Solarized Dark", true, "#002b36", "#073642", "#073642", "#eee8d5", "#268bd2"),
    ("Paper", false, "#fbfaf8", "#f3f1ec", "#ffffff", "#1f2328", "#1b4ed8"),
];

impl Theme {
    pub fn adaptive(&self) -> bool {
        self.name == crate::colors::GILDRB
    }

    pub fn css(&self) -> String {
        let Theme { canvas, sidebar, card, text, accent, .. } = self;
        format!(
            ":root {{ --window-bg-color: {canvas}; --view-bg-color: {canvas}; --headerbar-bg-color: {canvas}; \
             --headerbar-backdrop-color: {canvas}; --sidebar-bg-color: {sidebar}; --sidebar-backdrop-color: {sidebar}; \
             --secondary-sidebar-bg-color: {sidebar}; --card-bg-color: {card}; --dialog-bg-color: {card}; \
             --popover-bg-color: {card}; --window-fg-color: {text}; --view-fg-color: {text}; --headerbar-fg-color: {text}; \
             --sidebar-fg-color: {text}; --card-fg-color: {text}; --dialog-fg-color: {text}; --popover-fg-color: {text}; \
             --accent-bg-color: {accent}; --accent-color: {accent}; }}\n\
             .ls-composer {{ background: {card}; }}\n.ls-bubble {{ background: alpha({text}, 0.08); }}\n"
        )
    }
}

fn custom(settings: &Settings) -> Vec<Theme> {
    serde_json::from_str::<Vec<Lenient<Theme>>>(&settings.custom_themes)
        .map(|themes| themes.into_iter().filter_map(Lenient::value).collect())
        .unwrap_or_default()
}

pub fn store(settings: &mut Settings, theme: Theme) {
    let mut themes = custom(settings);
    themes.retain(|known| known.name != theme.name);
    settings.theme = Some((*theme.name).to_owned());
    themes.push(theme);
    if let Ok(text) = serde_json::to_string(&themes) {
        settings.custom_themes = text;
    }
}

pub fn all(settings: &Settings) -> Vec<Theme> {
    let mut themes: Vec<Theme> = BUILTIN
        .iter()
        .map(|&(name, dark, canvas, sidebar, card, text, accent)| Theme {
            name: Cow::Borrowed(name),
            dark,
            canvas: Cow::Borrowed(canvas),
            sidebar: Cow::Borrowed(sidebar),
            card: Cow::Borrowed(card),
            text: Cow::Borrowed(text),
            accent: Cow::Borrowed(accent),
        })
        .collect();
    for theme in custom(settings) {
        themes.retain(|known| known.name != theme.name);
        themes.push(theme);
    }
    themes
}

pub fn find(settings: &Settings) -> Option<Theme> {
    let name = settings.theme.as_deref()?;
    all(settings).into_iter().find(|theme| theme.name == name)
}

fn color(colors: &HashMap<String, Lenient<String>>, keys: &[&str]) -> Option<Text> {
    keys.iter().find_map(|key| colors.get(*key).and_then(Lenient::get)).map(|value| {
        let value = value.trim();
        let kept = match value.get(..7) {
            Some(rgb) if value.len() == 9 && value.starts_with('#') => rgb,
            _ => value,
        };
        Cow::Owned(kept.to_owned())
    })
}

fn luminance(hex: &str) -> f64 {
    let rgba = gdk::RGBA::parse(hex).unwrap_or(gdk::RGBA::BLACK);
    0.2126 * f64::from(rgba.red()) + 0.7152 * f64::from(rgba.green()) + 0.0722 * f64::from(rgba.blue())
}

fn import_vscode(path: &Path) -> Result<Theme, ImportError> {
    let text = std::fs::read_to_string(path)?;
    let mut kept = String::with_capacity(text.len());
    for line in text.lines().filter(|line| !line.trim_start().starts_with("//")) {
        kept.push_str(line);
        kept.push('\n');
    }
    let cleaned = kept.replace(",\n}", "\n}").replace(",\n  }", "\n  }");
    let json: VsCodeTheme = serde_json::from_str(&cleaned)?;
    let colors = json.colors.ok_or(ImportError::NoColors)?.value().unwrap_or_default();
    let canvas = color(&colors, &["editor.background"]).ok_or(ImportError::NoCanvas)?;
    let theme = Theme {
        name: json
            .name
            .and_then(Lenient::value)
            .or_else(|| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()))
            .map_or(Cow::Borrowed("Imported"), Cow::Owned),
        dark: json
            .kind
            .and_then(Lenient::value)
            .map_or_else(|| luminance(&canvas) < 0.5, |kind| matches!(kind, Kind::Other)),
        sidebar: color(&colors, &["sideBar.background", "activityBar.background"]).unwrap_or_else(|| canvas.clone()),
        card: color(&colors, &["editorWidget.background", "input.background", "sideBar.background"])
            .unwrap_or_else(|| canvas.clone()),
        text: color(&colors, &["editor.foreground", "foreground"]).unwrap_or(Cow::Borrowed("#e6e6e6")),
        accent: color(&colors, &["button.background", "focusBorder", "textLink.foreground"])
            .unwrap_or(Cow::Borrowed("#346bf1")),
        canvas,
    };
    Ok(theme)
}

pub fn pick_import(app: &Rc<App>) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("VS Code theme (JSON)"));
    filter.add_pattern("*.json");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder().title("Import VS Code Theme").filters(&filters).modal(true).build();
    let weak = Rc::downgrade(app);
    dialog.open(Some(&app.window), None::<&gio::Cancellable>, move |result| {
        let (Some(app), Ok(file)) = (weak.upgrade(), result) else { return };
        let Some(path) = file.path() else { return };
        match import_vscode(&path) {
            Ok(theme) => {
                let message = format!("Imported theme “{}”", theme.name);
                crate::settings::change(&app, move |settings| store(settings, theme));
                app.toast(&message);
            }
            Err(error) => app.toast(&error.to_string()),
        }
    });
}

#[expect(clippy::too_many_lines, reason = "one theme editor built in place")]
pub fn editor(app: &Rc<App>) {
    let current = {
        let state = app.state.borrow();
        find(&state.settings).unwrap_or_else(|| {
            let mut theme = all(&state.settings).into_iter().next().unwrap_or(Theme {
                name: Cow::Borrowed(""),
                dark: true,
                canvas: Cow::Borrowed("#0a0a0a"),
                sidebar: Cow::Borrowed("#111111"),
                card: Cow::Borrowed("#111111"),
                text: Cow::Borrowed("#ececec"),
                accent: Cow::Borrowed("#346bf1"),
            });
            theme.name = Cow::Borrowed("My Theme");
            theme
        })
    };
    let dialog = adw::Dialog::builder().title("Theme Editor").content_width(420).build();
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder().description("Changes preview live. Save to keep the theme.").build();
    let name = adw::EntryRow::builder().title("Name").text(&*current.name).build();
    let dark = adw::SwitchRow::builder().title("Dark theme").active(current.dark).build();
    group.add(&name);
    group.add(&dark);
    let mut buttons = Vec::new();
    for (label, value) in [
        ("Canvas", &current.canvas),
        ("Sidebar", &current.sidebar),
        ("Cards", &current.card),
        ("Text", &current.text),
        ("Accent", &current.accent),
    ] {
        let button = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
        button.set_rgba(&gdk::RGBA::parse(&**value).unwrap_or(gdk::RGBA::BLACK));
        button.set_valign(gtk::Align::Center);
        let row = adw::ActionRow::builder().title(label).build();
        row.add_suffix(&button);
        group.add(&row);
        buttons.push(button);
    }
    page.add(&group);
    let save = gtk::Button::with_label("Save Theme");
    save.add_css_class("suggested-action");
    save.add_css_class("pill");
    save.set_halign(gtk::Align::Center);
    save.set_margin_bottom(18);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&page);
    column.append(&save);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&column));
    dialog.set_child(Some(&view));
    let read = {
        let (name, dark, buttons) = (name, dark.clone(), buttons.clone());
        move || {
            let hex = |index: usize| {
                buttons.get(index).map_or_else(String::new, |button| {
                    let rgba = button.rgba();
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "a color channel is clamped to 0..=1"
                    )]
                    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                    format!("#{:02x}{:02x}{:02x}", channel(rgba.red()), channel(rgba.green()), channel(rgba.blue()))
                })
            };
            Theme {
                name: Cow::Owned(name.text().trim().to_owned()),
                dark: dark.is_active(),
                canvas: Cow::Owned(hex(0)),
                sidebar: Cow::Owned(hex(1)),
                card: Cow::Owned(hex(2)),
                text: Cow::Owned(hex(3)),
                accent: Cow::Owned(hex(4)),
            }
        }
    };
    let preview = {
        let read = read.clone();
        let weak = Rc::downgrade(app);
        move || {
            let Some(app) = weak.upgrade() else { return };
            let theme = read();
            let mut settings = app.state.borrow().settings.clone();
            settings.theme = None;
            crate::theme::apply(&settings);
            crate::theme::preview(&theme);
        }
    };
    for button in &buttons {
        let preview = preview.clone();
        button.connect_rgba_notify(move |_| preview());
    }
    let toggled = preview;
    dark.connect_active_notify(move |_| toggled());
    let weak = Rc::downgrade(app);
    let closing = dialog.clone();
    save.connect_clicked(move |_| {
        let Some(app) = weak.upgrade() else { return };
        let theme = read();
        if theme.name.is_empty() {
            app.toast("Give the theme a name first.");
            return;
        }
        crate::settings::change(&app, move |settings| store(settings, theme));
        closing.close();
    });
    let weak = Rc::downgrade(app);
    dialog.connect_closed(move |_| {
        if let Some(app) = weak.upgrade() {
            let settings = app.state.borrow().settings.clone();
            app.apply_settings(&settings);
        }
    });
    dialog.present(Some(&app.window));
}
