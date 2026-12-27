//! Inquiry: DIST, ID, LIST, AREA, drawing inspection for agents.

mod arcs;
mod area;
mod count;
mod distance;
mod list;
mod loops;
mod measure;
mod point;
mod query;
mod regions;
mod self_check;
pub(crate) mod shapes;
mod usage;

use super::CommandSpec;
pub use area::hatch_area;
pub(super) use area::{AreaM, run_volume};
use area::{area_of, object_area, run_area};
pub(super) use distance::DistM;
use distance::run_dist;
use list::{ListM, run_list, run_status, run_time};
pub(super) use measure::fmt_d;
use measure::{fmt_area, fmt_volume};
use point::{IdM, run_id};
pub(crate) use point::{entity_z, z_at};
use query::{run_entities, run_inspect, run_texts};
use self_check::SelfCheck;

/// The inquiry commands: distances, points, listing, area, time and status, the drawing and
/// entity queries an agent reads, SHAPES, USAGE, LOOPS, COUNT and the region commands.
pub fn specs() -> Vec<CommandSpec> {
    let mut v = vec![
        CommandSpec::new("dist", "Distance", run_dist)
            .menu(&["Tools", "Inquiry", "Distance"])
            .alias(&["di"])
            .params("{p1, p2} -> {distance, angle, angleFromXY, dx, dy, dz (world), ucs: {angle, angleFromXY, dx, dy, dz} (in the frame typed points are read in: the current UCS, or the World UCS while the UCS is tilted; as the message), message}")
            .noundo()
            .transparent()
            .interactive(|_| Ok(Box::new(DistM::default()))),
        CommandSpec::new("id", "ID Point", run_id)
            .menu(&["Tools", "Inquiry", "ID Point"])
            .params("{at}")
            .noundo()
            .transparent()
            .interactive(|_| Ok(Box::new(IdM))),
        CommandSpec::new("list", "List", run_list)
            .menu(&["Tools", "Inquiry", "List"])
            .alias(&["li", "ls"])
            .params("{handles?}")
            .noundo()
            .interactive(|_| Ok(Box::new(ListM::default()))),
        CommandSpec::new("area", "Area", run_area)
            .menu(&["Tools", "Inquiry", "Area"])
            .alias(&["aa"])
            .params("{points: [[x,y],...]} | {handle}")
            .noundo()
            .interactive(|_| Ok(Box::new(AreaM::default()))),
        CommandSpec::new("time", "Time", run_time).menu(&["Tools", "Inquiry", "Time"]).noundo(),
        CommandSpec::new("status", "Status", run_status).menu(&["Tools", "Inquiry", "Status"]).noundo(),
        CommandSpec::new("drawing.inspect", "Inspect Drawing", run_inspect).params("{entities?: bool (default false; true adds up to limit entities with handles and geometry), layers?, linetypes?, textStyles?, dimStyles?, blocks?, layouts?: bool (each adds that full list), limit?: n (default 200)} → a summary: counts by type, extents, numbers of layers/styles/blocks/layouts, current layer, selection, view, undo labels, skipped records and readNotes").noundo().report_only(),
        CommandSpec::new("entities", "Query Entities", run_entities)
            .params("{type?, layer?, selected?: bool (default false; true = current selection in active space), brief?: bool (default false; true = handle, type, layer and a minimal geometry: references as block/insert/rotation/scale/{TAG: value} — a map by tag, repeated tags keep the last value, a MINSERT adds cols/rows and spacings — lines as endpoints, TEXT/MTEXT as insertion point and plain string; other kinds, polylines included, keep full geometry), window?: [[x,y],[x,y]], crossing?: bool (default true; false = entirely inside), xdata?: true | \"APP\" | [\"APP\", …] (add each entity's extended data {\"APP\": [[code, value], …]}; a name also keeps only entities carrying that application's data), limit?, offset?} → {count (all matches), returned, offset, entities (without brief, an insert's geometry.attribs[] each add effectiveLayer: the layer the attribute is on; `layer` filters the entities' own layer)}")
            .noundo(),
        CommandSpec::new("shapes", "Analyze Shapes", shapes::run).params(shapes::PARAMS).noundo().report_only(),
        CommandSpec::new("usage", "Analyze Usage", usage::run).params(usage::PARAMS).noundo(),
        CommandSpec::new("loops", "Implied Loops", loops::run).params(loops::PARAMS).noundo().report_only(),
        CommandSpec::new("texts", "Query Texts", run_texts)
            .params("{contains?: text (any case; `query` is the same filter; not both with different values), layer? (the layer reported in the row: the text's own, an attribute's effective layer), tag? (attribute tag; wildcards * ? #; comma-separated list; drops non-attributes), block? (attributes of references to this block; wildcards; comma-separated list), layout? (layout name as given: texts whose insertion point is in the model area its viewports that are on show, through their twist and clip; layer visibility is not checked; model space only), window?: [[x,y],[x,y]] (by insertion point), limit? (default 200), offset?} → {count (all matches), returned, offset, texts: [{handle, type, layer (an attribute's own: its definition's unless set), text, at, height, rotation (degrees), style, tag? (attributes)}]}: the readable text of TEXT, MTEXT (formatting removed), block attributes and multileaders")
            .noundo(),
        CommandSpec::new("countlist", "Count List", count::run_countlist)
            .params("{space?: all (default)|current|model|<layout>, nested?: bool} → per-block counts, as COUNT")
            .noundo(),
        CommandSpec::new("counttable", "Count Table", count::run_counttable)
            .params("{at: [x,y], space?: current (default)|model|all|<layout>, nested?: bool} → {handle}: a table of the block counts")
            .interactive(|_| Ok(count::table_machine())),
        CommandSpec::new("count", "Count", count::run_count)
            .menu(&["Tools", "Count"])
            .params(count::PARAMS)
            .interactive(|_| Ok(count::machine()))
            .noundo(),
    ];
    v.extend(regions::specs());
    v
}
