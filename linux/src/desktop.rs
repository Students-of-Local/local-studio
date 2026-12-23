use std::path::Path;

use gtk::glib;

pub const APP_ID: &str = "dev.localstudio.LocalStudio";
const ICON: &str = include_str!("../assets/dev.localstudio.LocalStudio.svg");
const RESERVED: [char; 6] = ['"', '`', '$', '\\', '%', '\n'];

pub fn register(install: &Path) {
    let launcher = install.join("local-studio");
    let Some(launcher) = launcher.to_str().filter(|path| !path.contains(RESERVED)) else { return };
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Local Studio\nComment=Work with coding agents and local models\nExec=\"{launcher}\"\nTryExec={launcher}\nIcon={APP_ID}\nTerminal=false\nCategories=Development;\nStartupWMClass={APP_ID}\n"
    );
    let data = glib::user_data_dir();
    write(&data.join(format!("icons/hicolor/scalable/apps/{APP_ID}.svg")), ICON);
    write(&data.join(format!("applications/{APP_ID}.desktop")), &entry);
}

fn write(path: &Path, text: &str) {
    if std::fs::read_to_string(path).is_ok_and(|held| held == text) {
        return;
    }
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, text));
    if let Err(error) = written {
        eprintln!("could not write {}: {error}", path.display());
    }
}
