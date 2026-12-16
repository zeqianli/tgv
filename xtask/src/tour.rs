use gv_viewer::layout::{AreaKind, PanelSpec};
use serde::Deserialize;
use std::{collections::HashMap, error::Error, fmt::Write, fs, path::Path};

pub const CAPTURE_FILES: [&str; 3] = [
    "test/output/HG002.GRCh38.300x_chr20.bam",
    "test/output/HG002_GRCh38_1_22_v4.2.1_benchmark.vcf.gz",
    "doc/dev/data/promoter.bed",
];
pub const CAPTURE_ARGS: [&str; 4] = ["-g", "hg38", "-r", "chr20:2652689"];

pub fn verify_capture_files(root: &Path) -> Result<(), Box<dyn Error>> {
    for file in CAPTURE_FILES {
        fs::File::open(root.join(file)).map_err(|error| format!("{file}: {error}"))?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub sidebar_width: f32,
    pub areas: Vec<Area>,
}

#[derive(Deserialize)]
pub struct Area {
    pub kind: AreaKind,
    pub bounds: [f32; 4],
}

#[derive(Clone, Copy)]
pub enum Viewer {
    Gui,
    Tui,
}

impl Viewer {
    fn label(self) -> &'static str {
        match self {
            Self::Gui => "GUI",
            Self::Tui => "TUI",
        }
    }

    fn tip_prefix(self) -> &'static str {
        match self {
            Self::Gui => "gui",
            Self::Tui => "tui",
        }
    }

    fn description(self, spec: PanelSpec) -> Option<&'static str> {
        match self {
            Self::Gui => spec.gui_description,
            Self::Tui => spec.tui_description,
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn render(
    layout: Layout,
    viewer: Viewer,
    image_src: &str,
    alt: &str,
) -> Result<String, Box<dyn Error>> {
    let Layout {
        width,
        height,
        sidebar_width,
        areas,
    } = layout;
    let label = viewer.label();
    let tip_prefix = viewer.tip_prefix();
    let mut expected: HashMap<_, _> = AreaKind::ALL
        .iter()
        .filter_map(|&kind| Some((kind, kind.panel_spec()?)))
        .collect();
    let mut panels = vec![(PanelSpec::SIDEBAR, [0., 0., sidebar_width, height])];
    for area in areas {
        let spec = expected
            .remove(&area.kind)
            .ok_or_else(|| format!("Unexpected or duplicate {label} region {:?}", area.kind))?;
        panels.push((spec, area.bounds));
    }
    if let Some(kind) = expected.keys().next() {
        return Err(format!("Missing {label} region {kind:?}").into());
    }
    let mut html = format!(
        r#"<div class="viewer-tour">
<img src="{}" width="{width}" height="{height}" alt="{}">
"#,
        escape(image_src),
        escape(alt),
    );
    for (i, (spec, [x, y, w, h])) in panels.into_iter().enumerate() {
        if x < 0. || y < 0. || w <= 0. || h <= 0. || x + w > width || y + h > height {
            return Err(format!("Invalid {label} region {}", spec.title).into());
        }
        let title = escape(spec.title);
        let n = i + 1;
        let left = x / width * 100.;
        let top = y / width * 100.;
        let span = w / width * 100.;
        let depth = h / width * 100.;
        let description = viewer
            .description(spec)
            .filter(|text| !text.trim().is_empty());
        html.push_str(r#"<button type="button""#);
        if description.is_some() {
            write!(html, r#" aria-describedby="{tip_prefix}-tip-{n}""#)?;
        }
        writeln!(
            html,
            r#"><span class="viewer-region" aria-hidden="true" style="left:{left:.4}%;top:{top:.4}cqw;width:{span:.4}%;height:{depth:.4}cqw"><b>{n}</b></span><b>{n}</b><strong>{title}</strong></button>"#
        )?;
        if let Some(text) = description {
            let (side, tip_x, tip_y) = if x + w <= width / 2. {
                ("right", left + span, top + depth / 2.)
            } else if y + h / 2. < height / 2. {
                ("below", left + span / 2., top + depth)
            } else {
                ("above", left + span / 2., top)
            };
            writeln!(
                html,
                r#"<span role="tooltip" id="{tip_prefix}-tip-{n}" class="viewer-tip viewer-tip-{side}" style="left:{tip_x:.4}%;top:{tip_y:.4}cqw">{}</span>"#,
                escape(text)
            )?;
        }
    }
    html.push_str("</div>\n");
    Ok(html)
}
