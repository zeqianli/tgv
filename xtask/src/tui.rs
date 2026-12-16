use crate::tour::{self, CAPTURE_ARGS, CAPTURE_FILES, Layout, Viewer};
use gv_viewer::layout::AreaKind;
use serde::Deserialize;
use serde_json::json;
use std::{
    env,
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
struct CellLayout {
    cols: u16,
    rows: u16,
    sidebar_width: u16,
    areas: Vec<CellArea>,
}

#[derive(Deserialize)]
struct CellArea {
    kind: AreaKind,
    bounds: [u16; 4],
}

struct CaptureSession {
    dir: PathBuf,
    done: PathBuf,
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        let _ = fs::write(&self.done, "");
        thread::sleep(Duration::from_millis(150));
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub fn capture(output: &Path) -> Result<(), Box<dyn Error>> {
    if !cfg!(target_os = "macos") {
        return Err("TUI Ghostty capture is only supported on macOS".into());
    }
    let ghostty_app = env::var_os("GHOSTTY_APP")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/Applications/Ghostty.app"));
    if !ghostty_app.exists() {
        return Err(format!("Ghostty not found at {}", ghostty_app.display()).into());
    }
    ensure_screen_capture_access()?;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    tour::verify_capture_files(&root)?;

    let dir = env::temp_dir().join(format!("tgv-tui-capture-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let done = dir.join("done");
    let session = CaptureSession {
        dir: dir.clone(),
        done: done.clone(),
    };

    let status = Command::new(env!("CARGO"))
        .current_dir(&root)
        .args([
            "run",
            "--quiet",
            "-p",
            "tgv",
            "--example",
            "capture_tui",
            "--",
        ])
        .arg("--output")
        .arg(&session.dir)
        .args(CAPTURE_ARGS)
        .args(CAPTURE_FILES)
        .status()?;
    if !status.success() {
        return Err(format!("TUI capture: {status}").into());
    }

    let cells: CellLayout = serde_json::from_slice(&fs::read(session.dir.join("cells.json"))?)?;
    let frame_ansi = session.dir.join("frame.ansi");
    let ready = session.dir.join("ready");
    let show_sh = session.dir.join("show.sh");
    let ghostty_conf = session.dir.join("ghostty.conf");

    fs::write(
        &show_sh,
        "#!/bin/sh\n\
         printf '\\033[?1049h\\033[?25l'\n\
         cat \"$1\"\n\
         pid=$$\n\
         while [ \"$pid\" -gt 1 ]; do\n\
           comm=$(ps -o comm= -p \"$pid\" 2>/dev/null || true)\n\
           case \"$comm\" in\n\
             *ghostty|*Ghostty) break ;;\n\
           esac\n\
           pid=$(ps -o ppid= -p \"$pid\" 2>/dev/null | tr -d ' ')\n\
         done\n\
         printf '%s\\n' \"$pid\" > \"$2.tmp\"\n\
         mv \"$2.tmp\" \"$2\"\n\
         while [ ! -f \"$3\" ]; do\n\
           sleep 0.05\n\
         done\n",
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&show_sh, fs::Permissions::from_mode(0o755))?;
    }

    let command = format!(
        "/bin/sh {} {} {} {}",
        shell_escape(&show_sh)?,
        shell_escape(&frame_ansi)?,
        shell_escape(&ready)?,
        shell_escape(&session.done)?,
    );
    fs::write(
        &ghostty_conf,
        format!(
            "config-default-files = false\n\
             window-decoration = none\n\
             window-padding-x = 0\n\
             window-padding-y = 0\n\
             window-padding-balance = false\n\
             window-step-resize = true\n\
             window-save-state = never\n\
             macos-window-shadow = false\n\
             confirm-close-surface = false\n\
             quit-after-last-window-closed = true\n\
             shell-integration = none\n\
             cursor-opacity = 0\n\
             window-width = {}\n\
             window-height = {}\n\
             font-size = 13\n\
             background = #1e1e1e\n\
             foreground = #e5e5e5\n\
             command = {command}\n",
            cells.cols, cells.rows,
        ),
    )?;

    let open_status = Command::new("open")
        .args(["-n", "-a"])
        .arg(&ghostty_app)
        .args(["--args", "--config-default-files=false"])
        .arg(format!("--config-file={}", ghostty_conf.display()))
        .status()?;
    if !open_status.success() {
        return Err(format!("Failed to launch Ghostty: {open_status}").into());
    }

    let ghostty_pid = wait_for_pid(&ready, Duration::from_secs(15))?;
    let (window_id, bounds_w, bounds_h) = find_ghostty_window(ghostty_pid, Duration::from_secs(10))?;
    thread::sleep(Duration::from_millis(300));

    fs::create_dir_all(output)?;
    let png_path = output.join("overview.png");
    let capture_status = Command::new("screencapture")
        .args(["-l", &window_id.to_string(), "-o", "-x"])
        .arg(&png_path)
        .status()?;
    if !capture_status.success() {
        return Err(format!("screencapture failed: {capture_status}").into());
    }

    let _ = fs::write(&session.done, "");

    let png = fs::read(&png_path)?;
    let (png_w, png_h) = png_dimensions(&png)?;
    if png_w == 0 || png_h == 0 || bounds_w <= 0. || bounds_h <= 0. {
        return Err("Invalid Ghostty capture dimensions".into());
    }

    let cols = f32::from(cells.cols);
    let rows = f32::from(cells.rows);
    let areas: Vec<_> = cells
        .areas
        .into_iter()
        .map(|area| {
            let [cx, cy, cw, ch] = area.bounds;
            json!({
                "kind": area.kind,
                "bounds": [
                    f32::from(cx) / cols * bounds_w,
                    f32::from(cy) / rows * bounds_h,
                    f32::from(cw) / cols * bounds_w,
                    f32::from(ch) / rows * bounds_h,
                ],
            })
        })
        .collect();

    let data = json!({
        "width": bounds_w,
        "height": bounds_h,
        "sidebar_width": f32::from(cells.sidebar_width) / cols * bounds_w,
        "areas": areas,
    });
    fs::write(
        output.join("overview.json"),
        serde_json::to_string_pretty(&data)?,
    )?;

    let stale_svg = output.join("overview.svg");
    if stale_svg.exists() {
        let _ = fs::remove_file(stale_svg);
    }

    Ok(())
}

pub fn render(root: &Path) -> Result<String, Box<dyn Error>> {
    let layout: Layout = serde_json::from_slice(&fs::read(root.join("overview.json"))?)?;
    let png = fs::read(root.join("overview.png"))?;
    let (png_w, png_h) = png_dimensions(&png)?;
    let valid_scale = [1u32, 2, 3].into_iter().any(|scale| {
        png_w == (layout.width * scale as f32).round() as u32
            && png_h == (layout.height * scale as f32).round() as u32
    });
    if !valid_scale {
        return Err("Invalid TUI capture".into());
    }
    tour::render(
        layout,
        Viewer::Tui,
        "../generated/tui/overview.png",
        "The terminal",
    )
}

fn png_dimensions(png: &[u8]) -> Result<(u32, u32), Box<dyn Error>> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || png.len() < 24 {
        return Err("Invalid PNG header".into());
    }
    let width = u32::from_be_bytes(png[16..20].try_into()?);
    let height = u32::from_be_bytes(png[20..24].try_into()?);
    Ok((width, height))
}

fn shell_escape(path: &Path) -> Result<String, Box<dyn Error>> {
    let text = path
        .to_str()
        .ok_or("Capture path is not valid UTF-8")?;
    Ok(format!("'{}'", text.replace('\'', "'\\''")))
}

fn wait_for_pid(ready: &Path, timeout: Duration) -> Result<u32, Box<dyn Error>> {
    let start = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(ready) {
            let pid = text
                .trim()
                .parse::<u32>()
                .map_err(|error| format!("Invalid Ghostty PID {text:?}: {error}"))?;
            return Ok(pid);
        }
        if start.elapsed() > timeout {
            return Err("Timed out waiting for Ghostty to start".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn ensure_screen_capture_access() -> Result<(), Box<dyn Error>> {
    let status = Command::new("swift")
        .args([
            "-e",
            "import CoreGraphics; exit(CGPreflightScreenCaptureAccess() ? 0 : 1)",
        ])
        .status()?;
    if !status.success() {
        return Err(
            "macOS Screen Recording permission is required to capture Ghostty. \
             Grant access in System Settings -> Privacy & Security -> Screen & System Audio Recording \
             for the terminal running `cargo xtask docs --capture`."
                .into(),
        );
    }
    Ok(())
}

fn find_ghostty_window(pid: u32, timeout: Duration) -> Result<(u32, f32, f32), Box<dyn Error>> {
    let script = format!(
        "import CoreGraphics\n\
         import Foundation\n\
         let target: Int32 = {pid}\n\
         guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] else {{ exit(1) }}\n\
         for w in list {{\n\
           let owner = (w[kCGWindowOwnerPID as String] as? Int32) ?? -1\n\
           let layer = (w[kCGWindowLayer as String] as? Int32) ?? -1\n\
           if owner == target && layer == 0, let num = w[kCGWindowNumber as String] as? UInt32, let bounds = w[kCGWindowBounds as String] as? [String: Any] {{\n\
             let width = (bounds[\"Width\"] as? Double) ?? 0\n\
             let height = (bounds[\"Height\"] as? Double) ?? 0\n\
             if width > 100 && height > 100 {{\n\
               print(\"\\(num) \\(width) \\(height)\")\n\
               exit(0)\n\
             }}\n\
           }}\n\
         }}\n\
         exit(2)\n"
    );
    let start = Instant::now();
    loop {
        let output = Command::new("swift").args(["-e", &script]).output()?;
        if output.status.success() {
            let stdout = String::from_utf8(output.stdout)?;
            let parts: Vec<_> = stdout.split_whitespace().collect();
            if parts.len() == 3 {
                let id = parts[0].parse::<u32>()?;
                let width = parts[1].parse::<f32>()?;
                let height = parts[2].parse::<f32>()?;
                return Ok((id, width, height));
            }
        }
        if start.elapsed() > timeout {
            return Err(format!("Timed out waiting for Ghostty window (pid {pid})").into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}
