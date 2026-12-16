# Building the interactive GUI overview

The first section of [Quick start](../src/getting_started/quickstart.md) includes a generated HTML fragment. The reader loads one PNG and the book stylesheet. All genomic data processing happens during capture.

## Build and preview

Run these commands from the workspace root. Pick the generation command that matches the change.

| Change | Command |
| --- | --- |
| Data, locus, zoom, window size, layout, or painting | `cargo xtask docs --capture` |
| Panel text or generated markup | `cargo xtask docs` |
| CSS or surrounding Markdown | `mdbook build doc` |

After generation, run `cargo xtask docs --check` and `mdbook build doc`. Open `doc/book/getting_started/quickstart.html`. Hover a panel, hover its numbered description, and tab through the list. Check the narrow tracks again at phone width.

```mermaid
flowchart TD
    Command["cargo xtask docs"] --> Capture{"--capture?"}
    Capture -->|Yes| Inputs["Check the BAM, VCF, and BED paths"]
    Inputs --> Example["Run the tgv-gui capture example"]
    Example --> PNG["overview.png"]
    Example --> JSON["overview.json"]
    Capture -->|No| Saved["Use the saved image and layout"]
    Saved --> Render["xtask GUI renderer"]
    PNG --> Render
    JSON --> Render
    Areas["layout_areas!"] --> Types["Viewer AreaType"]
    Types -->|derive| Kind["AreaKind"]
    Kind --> Example
    Kind --> Help["Viewer panel specifications"]
    Help --> Render
    Render --> Check{"--check?"}
    Check -->|Yes| Compare["Compare with committed HTML"]
    Check -->|No| Write["Write overview.html"]
    Write --> Book["mdBook includes the fragment in Quick start"]
    CSS["doc/theme/custom.css"] --> Book
```

Keep the three files in `doc/src/generated/gui/` together. The check reads the PNG signature and dimensions, checks for one area of each annotated kind and valid bounds, and compares the generated HTML byte for byte. It does not render a new frame or detect a different image of the same size. Capture and check are mutually exclusive. Regular documentation builds and CI can use the saved files without the HG002 dataset or a GPU.

## Capture inputs

[The capture command](../../xtask/src/gui.rs) resolves these paths against the workspace root and checks that each file opens before launching Cargo.

- `test/output/HG002.GRCh38.300x_chr20.bam` with its BAM index
- `test/output/HG002_GRCh38_1_22_v4.2.1_benchmark.vcf.gz` with its tabix index
- [The promoter BED fixture](data/promoter.bed)

The GUI loads hg38 through the usual viewer settings. Capture needs a working GPUI headless renderer and the platform font. The image can vary between macOS and Linux.

The example centers on `chr20:2652689`. The first exon of the hg38 RefSeq Select transcript `NM_006392.4` for **NOP56** spans 2,652,632–2,652,663. Read from left to right through the untranslated segment, the three coding bases at 2,652,661–2,652,663, and the first intron. The short first exon lets the demo show both the gene structure and individual base letters at the default zoom.

The BED feature comes from the [UCSC ENCODE3 cCRE track](https://genome.ucsc.edu/cgi-bin/hgTrackUi?db=hg38&g=encodeCcreCombined). The [source record for EH38E2092916](https://api.genome.ucsc.edu/getData/track?genome=hg38;track=encodeCcreCombined;chrom=chr20;start=2652679;end=2652680) classifies the interval as a promoter-like signature. This is a candidate regulatory element. Its span is chr20:2,652,680–2,652,845 in the viewer. The BED file follows the external zero-based, half-open format and uses the source description as its fourth field.

The benchmark VCF contains a six-base deletion anchored at 2,652,679, a twelve-base insertion anchored at 2,652,732, and a G-to-A SNV at 2,652,734. The VCF row shows called variants. The alignment row shows evidence from individual reads.

## How the frame is captured

```mermaid
sequenceDiagram
    participant X as xtask
    participant C as Capture example
    participant A as GUI app
    participant W as Viewer worker
    participant G as GPUI
    X->>C: Pass output path, reference, locus, and tracks
    C->>W: Spawn with viewer settings
    C->>G: Open a headless window at the GUI default size
    loop Until the frame includes all sent messages
        W-->>A: Frame with revision and track rows
        C->>G: Run pending work and draw
        G->>A: Render and resolve the layout
        opt Track width changed
            A->>W: Resize to the resolved track width
        end
        C->>A: Check failure and caught_up
    end
    C->>G: Dispatch a mouse move over a read
    G->>A: Resolve the hover text and redraw
    C->>G: Capture the painted scene
    C-->>X: Save PNG, area kinds, and bounds
```

[The capture example](../../crates/tgv-gui/examples/capture.rs) uses GPUI's platform text system and headless renderer. The first draw may send a resize because the sidebar reduces the available width. [App::caught_up](../../crates/tgv-gui/src/app.rs) compares the current frame revision with the last worker message sent. The capture loop checks for a load failure and times out after 120 seconds. The 10 ms pause between attempts limits polling.

For the quality readout, the example uses `PixelView::x` and half a base width to find the center of the base at the viewport focus. It targets the middle of the first alignment row. [Mouse handling](../../crates/tgv-gui/src/mouse.rs) finds the read and [describe_read](../../crates/gv-viewer/src/prepare/hover.rs) formats the base, stored quality, CIGAR, and mapping quality. The hover changes the message line without moving the panels. The screenshot records one hover. Moving over the web image highlights a panel but does not query other reads.

## Where the parameters come from

| Parameter | Source | How it affects the result |
| --- | --- | --- |
| Paths, order, reference, and center | [xtask/src/gui.rs](../../xtask/src/gui.rs), `capture` | Passes three files in display order, `-g hg38`, and `-r chr20:2652689`. |
| Window dimensions | [tgv-gui/src/lib.rs](../../crates/tgv-gui/src/lib.rs), `default_window_size` | The normal GUI and capture share 1280 × 820 logical pixels. |
| Genomic zoom | [viewport.rs](../../crates/gv-viewer/src/viewport.rs), `PixelScale::default` | Capture uses the GUI’s default 1× zoom. At eight logical pixels per base, [the sequence renderer](../../crates/tgv-gui/src/rendering/sequence.rs) clears its seven-pixel threshold for drawing letters. |
| Image scale | [capture.rs](../../crates/tgv-gui/examples/capture.rs), `simulate_window_scale_factor_change` | A 2× scale produces a 2560 × 1640 PNG. If this changes, update the PNG dimension check in `gui::render` too. |
| Track positions and sizes | [layout.rs](../../crates/tgv-gui/src/layout.rs), `MainLayout::resolve` | The app stores the resolved rectangles used for painting. The example reads `areas`, `window`, and `sidebar_width`. |
| Panel identities and order | [Viewer layout](../../crates/gv-viewer/src/layout.rs), `AreaType` | Strum derives `AreaKind` from the runtime enum, dropping track IDs and divider targets. The sidebar has its own width and comes first. The other markers follow the captured area order. |
| Titles and descriptions | [Viewer layout](../../crates/gv-viewer/src/layout.rs), `AreaKind::panel_spec` and `PanelSpec::SIDEBAR` | Each spec supplies a title and an optional plain-text description. Dividers and fill return `None`. |
| BED label | [BED fixture](data/promoter.bed) | The viewer paints the feature name in the screenshot. The marker shows only the panel title. |
| Marker numbers and rectangles | [xtask/src/gui.rs](../../xtask/src/gui.rs), `render` | The generator numbers the saved panels from one and writes the bounds into inline styles. |
| Marker placement, colors, and interaction | [custom.css](../theme/custom.css), `.gui-tour` and `.gui-region` | The stylesheet staggers the badges horizontally. The focus and hover selectors style the rectangle and help row together. |
| Page placement | [Quick start](../src/getting_started/quickstart.md) and [book.toml](../book.toml) | mdBook expands the include and loads the stylesheet. The image URL is relative to the rendered chapter. |

## How the rectangles scale

```mermaid
flowchart LR
    Layout["Resolved logical bounds"] --> Data["Panel, x, y, width, height"]
    Data --> Ratios["Divide all four values by window width"]
    Ratios --> Horizontal["Left and width as percentages"]
    Ratios --> Vertical["Top and height in cqw"]
    Horizontal --> Region["Positioned span inside the help button"]
    Vertical --> Region
    Region --> Highlight["Hover or keyboard focus highlights both"]
```

The image fills the grid width and keeps its intrinsic 1280:820 aspect ratio. The grid also contains the help list, so its full height changes when text wraps. A vertical percentage of that height would move the rectangles. One `cqw` equals one percent of the inline container width. Using that unit for vertical distances keeps the overlay proportional to the image alone.

For example, the track column begins at x = 174 and spans 1106 logical pixels. Its left offset is 100 × 174 / 1280 = 13.59375%. The alignment row starts at y = 110, so its top is 100 × 110 / 1280 = 8.59375cqw. With a 750 px image, that is about 64.45 px from the top. The 2× raster scale cancels out.

## Adding a panel

Add one entry to `layout_areas!` in [layout.rs](../../crates/gv-viewer/src/layout.rs). Give the variant a `title`. Omit `description` to keep the numbered marker and show only the title. When present, the description must be a string literal. Use `panel: None` for an area without a marker. The [macros](../../crates/gv-viewer/src/macros.rs) generate `AreaType`, `AreaKind::ALL`, and `AreaKind::panel_spec` from those entries. The sidebar uses `panel_spec!` directly because it sits outside the track column.

The Quick start scene expects one instance of each annotated area kind. Make the new area visible in the example and run a fresh capture. If a badge covers an important feature, adjust its CSS placement while keeping the rectangle tied to the actual layout.
