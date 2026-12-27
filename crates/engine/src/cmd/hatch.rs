//! HATCH, GRADIENT, BOUNDARY, REGION: boundaries from pick points or selected closed objects.
//! HATCHGENERATEBOUNDARY: polylines around existing hatches.

mod arcs;
mod window;
use boundary::{BoundaryM, run_boundary, run_region};
use create::{run_gradient, run_hatch};
use trace::outline_tol;
#[cfg(test)]
use trace::outlines;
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

pub(crate) use assoc::update as refill_associative;
pub(crate) use assoc::{
    MAX_NEW_CHECKED, changes_record, detach, fits_objects, recheck_traced, refill_erased_boundaries, refill_scaled, rename_traced_layers,
    retrace_copy, traced_without,
};
pub(super) use edit::{set_pattern, takes_pattern};
pub(crate) use patfile::pattern_named;
pub(super) use patfile::run_patterns;
pub use patfile::{PatternChoice, pattern_choices, pattern_choices_in, register_drawing_patterns};
pub(crate) use patfile::{drawing_lines, user_pattern};
pub(crate) fn turkish_pattern_named(d: &cadcraft_doc::Drawing, name: &str) -> Option<String> {
    let up = name.trim().to_ascii_uppercase();
    (crate::keyboard::has_turkish_i(name) && (drawing_lines(d, &up).is_some() || pattern_named(&up).is_some())).then_some(up)
}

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
        CommandSpec::new("hatch", "Hatch...", run_hatch)
            .menu(&["Draw", "Hatch..."])
            .alias(&["h", "bh"])
            .params(HATCH_PARAMS)
            .interactive(|s| Ok(Box::new(HatchM::new(s, false, s.lisp_program_input())))),
        // -HATCH: the command-line form, a script's too. Its own id, so a dashed start takes its
        // prompts and never the HATCH sequence above.
        CommandSpec::new("-hatch", "Hatch", run_hatch)
            .alias(&["-h", "-bh"])
            .params(HATCH_PARAMS)
            .interactive(|s| Ok(Box::new(HatchM::new(s, false, false)))),
        CommandSpec::new("gradient", "Gradient...", run_gradient).menu(&["Draw", "Gradient..."]).alias(&["gd"]).params("{points? and/or handles?, name?: \"LINEAR\"|\"CYLINDER\"|\"CURVED\"|\"SPHERICAL\"|\"HEMISPHERICAL\" or INV… (colours swapped), color1?, color2?, angle? (degrees), centered? (default true)}").interactive(|s| Ok(Box::new(HatchM::new(s, true, false)))),
        CommandSpec::new("boundary", "Boundary...", run_boundary).menu(&["Draw", "Boundary..."]).alias(&["bo", "bpoly", "-boundary"]).params("{points: [[x,y]]}").interactive(|_| Ok(Box::new(BoundaryM::default()))),
        CommandSpec::new("region", "Region", run_region)
            .menu(&["Draw", "Region"])
            .alias(&["reg"])
            .params("{handles?}")
            // Typed with nothing selected it asks for objects, as in AutoCAD, rather than converting none.
            .interactive(|_| Ok(Box::new(SelectRun::new("region", "REGION")))),
        CommandSpec::new("hatchedit", "Hatch Edit", edit::run_hatchedit).menu(&["Modify", "Object", "Hatch..."]).alias(&["he", "-hatchedit"]).params("{handles?, pattern?, scale?, angle?, gradient?: {name?, color1?, color2?, angle? (degrees), centered?} (makes or changes a gradient fill; `pattern` turns it back), associative?: bool (false unlinks; true links each loop to a closed object of the same shape, or to `boundary` objects), boundary?: [hex], addPoints?: [[x,y]], addBoundary?: [hex], removeLoops?: [zero-based index] (geometry edits require one hatch), style?, origin? | originMode?, separate?: true, recreate?: \"polyline\"|\"region\" (every hatch must be in the current space), associate?: bool (link to the recreated boundary)}").interactive(|s| Ok(Box::new(edit::HatchEditM::new(s)))),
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
