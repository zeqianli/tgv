use crate::tour::{self, CAPTURE_ARGS, CAPTURE_FILES, Layout, Viewer, verify_capture_files};
use std::{error::Error, fs, path::Path, process::Command};

pub fn capture(output: &Path) -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    verify_capture_files(&root)?;
    let status = Command::new(env!("CARGO"))
        .current_dir(root)
        .args([
            "run",
            "--quiet",
            "-p",
            "tgv-gui",
            "--example",
            "capture",
            "--",
        ])
        .arg("--output")
        .arg(output)
        .args(CAPTURE_ARGS)
        .args(CAPTURE_FILES)
        .status()?;
    if !status.success() {
        return Err(format!("GUI capture: {status}").into());
    }
    Ok(())
}

pub fn render(root: &Path) -> Result<String, Box<dyn Error>> {
    let layout: Layout = serde_json::from_slice(&fs::read(root.join("overview.json"))?)?;
    let png = fs::read(root.join("overview.png"))?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n")
        || png.len() < 24
        || png[16..20] != ((layout.width * 2.) as u32).to_be_bytes()
        || png[20..24] != ((layout.height * 2.) as u32).to_be_bytes()
    {
        return Err("Invalid GUI capture".into());
    }
    tour::render(
        layout,
        Viewer::Gui,
        "../generated/gui/overview.png",
        "The window",
    )
}
