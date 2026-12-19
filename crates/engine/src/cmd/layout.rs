//! Layouts, paper-space viewports, page setup and plotting: LAYOUT (new/delete/rename/copy/saveas),
//! MVIEW / VPORTS, viewport scale/lock/layer settings, PAGESETUP / -PAGESETUP, PLOT / -PLOT and
//! EXPORTPDF.
//!
//! Plotting goes through the host's [`super::file::IoHooks::plot`] hook so the engine stays
//! I/O-agnostic.

use serde_json::json;

use super::CommandSpec;
use pagesetup::run_pagesetup;
use prompts::{NewLayoutAreaM, NewLayoutM};
use tabs::{run_copy, run_delete, run_layout, run_list, run_new, run_rename};
use viewport_ops::{run_mspace, run_mview_n, run_pspace, run_viewport_set};
use viewports::{MviewM, run_mview};

mod pagesetup;
mod params;
mod plot;
mod plot_prompts;
mod plotstyle;
mod prompts;
/// LAYOUT SAveas: a layout written as a drawing template.
mod saveas;
mod tabs;
mod viewport_ops;
mod viewports;
/// VPLAYER's command-line prompts.
mod vplayer;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("layout", "Layout", run_layout)
            .alias(&["lo"])
            .params("{option: new|copy|delete|rename|saveas|set|list, name?, to?, path? (saveas)} (typed LAYOUT / -LAYOUT: option prompts)")
            .interactive(|_| Ok(Box::new(prompts::LayoutM::default()))),
        CommandSpec::new("layout.new", "New Layout", run_new)
            .menu(&["Insert", "Layout", "New Layout"])
            .params("{name?, viewport?: bool (default LAYOUTCREATEVIEWPORT or true with window), window?: [[x1,y1],[x2,y2]] (the model area the viewport shows; default the model extents)} → {name, viewport} (typed: asks the name only; LAYOUT.NEWAREA also asks the area)")
            .interactive(|_| Ok(Box::new(NewLayoutM))),
        CommandSpec::new("layout.newarea", "New Layout from Area...", run_new)
            .menu(&["Insert", "Layout", "New Layout from Area..."])
            .params("{name?, viewport?: bool (default LAYOUTCREATEVIEWPORT or true with window), window?: [[x1,y1],[x2,y2]] (the model area the viewport shows; default the model extents)} → {name, viewport} (typed: asks the name, then the area)")
            .interactive(|_| Ok(Box::new(NewLayoutAreaM::default()))),
        CommandSpec::new("layout.delete", "Delete Layout", run_delete).params("{name}"),
        CommandSpec::new("layout.rename", "Rename Layout", run_rename).params("{from?: current layout, to}"),
        CommandSpec::new("layout.copy", "Copy Layout", run_copy).params("{from, to?}"),
        CommandSpec::new("layout.list", "List Layouts", run_list).params("→ [{name, tabOrder, page, viewports}]").noundo(),
        CommandSpec::new("layout.saveas", "Save Layout as Template", saveas::run_saveas)
            .params("{name?: layout (default: the current layout, else the first tab), path: .dwt (or .dwg, .dxf; no extension adds .dwt)} → {name, path, bytes, notSaved?, warnings?}")
            .noundo(),
        CommandSpec::new("mview", "Viewports", run_mview)
            .alias(&["mv"])
            .params(
                "{option?: fit|polygonal|object|on|off|lock|restore, p1?, p2? (default: printable area), count?: 1-4, arrangement?: vertical|horizontal|left|right|above|below, points?: [[x,y]…] + bulges? (polygonal), object? (closed object to clip by), handles? + locked? (on/off/lock), name? (restore: a model space viewport configuration, default *Active; its viewports fill p1-p2 or the printable area), layout?}",
            )
            .interactive(|_| Ok(Box::new(MviewM::new(1, true)))),
        CommandSpec::new("mview.polygonal", "Polygonal Viewport", |s, p| run_mview(s, &viewports::with(p.clone(), "option", json!("polygonal"))))
            .menu(&["View", "Viewports", "Polygonal Viewport"])
            .params("{points: [[x,y]…] (at least three), bulges?, layout?}")
            .interactive(|_| Ok(Box::new(MviewM::polygonal()))),
        CommandSpec::new("vpclip", "Clip Viewport", viewports::run_vpclip)
            .menu(&["Modify", "Clip", "Viewport"])
            .params("{handle?: viewport (default: selected or active), object?: closed object | points?: [[x,y]…] + bulges?, delete?: bool, layout?}")
            .interactive(|_| Ok(Box::new(viewports::VpclipM::default()))),
        CommandSpec::new("vports", "New Viewports...", run_mview)
            .menu(&["View", "Viewports", "New Viewports..."])
            .params("{count?: 1-4, arrangement?, p1?, p2?, layout?} (typed in the Model tab: tiled viewports; their JSON form is -vports)")
            .interactive(|s| Ok(super::view::model_vports(s, None).unwrap_or_else(|| Box::new(MviewM::new(1, true))))),
        CommandSpec::new("vports.1", "1 Viewport", |s, p| run_mview_n(s, p, 1))
            .menu(&["View", "Viewports", "1 Viewport"])
            .params("{p1?, p2?, layout?}")
            .interactive(|s| Ok(super::view::model_vports(s, Some(1)).unwrap_or_else(|| Box::new(MviewM::new(1, false))))),
        CommandSpec::new("vports.2", "2 Viewports", |s, p| run_mview_n(s, p, 2))
            .menu(&["View", "Viewports", "2 Viewports"])
            .params("{p1?, p2?, arrangement?: vertical|horizontal, layout?}")
            .interactive(|s| Ok(super::view::model_vports(s, Some(2)).unwrap_or_else(|| Box::new(MviewM::new(2, false))))),
        CommandSpec::new("vports.3", "3 Viewports", |s, p| run_mview_n(s, p, 3))
            .menu(&["View", "Viewports", "3 Viewports"])
            .params("{p1?, p2?, arrangement?: right|left|above|below|vertical|horizontal, layout?}")
            .interactive(|s| Ok(super::view::model_vports(s, Some(3)).unwrap_or_else(|| Box::new(MviewM::new(3, false))))),
        CommandSpec::new("vports.4", "4 Viewports", |s, p| run_mview_n(s, p, 4))
            .menu(&["View", "Viewports", "4 Viewports"])
            .params("{p1?, p2?, layout?}")
            .interactive(|s| Ok(super::view::model_vports(s, Some(4)).unwrap_or_else(|| Box::new(MviewM::new(4, false))))),
        CommandSpec::new("viewport.set", "Viewport Properties", run_viewport_set).params(
            "{handle? (default: selected viewports), scale?: paper units per model unit | \"1:50\", viewHeight?, center?: [x,y], locked?, freeze?: [layer], thaw?: [layer], colors?: {layer: color | null}}",
        ),
        CommandSpec::new("vplayer", "Viewport Layer Freeze", run_viewport_set)
            .params("{handle?, freeze?: [layer], thaw?: [layer], colors?: {layer: color (\"red\" | 1..255 | \"r,g,b\") | null to clear}} (typed: option prompts)")
            .interactive(|_| Ok(Box::new(vplayer::VplayerM::default()))),
        CommandSpec::new("pagesetup", "Page Setup Manager...", run_pagesetup)
            .menu(&["File", "Page Setup Manager..."])
            .params(
                "{layout?: current, device?: plotter name (PLOTTERMANAGER) | \"None\", paper?: the device's paper | \"A4\"|\"A3\"|\"Letter\"|\"ANSI B\"|\"B4 (JIS)\"|\"Japanese Postcard\"|…, width?, height? (mm), landscape?, paperUnits?: \"mm\"|\"inches\" (one paper-space unit on the layout), margins?: [l,b,r,t] mm, lineweights?, plotArea?, scale?, scaleToFit?, center?, plotStyleTable?: \"monochrome.ctb\"|\"grayscale.ctb\"|\"default.ctb\"|\"None\"|…, displayPlotStyles?: bool, plotTransparency?: bool}; layout \"Model\" keeps only plotStyleTable",
            ),
        // PLOT and EXPORTPDF are undoable for what a plot keeps in the drawing (a folder table's
        // copy, Model's table); a plot that changes nothing leaves no undo step.
        CommandSpec::new("plot", "Print...", |s, p| plot::run(s, p, "plot"))
            .menu(&["File", "Print..."])
            .key("Cmd+P")
            .alias(&["print"])
            .params("{path? (else returns base64 `data`), layout?: current|\"Model\", device?: \"CADCraft PDF\"|\"CADCraft PNG\"|\"CADCraft SVG\" | a plotter from PLOTTERMANAGER | a system printer (named here and with no `path`: then printed, `copies`?: 1..999, one sheet, and the reply is the `job`; a layout's printer, or a `path`, writes the PDF) | \"None\" (default: a layout's page setup device; Model, or \"None\": no device, PDF; a device sets the output format and the papers), paper?: the device's paper (default: a layout keeps its page setup's; Model takes the device's default), landscape?, fit?: bool, scale?: number | \"1:50\", center?: bool (Model, default true), offset?: [x,y] mm (Model, when center is false; each within ±100000), lineweights?: bool, plotTransparency?: bool (default: the page setup's; PLOTTRANSPARENCYOVERRIDE 0/2 overrides it), plotArea?: extents|display|limits|window (Model) | layout, window?: [[x1,y1],[x2,y2]]} (typed or from the menu: the Plot dialog)"),
        CommandSpec::new("-pagesetup", "Page Setup Manager...", run_pagesetup)
            .params("as PAGESETUP (typed: asks the layout, then each page setup option in turn, and stores the answers)")
            .interactive(|_| Ok(Box::new(plot_prompts::PlotM::page_setup()))),
        CommandSpec::new("-plot", "Print...", |s, p| plot::run(s, p, "plot"))
            .params("as PLOT (typed: asks for a detailed configuration or not, the plot options, the output file, whether to save them to the page setup, then plots)")
            .interactive(|_| Ok(Box::new(plot_prompts::PlotM::plot()))),
        CommandSpec::new("exportpdf", "Export to PDF...", |s, p| plot::run(s, p, "exportpdf"))
            .menu(&["File", "Export to PDF..."])
            .params("{path? (else returns base64 `data`), layout?, device? (its papers; the output stays PDF), paper?, landscape?, fit?, scale?, center?: bool (Model, default true), offset?: [x,y] mm (Model, when center is false; each within ±100000), lineweights?, plotTransparency?, plotArea?, window?} (as PLOT)"),
        CommandSpec::new("mspace", "Model Space (in viewport)", run_mspace)
            .alias(&["ms"])
            .params("{handle?: viewport, at?: [x,y] paper point inside a viewport} (default: the last active or first viewport)")
            .noundo(),
        CommandSpec::new("pspace", "Paper Space", run_pspace).alias(&["ps"]).noundo(),
    ]
    .into_iter()
    .chain(plotstyle::specs())
    .chain(super::plotters::specs())
    .collect()
}

#[cfg(test)]
mod tests;
