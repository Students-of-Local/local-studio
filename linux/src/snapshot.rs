use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, glib, graphene};

use crate::app::App;
use crate::fixtures;
use crate::icons;
use crate::usage_scenes;

pub fn start(app: &Rc<App>, dir: PathBuf, filter: Option<String>, failed: Rc<Cell<bool>>) {
    if let Err(error) = std::fs::create_dir_all(&dir) {
        eprintln!("create {}: {error}", dir.display());
        failed.set(true);
        app.application.quit();
        return;
    }
    if let Some(name) = icons::unshipped(&WidgetExt::display(&app.window)) {
        eprintln!("FAIL icon {name} is not drawn from the bundled Lucide icons");
        failed.set(true);
        app.application.quit();
        return;
    }
    app.window.set_default_size(1280, 820);
    app.window.present();
    let app = Rc::clone(app);
    glib::spawn_future_local(async move {
        settle(800).await;
        let mut rendered = 0;
        for scene in fixtures::scenes() {
            if filter.as_deref().is_some_and(|filter| !scene.contains(filter)) {
                continue;
            }
            fixtures::stage(&app, scene);
            settle(700).await;
            if scene == fixtures::quick_chat::SCENE {
                if let Err(error) = fixtures::quick_chat::return_from_search(&app) {
                    eprintln!("FAIL {scene}: {error}");
                    failed.set(true);
                }
                settle(350).await;
            }
            let mut waited = 0;
            while !usage_scenes::ready(&app, scene) && waited < 120_000 {
                settle(250).await;
                waited += 250;
                if waited % 5_000 == 0 {
                    usage_scenes::retry(&app, scene);
                }
            }
            if usage_scenes::finish(&app, scene) {
                settle(700).await;
            }
            let path = dir.join(format!("{scene}.png"));
            match capture_drawn(&app.window, &path).await {
                Ok(()) => {
                    rendered += 1;
                    println!("ok   {}", path.display());
                }
                Err(error) => {
                    eprintln!("FAIL {scene}: {error}");
                    failed.set(true);
                }
            }
            fixtures::teardown(&app);
        }
        println!("{rendered} snapshots in {}", dir.display());
        app.application.quit();
    });
}

async fn settle(millis: u64) {
    glib::timeout_future(Duration::from_millis(millis)).await;
}

async fn capture_drawn(window: &adw::ApplicationWindow, path: &Path) -> Result<(), CaptureError> {
    let mut waited = 0;
    loop {
        match capture(window, path) {
            Err(CaptureError::NothingRendered) if waited < 10_000 => settle(20).await,
            captured => return captured,
        }
        waited += 20;
    }
}

enum CaptureError {
    NoSize,
    NothingRendered,
    NoRenderer,
    Save(glib::BoolError),
}

impl From<glib::BoolError> for CaptureError {
    fn from(error: glib::BoolError) -> Self {
        Self::Save(error)
    }
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSize => formatter.write_str("the window has no size"),
            Self::NothingRendered => formatter.write_str("nothing was rendered"),
            Self::NoRenderer => formatter.write_str("the window has no renderer"),
            Self::Save(error) => write!(formatter, "{error}"),
        }
    }
}

fn capture(window: &adw::ApplicationWindow, path: &Path) -> Result<(), CaptureError> {
    let (width, height) = (window.width(), window.height());
    if width <= 0 || height <= 0 {
        return Err(CaptureError::NoSize);
    }
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    let (window_x, window_y) = window.surface_transform();
    for popover in popovers(window.upcast_ref()) {
        let Some(popup) = popover.surface().and_then(|surface| surface.downcast::<gdk::Popup>().ok()) else { continue };
        let (inner_x, inner_y) = popover.surface_transform();
        let x = f64::from(popup.position_x()) + inner_x - window_x;
        let y = f64::from(popup.position_y()) + inner_y - window_y;
        let content = gtk::WidgetPaintable::new(Some(&popover));
        snapshot.save();
        #[expect(clippy::cast_possible_truncation, reason = "a scene position fits f32")]
        snapshot.translate(&graphene::Point::new(x as f32, y as f32));
        content.snapshot(&snapshot, f64::from(popover.width()), f64::from(popover.height()));
        snapshot.restore();
    }
    let node = snapshot.to_node().ok_or(CaptureError::NothingRendered)?;
    let renderer = window.renderer().ok_or(CaptureError::NoRenderer)?;
    #[expect(clippy::cast_precision_loss, reason = "a scene size is exact in f32")]
    let bounds = graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
    let texture = renderer.render_texture(&node, Some(&bounds));
    Ok(texture.save_to_png(path)?)
}

fn popovers(root: &gtk::Widget) -> Vec<gtk::Popover> {
    let mut found = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(widget) = stack.pop() {
        if let Some(popover) = widget.downcast_ref::<gtk::Popover>() {
            if popover.is_mapped() {
                found.push(popover.clone());
            }
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            child = current.next_sibling();
            stack.push(current);
        }
    }
    found
}
