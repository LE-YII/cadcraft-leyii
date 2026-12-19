//! Block command registration and the entry points shared with other engine modules.
mod attdef;
pub(crate) mod attedit;
mod attin;
mod attribs;
mod battman;
pub(crate) mod bedit;
mod blockreplace;
mod burst;
mod catalog;
mod definition;
mod description;
mod dyngrip;
mod extract;
mod insert;
mod insert_file;
pub(crate) mod library;
pub(in crate::cmd) mod purge;
pub(crate) mod refedit;
pub(in crate::cmd) mod references;
mod wblock;
mod wblock_pick;
mod xclip;
pub(crate) mod xref;

use super::{CommandSpec, has_doc};
use attdef::run_attdef;
pub(crate) use attribs::object_attribs;
pub(super) use attribs::object_attribs_mut;
use catalog::{run_blockspalette, run_dynamic, run_list, run_reference, run_reference_set};
use definition::{BlockM, run_base, run_block, run_dash_block};
use insert::{InsertM, run_insert, run_minsert};
pub(crate) use insert::{insert, insert_with};
pub(crate) use references::references_block;
pub use wblock_pick::WblockPicks;
use wblock_pick::{WblockPickM, run_wblockpick};

pub(crate) fn valid_block_name(n: &str) -> bool {
    !n.trim().is_empty() && n.len() <= 255 && !n.starts_with('*') && !n.chars().any(|c| "<>/\\\":;?*|,=`".contains(c))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("block", "Make...", run_block)
            .menu(&["Draw", "Block", "Make..."])
            .alias(&["b", "bmake"])
            .params("{name, base: [x,y], handles?, keep?: \"convert\"|\"retain\"|\"delete\" (default \"convert\"), description? (up to 255 characters, one line), annotative?}")
            .interactive(|_| Ok(Box::new(BlockM::default()))),
        // -BLOCK erases the selected objects once the block is defined.
        CommandSpec::new("-block", "Create Block", run_dash_block)
            .alias(&["-b"])
            .params("{name, base: [x,y], handles?, keep?: \"delete\"|\"retain\"|\"convert\" (default \"delete\"), description? (up to 255 characters, one line)}")
            .interactive(|_| Ok(Box::new(BlockM::dash()))),
        CommandSpec::new("insert", "Block...", run_insert)
            .menu(&["Insert", "Block..."])
            .alias(&["i", "-insert", "ddinsert"])
            .params("{name (\"*NAME\": exploded), file?: DXF/DWG path (defines or redefines block `name`, default the file name, from its model space; base point $INSBASE), at: [x,y], scale?: number | [x, y], rotation? (degrees), basePoint?: [x,y] (block coordinates), attribs?: {TAG: value}, explode?: bool}")
            .interactive(|s| Ok(Box::new(InsertM::single(s)))),
        CommandSpec::new("blockspalette", "Blocks Palette", run_blockspalette)
            .params("{references?: bool (default true; counting reads every object)} → {blocks: [{name, description, references?}], truncated} (the app opens the Blocks palette instead)")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("minsert", "Multiple Insert", run_minsert)
            .params("{name, file?: DXF/DWG path (as INSERT), at: [x,y], scale?: number | [x, y], rotation? (degrees), basePoint?: [x,y], attribs?: {TAG: value}, rows?: 1..32767 (default 1), columns?: 1..32767 (default 1), rowSpacing?, columnSpacing? (along the reference's own axes, not scaled with it)}")
            .interactive(|s| Ok(Box::new(InsertM::multiple(s)))),
        CommandSpec::new("attdef", "Define Attributes...", run_attdef)
            .menu(&["Draw", "Block", "Define Attributes..."])
            .alias(&["att", "-attdef"])
            .params("{tag, prompt?, default?, at, height?, invisible?, justify?: L|C|R|M|TL|TC|TR|ML|MC|MR|BL|BC|BR, style? (default the current text style)}")
            .interactive(|_| Ok(Box::new(attdef::AttdefM::default()))),
        attedit::attedit_spec(),
        attedit::dash_attedit_spec(),
        wblock::wblock_spec(),
        wblock::dash_wblock_spec(),
        CommandSpec::new("wblockpick", "Write Block Pick", run_wblockpick)
            .params("{mode: \"objects\"|\"base\"}")
            .interactive(|_| Ok(Box::new(WblockPickM::default()))),
        CommandSpec::new("base", "Base", run_base).menu(&["Draw", "Block", "Base"]).params("{at: [x,y]}"),
        CommandSpec::new("blocks.dynamic", "Dynamic Block Data", run_dynamic)
            .params("{name (a block, or \"*Model_Space\" for a drawing that is a dynamic block's own)} → {parameters, actions, other} | null (not a dynamic block)")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("blocks.reference", "Dynamic Block Reference", run_reference)
            .params("{handle (a block reference)} → {definition, values (by parameter graph id), properties: [{name, value, choices}]} | null (not a dynamic block reference)")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("blocks.reference.set", "Set Dynamic Property", run_reference_set)
            .params("{handle (a dynamic block reference), name (a custom property as Properties names it: a visibility state, a lookup, a distance, \"Position1 X\", an angle or a flip state), value (lengths in drawing units, angles in degrees; a flip state by name or 0/1)} → {properties}")
            .enabled(has_doc),
        CommandSpec::new("blocks.reference.grips", "Dynamic Block Grips", dyngrip::run_grips)
            .params("{handle} → [{node, part: base|end|at|basex-endy|basey-endx, shape: linear|point|list|rotation|flip, at: [x,y], dir: [x,y], property, choices?}] (empty: not a dynamic block reference)")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("blocks.reference.grip", "Drag Dynamic Grip", dyngrip::run_grip)
            .params("{handle, node (the parameter's graph id), part: base|end|at|basex-endy|basey-endx, to: [x,y] (drawing coordinates)} → {properties}: a distance's arrow changes the distance (snapped to its values), a position's square moves it, a rotation's circle turns its angle, a polar or XY parameter's squares move its base, end or corners")
            .enabled(has_doc),
        CommandSpec::new("purge", "Purge", purge::run)
            .alias(&["pu", "-purge"])
            .params("{type?: all|blocks|dimstyles|groups|layers|linetypes|mleaderstyles|tablestyles|textstyles|zerolength|emptytext (default all: every named type), names?: \"A*,B\" (default *)} → purged")
            .interactive(|_| Ok(Box::new(purge::PurgeM::default()))),
        CommandSpec::new("blocks.list", "List Blocks", run_list).enabled(has_doc).noundo(),
        battman::battman_spec(),
        attribs::attdisp_spec(),
        attribs::attsync_spec(),
        burst::burst_spec(),
        blockreplace::blockreplace_spec(),
        extract::dataextraction_spec(),
        extract::eattext_spec(),
        extract::attout_spec(),
        attin::attin_spec(),
        description::description_spec(),
    ]
    .into_iter()
    .chain(attribs::attdisp_menu_specs())
    .chain(xref::specs())
    .chain(library::specs())
    .chain(refedit::specs())
    .chain(xclip::specs())
    .chain(bedit::specs())
    .collect()
}
