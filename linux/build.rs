use std::fmt::Write as _;
use std::io;
use std::path::PathBuf;

const PREFIX: &str = "/dev/localstudio/LocalStudio/icons/scalable/actions";

fn main() -> io::Result<()> {
    for input in ["icons", "flake.nix", "flake.lock"] {
        println!("cargo:rerun-if-changed={input}");
    }
    let mut names = Vec::new();
    for entry in std::fs::read_dir("icons")? {
        if let Ok(name) = entry?.file_name().into_string() {
            if name.ends_with("-symbolic.svg") {
                names.push(name);
            }
        }
    }
    names.sort_unstable();
    let mut xml = String::with_capacity(64 * names.len());
    write!(xml, r#"<?xml version="1.0" encoding="UTF-8"?><gresources><gresource prefix="{PREFIX}">"#)
        .map_err(io::Error::other)?;
    for name in &names {
        write!(xml, "<file>{name}</file>").map_err(io::Error::other)?;
    }
    xml.push_str("</gresource></gresources>");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is not set"))?);
    let manifest = out.join("icons.gresource.xml");
    std::fs::write(&manifest, xml)?;
    let manifest = manifest.to_str().ok_or_else(|| io::Error::other("OUT_DIR is not UTF-8"))?;
    glib_build_tools::compile_resources(&["icons"], manifest, "icons.gresource");
    Ok(())
}
