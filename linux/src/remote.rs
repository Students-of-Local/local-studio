use std::borrow::Cow;
use std::cell::RefCell;
use std::net::Ipv4Addr;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{cairo, glib};
use local_studio_core::{Pairing, RemoteDevice, RemoteState, RemoteTunnel};
use qrcode::{Color, EcLevel, QrCode};

use crate::app::{App, Target};
use crate::format::{self, Countdown};
use crate::icons;
use crate::providers::clicked;

const ACCESS: &str = "Paired phones can see and continue every thread on this machine. Everything is encrypted between the phone and this machine.";
const SECRET: &str = "Cloudflare Access client secret (optional)";
const SECRET_SAVED: &str = "Cloudflare Access client secret (saved, enter it again to save changes)";
const QR_POINTS: u32 = 260;
const QUIET_ZONE: u32 = 4;

struct List {
    group: adw::PreferencesGroup,
    rows: RefCell<Vec<adw::ActionRow>>,
}

impl List {
    fn new(title: &str) -> Self {
        let group = adw::PreferencesGroup::builder().title(title).build();
        Self { group, rows: RefCell::new(Vec::new()) }
    }

    fn show(&self, empty: &str, rows: impl Iterator<Item = adw::ActionRow>) {
        let mut rows: Vec<adw::ActionRow> = rows.collect();
        if rows.is_empty() {
            rows.push(adw::ActionRow::builder().title(empty).build());
        }
        for row in &rows {
            self.group.add(row);
        }
        for row in self.rows.replace(rows) {
            self.group.remove(&row);
        }
    }
}

struct TunnelForm {
    group: adw::PreferencesGroup,
    address: adw::EntryRow,
    client: adw::EntryRow,
    secret: adw::PasswordEntryRow,
    error: gtk::Label,
    remove: gtk::Button,
}

pub struct Phone {
    settings: adw::PreferencesDialog,
    page: adw::PreferencesPage,
    access: adw::SwitchRow,
    addresses: List,
    phones: List,
    pair: gtk::Button,
    tunnel: TunnelForm,
    code: adw::Dialog,
    known: RefCell<Option<Vec<String>>>,
    shown: RefCell<Option<RemoteState>>,
}

impl Phone {
    pub fn new(app: &Weak<App>, settings: &adw::PreferencesDialog) -> Self {
        let page = adw::PreferencesPage::builder()
            .name("phone")
            .title("Phone")
            .icon_name(icons::DEVICE)
            .sensitive(false)
            .build();
        let access = adw::SwitchRow::builder().title("Remote access").subtitle(ACCESS).build();
        let weak = Weak::clone(app);
        access.connect_active_notify(move |row| {
            let Some(app) = weak.upgrade() else { return };
            let on = row.is_active();
            if app.state.borrow().remote.as_ref().is_some_and(|remote| remote.on == on) {
                return;
            }
            let request = app.ask(Target::Phone);
            app.core.run(|studio| studio.set_remote_access(request, on));
        });
        let switch = adw::PreferencesGroup::new();
        switch.add(&access);
        let addresses = List::new("Addresses");
        addresses.group.set_visible(false);
        let phones = List::new("Paired phones");
        let pair = gtk::Button::builder().label("Pair a Phone…").valign(gtk::Align::Center).build();
        pair.add_css_class("flat");
        clicked(&pair, app, request_code);
        phones.group.set_header_suffix(Some(&pair));
        let tunnel = TunnelForm::new(app);
        for group in [&switch, &addresses.group, &phones.group, &tunnel.group] {
            page.add(group);
        }
        Self {
            settings: settings.clone(),
            page,
            access,
            addresses,
            phones,
            pair,
            tunnel,
            code: adw::Dialog::builder().title("Pair a Phone").build(),
            known: RefCell::new(None),
            shown: RefCell::new(None),
        }
    }

    pub fn page(&self) -> &adw::PreferencesPage {
        &self.page
    }

    pub fn refresh(&self, app: &Weak<App>, remote: Option<&RemoteState>) {
        let Some(remote) = remote.filter(|remote| self.shown.borrow().as_ref() != Some(*remote)) else { return };
        if self.shown.replace(Some(remote.clone())).is_none() {
            self.page.set_sensitive(true);
            self.tunnel.load(remote);
        }
        self.access.set_active(remote.on);
        let subtitle = remote.error.as_deref().map_or(Cow::Borrowed(ACCESS), |error| Cow::Owned(format::escape(error)));
        self.access.set_subtitle(&subtitle);
        self.addresses.group.set_visible(remote.on);
        self.addresses.show(
            "This machine has no network address a phone could reach.",
            remote.routes.iter().map(|route| {
                adw::ActionRow::builder()
                    .title(route_kind(route))
                    .subtitle(format::escape(route))
                    .subtitle_selectable(true)
                    .build()
            }),
        );
        self.pair.set_sensitive(remote.on);
        self.phones.show("No phones are paired.", remote.devices.iter().map(|device| device_row(app, device)));
        self.tunnel.describe(remote);
        let paired = self
            .known
            .borrow()
            .as_ref()
            .and_then(|known| remote.devices.iter().find(|device| !known.contains(&device.id)));
        if let Some(device) = paired {
            self.known.replace(None);
            self.code.close();
            self.toast(&format!("{} is paired.", device.name));
        }
    }

    pub fn show_code(&self, app: &Rc<App>, pairing: &Pairing) {
        let state = app.state.borrow();
        let known = state.remote.iter().flat_map(|remote| &remote.devices).map(|device| device.id.clone()).collect();
        drop(state);
        self.known.replace(Some(known));
        self.code.set_child(Some(&code_view(&Rc::downgrade(app), pairing)));
        self.code.present(Some(&app.window));
    }

    pub fn tunnel_saved(&self, remote: Option<&RemoteState>) {
        if let Some(remote) = remote {
            self.tunnel.load(remote);
        }
    }

    pub fn tunnel_failed(&self, message: &str) {
        self.tunnel.error.set_label(message);
        self.tunnel.error.set_visible(true);
    }

    pub fn toast(&self, text: &str) {
        self.settings.add_toast(adw::Toast::new(&format::escape(text)));
    }
}

impl TunnelForm {
    fn new(app: &Weak<App>) -> Self {
        let group = adw::PreferencesGroup::builder().title("Cloudflare Tunnel").build();
        let address = adw::EntryRow::builder().title("Address (https URL)").build();
        let client = adw::EntryRow::builder().title("Cloudflare Access client ID (optional)").build();
        let secret = adw::PasswordEntryRow::builder().title(SECRET).build();
        group.add(&address);
        group.add(&client);
        group.add(&secret);
        let error = gtk::Label::builder().wrap(true).xalign(0.0).visible(false).build();
        error.add_css_class("error");
        let remove = gtk::Button::with_label("Remove");
        remove.add_css_class("flat");
        remove.add_css_class("destructive-action");
        clicked(&remove, app, |app| save_tunnel(app, None));
        let save = gtk::Button::with_label("Save");
        let fields = (address.clone(), client.clone(), secret.clone());
        clicked(&save, app, move |app| {
            let (address, client, secret) = &fields;
            let tunnel = RemoteTunnel {
                url: address.text().into(),
                access_id: client.text().into(),
                access_secret: secret.text().into(),
            };
            save_tunnel(app, Some(tunnel));
        });
        let buttons =
            gtk::Box::builder().spacing(8).hexpand(true).halign(gtk::Align::End).valign(gtk::Align::Start).build();
        buttons.append(&remove);
        buttons.append(&save);
        let footer = gtk::Box::builder().spacing(12).margin_top(12).build();
        footer.append(&error);
        footer.append(&buttons);
        group.add(&footer);
        Self { group, address, client, secret, error, remove }
    }

    fn load(&self, remote: &RemoteState) {
        let address = remote.tunnel_url.as_deref().and_then(|url| url.strip_prefix("wss"));
        self.address.set_text(&address.map(|rest| format!("https{rest}")).unwrap_or_default());
        self.client.set_text(remote.tunnel_access_id.as_deref().unwrap_or_default());
        self.secret.set_text("");
        self.error.set_visible(false);
    }

    fn describe(&self, remote: &RemoteState) {
        self.group.set_description(Some(&format!(
            "Run your own tunnel to http://localhost:{} with cloudflared, then enter its address here. Phones use it when they cannot reach this machine directly.",
            remote.port
        )));
        self.secret.set_title(if remote.tunnel_access_id.is_some() { SECRET_SAVED } else { SECRET });
        self.remove.set_visible(remote.tunnel_url.is_some());
    }
}

fn request_code(app: &Rc<App>) {
    let request = app.ask(Target::Phone);
    app.core.run(|studio| studio.pair_device(request));
}

fn save_tunnel(app: &Rc<App>, tunnel: Option<RemoteTunnel>) {
    let request = app.ask(Target::Tunnel);
    app.core.run(|studio| studio.set_remote_tunnel(request, tunnel));
}

fn route_kind(route: &str) -> &'static str {
    let Some(address) = route.strip_prefix("ws://") else { return "Cloudflare Tunnel" };
    let host = address.split_once(':').map_or(address, |(host, _)| host);
    match host.parse::<Ipv4Addr>().map(|address| address.octets()) {
        Ok([100, 64..128, _, _]) => "Tailscale",
        Ok(_) | Err(_) => "Local network",
    }
}

fn last_seen(device: &RemoteDevice) -> Cow<'static, str> {
    let now = format::now_ms();
    match device.last_seen {
        _ if device.connected => Cow::Borrowed("Connected now"),
        None => Cow::Borrowed("Never seen"),
        Some(at) => match format::countdown(now, at) {
            Countdown::Soon => Cow::Borrowed("Last seen just now"),
            Countdown::Minutes(_) | Countdown::Hours(_) | Countdown::Days(_) => {
                Cow::Owned(format!("Last seen {} ago", format::relative(at, now)))
            }
        },
    }
}

fn device_row(app: &Weak<App>, device: &RemoteDevice) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(format::escape(&device.name))
        .subtitle(format::escape(&format!("{} · {}", device.platform, last_seen(device))))
        .build();
    let remove = gtk::Button::builder().label("Remove").valign(gtk::Align::Center).build();
    remove.add_css_class("flat");
    remove.add_css_class("destructive-action");
    let (id, name) = (device.id.clone(), device.name.clone());
    clicked(&remove, app, move |app| confirm_remove(app, &id, &name));
    row.add_suffix(&remove);
    row
}

fn confirm_remove(app: &Rc<App>, id: &str, name: &str) {
    let dialog = adw::AlertDialog::new(Some(&format!("Remove {name}?")), Some("It loses access at once."));
    dialog.add_responses(&[("cancel", "Cancel"), ("remove", "Remove")]);
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    let (weak, id) = (Rc::downgrade(app), id.to_string());
    dialog.connect_response(Some("remove"), move |_, _| {
        if let Some(app) = weak.upgrade() {
            let request = app.ask(Target::Phone);
            app.core.run(|studio| studio.remove_device(request, &id));
        }
    });
    dialog.present(Some(&app.window));
}

fn code_view(app: &Weak<App>, pairing: &Pairing) -> adw::ToolbarView {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .margin_start(24)
        .margin_end(24)
        .margin_bottom(24)
        .build();
    if let Some(code) = qr_code(&pairing.link) {
        column.append(&code);
    }
    column.append(
        &gtk::Label::builder()
            .label("Scan this with Litter on your phone. The code works once, for ten minutes.")
            .justify(gtk::Justification::Center)
            .max_width_chars(36)
            .wrap(true)
            .build(),
    );
    let countdown = gtk::Label::new(None);
    countdown.add_css_class("dim-label");
    countdown.add_css_class("numeric");
    let renew = gtk::Button::with_label("New Code");
    clicked(&renew, app, request_code);
    let expiry = gtk::Stack::builder().halign(gtk::Align::Center).build();
    expiry.add_child(&countdown);
    expiry.add_child(&renew);
    count_down(&expiry, &countdown, &renew, pairing.expires_at);
    column.append(&expiry);
    let copy = gtk::Button::builder().label("Copy Link").halign(gtk::Align::Center).build();
    copy.add_css_class("pill");
    let link = pairing.link.clone();
    copy.connect_clicked(move |button| {
        button.clipboard().set_text(&link);
        button.set_label("Copied");
    });
    column.append(&copy);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&column));
    view
}

fn count_down(expiry: &gtk::Stack, countdown: &gtk::Label, renew: &gtk::Button, expires_at: i64) {
    let (expiry, countdown, renew) = (expiry.downgrade(), countdown.downgrade(), renew.downgrade());
    let tick = move || {
        let (Some(expiry), Some(countdown), Some(renew)) = (expiry.upgrade(), countdown.upgrade(), renew.upgrade())
        else {
            return glib::ControlFlow::Break;
        };
        let left = (expires_at - format::now_ms()) / 1000;
        if left <= 0 {
            expiry.set_visible_child(&renew);
            return glib::ControlFlow::Break;
        }
        countdown.set_label(&format!("Expires in {}:{:02}", left / 60, left % 60));
        glib::ControlFlow::Continue
    };
    if tick().is_continue() {
        glib::timeout_add_seconds_local(1, tick);
    }
}

fn qr_code(link: &str) -> Option<gtk::DrawingArea> {
    let code = QrCode::with_error_correction_level(link, EcLevel::L).ok()?;
    let width = code.width();
    let modules = u32::try_from(width).ok()?;
    let scale = QR_POINTS.div_ceil(modules);
    let side = i32::try_from((modules + 2 * QUIET_ZONE) * scale).ok()?;
    let area = gtk::DrawingArea::builder()
        .content_width(side)
        .content_height(side)
        .halign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Img)
        .build();
    area.update_property(&[gtk::accessible::Property::Label("Pairing QR code")]);
    let colors = code.into_colors();
    area.set_draw_func(move |_, cr, _, _| {
        cr.set_antialias(cairo::Antialias::None);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.paint().ok();
        cr.set_source_rgb(0.0, 0.0, 0.0);
        cr.scale(f64::from(scale), f64::from(scale));
        for (y, row) in (QUIET_ZONE..).zip(colors.chunks(width)) {
            for (x, _) in (QUIET_ZONE..).zip(row).filter(|(_, color)| **color == Color::Dark) {
                cr.rectangle(f64::from(x), f64::from(y), 1.0, 1.0);
            }
        }
        cr.fill().ok();
    });
    Some(area)
}
