//! Embeds the Gecko icon (assets/mascot.png) and a manifest into the executable, and every file under
//! `characters/` as the built-in characters.

use std::path::{Path, PathBuf};

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    embed_characters(&out);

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
    let path = out.join("mascot.ico");
    std::fs::write(&path, ico).unwrap();

    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(path.to_str().unwrap());
    resource.set("FileDescription", "Agent Snitch");
    resource.set("ProductName", "Agent Snitch");
    // Common Controls 6: today's look for the settings window's buttons and sliders.
    resource.set_manifest(
        r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df"
        language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>"#,
    );
    resource.compile().expect("could not embed the icon");
}

/// Writes `characters.rs`: `&[(path relative to characters/, bytes)]`.
fn embed_characters(out: &Path) {
    println!("cargo:rerun-if-changed=characters");
    let root = Path::new("characters")
        .canonicalize()
        .expect("characters/ is missing");
    let mut files = Vec::new();
    collect(&root, &mut files);
    files.sort();
    let mut code = String::from("&[\n");
    for file in files {
        println!("cargo:rerun-if-changed={}", file.display());
        let relative = file
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        code += &format!(
            "    ({relative:?}, include_bytes!({:?}).as_slice()),\n",
            file.to_string_lossy()
        );
    }
    code += "]\n";
    std::fs::write(out.join("characters.rs"), code).unwrap();
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            println!("cargo:rerun-if-changed={}", path.display());
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}
