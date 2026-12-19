//! HATCH, GRADIENT, BOUNDARY, REGION: boundaries from pick points or selected closed objects.
//! HATCHGENERATEBOUNDARY: polylines around existing hatches.

mod arcs;
mod assoc;
mod boundary;
mod capture;
mod create;
mod edit;
mod interactive;
mod patfile;
mod pick;
mod settings;
mod trace;

use super::machines::SelectRun;
use super::{CommandSpec, has_doc};
use interactive::HatchM;

pub(crate) use assoc::{detach, refill_erased_boundaries, update as refill_associative};
pub(super) use edit::{set_pattern, takes_pattern};
pub(crate) use patfile::pattern_named;
pub use patfile::{PatternChoice, pattern_choices, pattern_choices_in, register_drawing_patterns};
pub(super) use patfile::{drawing_lines, run_patterns};
pub use pick::{HatchPicks, PickMode};

#[cfg(test)]
mod tests;

/// HATCH's parameters, for its JSON form and its catalog entry (the same for -HATCH).
const HATCH_PARAMS: &str = "{points?: [[x,y]] (internal points) and/or handles?: [hex] (closed objects), pattern?: \"ANSI31\" (built in, or defined by patternFile | patternText), patternFile?: path to a .pat file | patternText?: its contents (shares the definitions with other drawings on success), scale? (spacing for _USER), double?: bool (perpendicular _USER lines), angle? (degrees), layer?, color?, transparency? (0-90), drawOrder?: back|front, associative? (HPASSOC), separate? (HPSEPARATE: a hatch per point/object), origin?: [x,y] (HPORIGIN) | originMode?: \"current\"|\"bottomLeft\"|\"bottomRight\"|\"topLeft\"|\"topRight\"|\"center\" (HPORIGINMODE), style?: \"normal\"|\"outer\"|\"ignore\" (HPISLANDDETECTION)} — gaps up to HPGAPTOL close";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        // An AutoLISP routine's `(command …)` call answers HATCH's published command-line questions
        // (pattern, how it is drawn, then the boundary). A person, and a script's own HATCH line,
        // get the interface's dialog, or the prompts of AutoCAD's -HATCH when it is off: a script
        // keeps picking the boundary first as it always has.
        CommandSpec::new("hatch", "Hatch...", create::run_hatch)
            .menu(&["Draw", "Hatch..."])
            .alias(&["h", "bh"])
            .params(HATCH_PARAMS)
            .interactive(|s| Ok(Box::new(HatchM::new(s, false, s.lisp_program_input())))),
        // -HATCH: the command-line form, a script's too. Its own id, so a dashed start takes its
        // prompts and never the HATCH sequence above.
        CommandSpec::new("-hatch", "Hatch", create::run_hatch)
            .alias(&["-h", "-bh"])
            .params(HATCH_PARAMS)
            .interactive(|s| Ok(Box::new(HatchM::new(s, false, false)))),
        CommandSpec::new("gradient", "Gradient...", create::run_gradient).menu(&["Draw", "Gradient..."]).alias(&["gd"]).params("{points? and/or handles?, name?: \"LINEAR\"|\"CYLINDER\"|\"CURVED\"|\"SPHERICAL\"|\"HEMISPHERICAL\" or INV… (colours swapped), color1?, color2?, angle? (degrees), centered? (default true), layer?, transparency? (0-90), drawOrder?: back|front}").interactive(|s| Ok(Box::new(HatchM::new(s, true, false)))),
        CommandSpec::new("boundary", "Boundary...", boundary::run_boundary).menu(&["Draw", "Boundary..."]).alias(&["bo", "bpoly"]).params("{points: [[x,y]]}").interactive(|_| Ok(Box::new(boundary::BoundaryM))),
        CommandSpec::new("region", "Region", boundary::run_region)
            .menu(&["Draw", "Region"])
            .alias(&["reg"])
            .params("{handles?}")
            // Typed with nothing selected it asks for objects, as in AutoCAD, rather than converting none.
            .interactive(|_| Ok(Box::new(SelectRun::new("region", "REGION")))),
        CommandSpec::new("hatchedit", "Hatch Edit", edit::run_hatchedit).menu(&["Modify", "Object", "Hatch..."]).alias(&["he", "-hatchedit"]).params("{handles?, pattern?, scale? (spacing for _USER), double?: bool (perpendicular _USER lines), angle?, gradient?: {name?, color1?, color2?, angle? (degrees), centered?} (makes or changes a gradient fill; `pattern` turns it back), associative?: bool (false unlinks; true links each loop to a closed object of the same shape, or to `boundary` objects), boundary?: [hex], addPoints?: [[x,y]], addBoundary?: [hex], removeLoops?: [zero-based index] (geometry edits require one hatch), style?, origin? | originMode?, separate?: true, recreate?: \"polyline\"|\"region\", associate?: bool (link to the recreated boundary)}").interactive(|s| Ok(Box::new(edit::HatchEditM::new(s)))),
        CommandSpec::new("hatchgenerateboundary", "Generate Boundary", edit::run_hatchgenerateboundary)
            .params("{handles?} (a closed polyline around each boundary loop of the hatches, which stay as they are) → handles")
            .interactive(|_| Ok(Box::new(SelectRun::new("hatchgenerateboundary", "HATCHGENERATEBOUNDARY")))),
        CommandSpec::new("hatch.capture", "Capture hatch tile", capture::run)
            .params("{first:[x,y], second:[x,y], name?:string} → {pattern, patternText}; capture line segments inside the tile in the active space")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("hatchpick", "Hatch Pick", pick::run_hatchpick)
            .params("{points?: [[x,y]] (internal points), handles?: [hex] (closed objects)} (typed: Points, Objects, oRigin or Hatch, then the picks): the Hatch and Gradient dialog's picks, kept in the session; changes nothing")
            .enabled(has_doc)
            .noundo()
            .interactive(|_| Ok(Box::new(pick::HatchPickM::default()))),
    ]
}
