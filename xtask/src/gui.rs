use gv_viewer::layout::{AreaKind, PanelSpec};
use serde::Deserialize;
use std::{collections::HashMap, error::Error, fmt::Write, fs, path::Path, process::Command};

pub fn capture(output: &Path) -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let files = [
        "test/output/HG002.GRCh38.300x_chr20.bam",
        "test/output/HG002_GRCh38_1_22_v4.2.1_benchmark.vcf.gz",
        "doc/dev/data/promoter.bed",
    ];
    for file in files {
        fs::File::open(root.join(file)).map_err(|error| format!("{file}: {error}"))?;
    }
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
        .args(["-g", "hg38", "-r", "chr20:2652689"])
        .args(files)
        .status()?;
    if !status.success() {
        return Err(format!("GUI capture: {status}").into());
    }
    Ok(())
}

#[derive(Deserialize)]
struct Layout {
    width: f32,
    height: f32,
    sidebar_width: f32,
    areas: Vec<Area>,
}

#[derive(Deserialize)]
struct Area {
    kind: AreaKind,
    bounds: [f32; 4],
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn render(root: &Path) -> Result<String, Box<dyn Error>> {
    let Layout {
        width,
        height,
        sidebar_width,
        areas,
    } = serde_json::from_slice(&fs::read(root.join("overview.json"))?)?;
    let png = fs::read(root.join("overview.png"))?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n")
        || png.len() < 24
        || png[16..20] != ((width * 2.) as u32).to_be_bytes()
        || png[20..24] != ((height * 2.) as u32).to_be_bytes()
    {
        return Err("Invalid GUI capture".into());
    }
    let mut expected: HashMap<_, _> = AreaKind::ALL
        .iter()
        .filter_map(|&kind| Some((kind, kind.panel_spec()?)))
        .collect();
    let mut panels = vec![(PanelSpec::SIDEBAR, [0., 0., sidebar_width, height])];
    for area in areas {
        let spec = expected
            .remove(&area.kind)
            .ok_or_else(|| format!("Unexpected or duplicate GUI region {:?}", area.kind))?;
        panels.push((spec, area.bounds));
    }
    if let Some(kind) = expected.keys().next() {
        return Err(format!("Missing GUI region {kind:?}").into());
    }
    let mut html = format!(
        r#"<div class="gui-tour">
<img src="../generated/gui/overview.png" width="{width}" height="{height}" alt="The window">
"#,
    );
    for (i, (PanelSpec { title, description }, [x, y, w, h])) in panels.into_iter().enumerate() {
        if x < 0. || y < 0. || w <= 0. || h <= 0. || x + w > width || y + h > height {
            return Err(format!("Invalid GUI region {title}").into());
        }
        let title = escape(title);
        let n = i + 1;
        let left = x / width * 100.;
        let top = y / width * 100.;
        let span = w / width * 100.;
        let depth = h / width * 100.;
        write!(
            html,
            r#"<button type="button"><span class="gui-region" aria-hidden="true" style="left:{left:.4}%;top:{top:.4}cqw;width:{span:.4}%;height:{depth:.4}cqw"><b>{n}</b></span><b>{n}</b><span><strong>{title}</strong>"#
        )?;
        if let Some(text) = description {
            write!(html, " {}", escape(text))?;
        }
        html.push_str("</span></button>\n");
    }
    html.push_str("</div>\n");
    Ok(html)
}
