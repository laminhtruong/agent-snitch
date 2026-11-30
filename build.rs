//! Embeds the Gecko icon (assets/mascot.png) into the executable.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/mascot.png");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Since Windows Vista an .ico file may hold a PNG image as is.
    let png = std::fs::read("assets/mascot.png").expect("assets/mascot.png is missing");
    let size = |offset: usize| u32::from_be_bytes(png[offset..offset + 4].try_into().unwrap());
    let side = |pixels: u32| if pixels >= 256 { 0 } else { pixels as u8 };
    let mut ico = Vec::with_capacity(22 + png.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.extend_from_slice(&[side(size(16)), side(size(20)), 0, 0]);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(&png);
    let path = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("mascot.ico");
    std::fs::write(&path, ico).unwrap();

    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(path.to_str().unwrap());
    resource.set("FileDescription", "Agent Snitch");
    resource.set("ProductName", "Agent Snitch");
    resource.compile().expect("could not embed the icon");
}
