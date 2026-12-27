//! End-to-end hatch command tests, including LISP, scripts and DXF round trips.
use super::settings::HatchSettings;
use super::trace::join_collinear;
use super::{pattern_choices, specs};
use crate::{Input, Picker, Session};
use cadcraft_color::Color;
use cadcraft_doc::library::MIN_HATCH_PATTERN_SCALE;
use cadcraft_doc::{EntityKind, Handle, Hatch, HatchLoop, Space};
use cadcraft_geom::{Bounds2, PolyVertex, Polyline, Vec2, point_in_polygon};
use serde_json::{Value, json};

/// The drawing's only hatch and its handle (hatches go to the back of the draw order, so not the last entity).
fn only_hatch(s: &Session) -> (String, Hatch) {
    let d = s.doc().unwrap();
    d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some((e.handle.hex(), h.clone())) } else { None }).unwrap()
}

/// How many hatches the drawing has.
fn hatch_count(s: &Session) -> usize {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Hatch(_))).count()
}

/// The closed 4000 × 2000 polyline the older LISP routines draw before they hatch it.
fn lisp_rectangle(s: &mut Session) {
    s.cmdline("(command \"_.pline\" '(0 0) '(4000 0) '(4000 2000) '(0 2000) \"_c\")").unwrap();
}

#[test]
fn hatchedit_pattern_replaces_gradient() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("gradient", &json!({ "points": [[5, 5]], "color1": "1", "color2": "3" })).unwrap();
    let (h, hatch) = only_hatch(&s);
    assert!(hatch.gradient.is_some());
    // Scale-only and angle-only edits keep the gradient.
    s.execute("hatchedit", &json!({ "handles": [h.clone()], "scale": 2, "angle": 30 })).unwrap();
    assert!(only_hatch(&s).1.gradient.is_some());
    s.execute("hatchedit", &json!({ "handles": [h], "pattern": "ANSI31" })).unwrap();
    let hatch = only_hatch(&s).1;
    assert_eq!(hatch.pattern, "ANSI31");
    assert!(!hatch.solid);
    assert!(hatch.gradient.is_none());
}

#[test]
fn hatchedit_solid_replaces_gradient() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("gradient", &json!({ "points": [[5, 5]], "color1": "1", "color2": "3" })).unwrap();
    let (h, before) = only_hatch(&s);
    assert!(before.gradient.is_some());
    s.execute("hatchedit", &json!({ "handles": [h.clone()], "pattern": "SOLID" })).unwrap();
    let (h2, hatch) = only_hatch(&s);
    assert_eq!(h2, h);
    assert!(hatch.solid);
    assert!(hatch.gradient.is_none(), "SOLID is a plain fill, not the gradient");
    assert_eq!(hatch.loops, before.loops);
}

#[test]
fn the_pattern_picker_is_offered_and_its_choice_sets_the_pattern() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.start("hatch").unwrap();
    let picker = s.current_prompt().and_then(|p| p.picker);
    assert_eq!(picker, Some(Picker::HatchPattern(HatchSettings::from(&s, &Value::Null, false).pattern)));
    // A choice made in the picker while boundaries are picked.
    s.input(Input::Text("AR-CONC".into())).unwrap();
    assert_eq!(s.current_prompt().and_then(|p| p.picker), Some(Picker::HatchPattern("AR-CONC".into())));
    // And at the pattern prompt.
    s.input(Input::Keyword("Pattern".into())).unwrap();
    assert!(s.current_prompt().unwrap().picker.is_some());
    s.input(Input::Text("BRICK".into())).unwrap();
    // Its scale and angle follow; Enter keeps them.
    s.input(Input::Enter).unwrap();
    s.input(Input::Enter).unwrap();
    s.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    s.input(Input::Enter).unwrap();
    assert_eq!(only_hatch(&s).1.pattern, "BRICK");
    // An unknown name keeps the pattern.
    s.start("hatch").unwrap();
    s.input(Input::Text("NO-SUCH".into())).unwrap();
    assert_eq!(s.current_prompt().and_then(|p| p.picker), Some(Picker::HatchPattern("BRICK".into())));
    // GRADIENT offers no pattern picker.
    s.cancel();
    s.start("gradient").unwrap();
    assert!(s.current_prompt().unwrap().picker.is_none());
}

/// -HATCH's Properties as AutoCAD 2024 takes them from AutoLISP's `command` (accoreconsole, the
/// hatch read back with `entget`): a pattern name, then its scale and angle (Enter keeps them);
/// Solid (`S`, `_S` or SOLID) asks neither; an unknown name is asked again.
#[test]
fn hatch_properties_ask_pattern_scale_and_angle_as_autocad() {
    // (properties given, pattern, solid, scale, angle in degrees)
    let cases: [(&str, &str, bool, f64, f64); 7] = [
        ("\"ANSI31\" 2 45 \"_S\" (entlast) \"\"", "ANSI31", false, 2.0, 45.0),
        ("\"_S\" \"_S\" (entlast) \"\"", "SOLID", true, 1.0, 0.0),
        ("\"ANSI37\" 0.5 30 '(5.0 5.0)", "ANSI37", false, 0.5, 30.0),
        ("\"ANSI31\" \"\" \"\" '(5.0 5.0)", "ANSI31", false, 1.0, 0.0),
        ("\"S\" '(5.0 5.0)", "SOLID", true, 1.0, 0.0),
        ("\"SOLID\" '(5.0 5.0)", "SOLID", true, 1.0, 0.0),
        ("\"XYZ\" \"ANSI31\" 1 0 '(5.0 5.0)", "ANSI31", false, 1.0, 0.0),
    ];
    for (props, pattern, solid, scale, angle) in cases {
        let mut s = Session::new();
        s.execute("circle", &json!({ "center": [20, 15], "radius": 8 })).unwrap();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [40, 30] })).unwrap();
        s.cmdline("(setvar \"HPNAME\" \"ANSI31\")").unwrap();
        s.cmdline("(setvar \"HPSCALE\" 1.0)").unwrap();
        s.cmdline("(setvar \"HPANG\" 0.0)").unwrap();
        s.cmdline(&format!("(command \"_.-HATCH\" \"_P\" {props} \"\")")).unwrap();
        assert!(s.running.is_none(), "{props}: {}", s.prompt_text());
        let h = only_hatch(&s).1;
        assert!(
            h.pattern == pattern && h.solid == solid && (h.scale - scale).abs() < 1e-12 && (h.angle - angle.to_radians()).abs() < 1e-12,
            "{props}: {} {} {} {}",
            h.pattern,
            h.solid,
            h.scale,
            h.angle.to_degrees()
        );
    }
    // An object (an entity name from LISP) answers none of these prompts: each is asked again.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [40, 30] })).unwrap();
    let h = s.doc().unwrap().model.handles()[0];
    s.cmdline("(command \"_.-HATCH\" \"_P\")").unwrap();
    s.input(crate::Input::Pick(vec![h])).unwrap();
    assert!(s.prompt_text().contains("Enter a pattern name"), "{}", s.prompt_text());
    s.cmdline("ANSI31").unwrap();
    s.input(crate::Input::Pick(vec![h])).unwrap();
    assert!(s.prompt_text().contains("Specify a scale for the hatch pattern"), "{}", s.prompt_text());
    s.cancel();
}

/// HATCH started by a LISP routine takes the published command-line answers in order: the
/// pattern name, its scale and angle, then the boundary objects (issue #3498).
#[test]
fn lisp_hatch_takes_pattern_scale_and_angle_then_the_objects() {
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.cmdline("(command \"_.hatch\" \"dots\" 50 0 \"_l\" \"\")").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(hatch_count(&s), 1);
    let h = only_hatch(&s).1;
    assert_eq!((h.pattern.as_str(), h.loops.len()), ("DOTS", 1));
    assert!((h.scale - 50.0).abs() < 1e-9, "{}", h.scale);
    assert!(h.angle.abs() < 1e-12, "{}", h.angle);
}

/// The user-defined answer (U) asks for the lines' angle, their spacing and whether to double
/// them, as AutoCAD's HATCH does, and makes one hatch of the selection.
#[test]
fn lisp_user_defined_hatch_takes_angle_spacing_and_double() {
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.cmdline("(command \"_.hatch\" \"_u\" 45 100 \"_n\" \"_l\" \"\")").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(hatch_count(&s), 1);
    let h = only_hatch(&s).1;
    assert_eq!(h.pattern, cadcraft_doc::library::USER_PATTERN);
    assert!(!h.solid);
    assert!((h.angle - 45f64.to_radians()).abs() < 1e-12, "{}", h.angle);
    assert!((h.scale - 100.0).abs() < 1e-9, "{}", h.scale);
    assert_eq!(h.pattern_lines.len(), 1, "not doubled");
    let absolute = h.pattern_lines[0].angle + h.angle.to_degrees();
    assert!((absolute - 45.0).abs() < 1e-9, "lines at {absolute} degrees");
}

/// A doubled user-defined hatch has a second family of lines at right angles to the first.
#[test]
fn a_doubled_user_defined_hatch_has_a_second_family_at_right_angles() {
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.cmdline("(command \"_.hatch\" \"_u\" 45 100 \"_y\" \"_l\" \"\")").unwrap();
    let h = only_hatch(&s).1;
    assert_eq!(h.pattern_lines.len(), 2, "double hatch area: two families");
    let absolute = |i: usize| h.pattern_lines[i].angle + h.angle.to_degrees();
    assert!((absolute(1) - absolute(0) - 90.0).abs() < 1e-9, "{} and {}", absolute(0), absolute(1));
}

/// Enter at each question takes its default: the current pattern, scale and angle (the
/// user-defined form's angle, spacing and double flag too).
#[test]
fn lisp_hatch_enter_takes_the_current_values() {
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.cmdline("(command \"_.hatch\" \"\" \"\" \"\" \"_l\" \"\")").unwrap();
    let h = only_hatch(&s).1;
    assert_eq!((h.pattern.as_str(), h.scale, h.angle), ("ANSI31", 1.0, 0.0));

    // The user-defined questions too: ANSI31 is replaced, the current angle and spacing kept,
    // and "Double hatch area?" defaults to No.
    s.cmdline("(command \"_.hatch\" \"_u\" \"\" \"\" \"\" \"_l\" \"\")").unwrap();
    let h = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None })
        .find(|h| h.pattern == cadcraft_doc::library::USER_PATTERN)
        .unwrap();
    assert_eq!(h.pattern, cadcraft_doc::library::USER_PATTERN);
    assert!((h.scale - 1.0).abs() < 1e-12 && h.angle.abs() < 1e-12, "{} {}", h.scale, h.angle);
    assert_eq!(h.pattern_lines.len(), 1, "not doubled");
}

#[test]
fn lisp_user_hatch_reads_spacing_and_double_across_drawings() {
    let mut s = Session::new();
    s.cmdline("(setvar \"HPSPACE\" 12.5)").unwrap();
    s.cmdline("(setvar \"HPDOUBLE\" 1.0)").unwrap();
    s.new_drawing(false);
    lisp_rectangle(&mut s);

    s.cmdline("(command \"_.hatch\" \"_u\" \"\" \"\")").unwrap();
    assert!(s.prompt_text().ends_with("<Y>:"), "{}", s.prompt_text());
    for answer in ["", "_l", ""] {
        s.cmdline(answer).unwrap();
    }
    let h = only_hatch(&s).1;
    assert_eq!((h.scale, h.pattern_lines.len()), (12.5, 2));
}

#[test]
fn lisp_user_hatch_answers_leave_named_scale_unchanged() {
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.cmdline("(setvar \"HPSCALE\" 2.0)").unwrap();
    s.cmdline("(command \"_.hatch\" \"_u\" 45 10 \"_y\" \"_l\" \"\")").unwrap();

    assert_eq!(crate::sysvars::get(&s, "HPSCALE"), Some(json!(2.0)));
    assert_eq!(crate::sysvars::get(&s, "HPSPACE"), Some(json!(10.0)));
    assert_eq!(crate::sysvars::get(&s, "HPDOUBLE"), Some(json!(1)));
}

/// Solid asks neither a scale nor an angle, as it never has.
#[test]
fn lisp_hatch_solid_takes_no_scale_or_angle() {
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.cmdline("(command \"_.hatch\" \"_s\" \"_l\" \"\")").unwrap();
    let h = only_hatch(&s).1;
    assert!(h.solid);
    assert_eq!(h.pattern, "SOLID");
}

/// "?" lists the patterns and asks again, as AutoCAD does.
#[test]
fn lisp_hatch_question_mark_lists_patterns_and_asks_again() {
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.cmdline("(command \"_.hatch\" \"?\")").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Available patterns") && l.contains("ANSI31")), "{:?}", s.log);
    assert!(s.prompt_text().contains("Enter a pattern name"), "{}", s.prompt_text());
    for answer in ["ansi31", "", "", "_l", ""] {
        s.cmdline(answer).unwrap();
    }
    assert_eq!(only_hatch(&s).1.pattern, "ANSI31");
}

/// A zero, a negative number, NaN or text answers a scale or spacing question again, changing
/// nothing; the answers after it are read as the values they are, and nothing panics.
#[test]
fn a_refused_hatch_scale_or_spacing_changes_nothing() {
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.cmdline("(command \"_.hatch\" \"ansi31\" \"0\" \"-5\" \"nan\" \"x\" 2 30 \"_l\" \"\")").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let h = only_hatch(&s).1;
    assert_eq!(h.pattern, "ANSI31");
    assert!((h.scale - 2.0).abs() < 1e-9, "{}", h.scale);
    assert!((h.angle - 30f64.to_radians()).abs() < 1e-12, "{}", h.angle);
    assert!(s.log.iter().any(|l| l.contains("Value must be positive and nonzero.")), "{:?}", s.log);

    // A spacing refused and then cancelled leaves no hatch behind.
    let before = hatch_count(&s);
    s.cmdline("(command \"_.hatch\" \"_u\" 45 \"0\")").unwrap();
    assert!(s.running.is_some(), "still asking for the spacing");
    assert!(s.prompt_text().contains("spacing"), "{}", s.prompt_text());
    s.cancel();
    assert_eq!(hatch_count(&s), before);
}

#[test]
fn user_hatch_spacing_at_the_limit_is_refused_and_just_above_it_draws_and_saves() {
    let limit = MIN_HATCH_PATTERN_SCALE;
    let spacing = limit.next_up();
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.execute("setvar", &json!({ "name": "HPSPACE", "value": spacing })).unwrap();
    for value in [limit / 2.0, limit] {
        let result = s.execute("setvar", &json!({ "name": "HPSPACE", "value": value }));
        assert!(result.unwrap_err().to_string().contains("greater than"));
    }

    s.cmdline("(command \"_.hatch\" \"_u\" 0)").unwrap();
    for value in [limit / 2.0, limit] {
        s.cmdline(&value.to_string()).unwrap();
        assert!(s.prompt_text().contains("Specify a spacing"), "{}", s.prompt_text());
    }
    assert!(s.log.iter().any(|line| line.contains("Hatch spacing must be greater than")), "{:?}", s.log);
    let default = s.current_prompt().unwrap().default.unwrap().parse::<f64>().unwrap();
    assert_eq!(default, spacing);
    assert_eq!(crate::sysvars::get(&s, "HPSPACE"), Some(json!(spacing)));
    for answer in ["", "_n", "_l", ""] {
        s.cmdline(answer).unwrap();
    }

    // Draw a strip with room for a few lines so the sweep stays within its line budget.
    let opts = cadcraft_render::Options { view: Some(Bounds2::from_points([Vec2::ZERO, Vec2::new(1.0, spacing * 5.0)])), ..Default::default() };
    let original = s.doc().unwrap();
    let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(original).as_bytes()).unwrap();
    for drawing in [original, &reopened] {
        let hatch = drawing.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap();
        let display = cadcraft_render::build(drawing, &Space::Model, &opts);
        let lines: Vec<_> = display
            .prims
            .iter()
            .filter(|p| p.handle == hatch.handle && p.kind == cadcraft_render::Kind::Polyline)
            .map(|p| display.points(p)[0].y)
            .collect();
        assert!(lines.len() >= 2, "expected multiple hatch lines, got {lines:?}");
        for pair in lines.windows(2) {
            let measured = (pair[1] - pair[0]).abs();
            assert!((measured / spacing - 1.0).abs() < 1e-12, "drawn spacing {measured}, requested {spacing}");
        }
    }
}

/// A script's own HATCH line is not a routine's call: it keeps the interface's prompts and picks
/// the boundary first, as it did before a routine's answers were published.
#[test]
fn a_script_hatch_keeps_the_interface_prompts() {
    let mut s = Session::new();
    s.script("pline 0,0 4000,0 4000,2000 0,2000 c\nhatch\n").unwrap();
    // The boundary question comes first: no pattern, scale or angle is asked.
    assert!(s.prompt_text().contains("Pick internal point"), "{}", s.prompt_text());
    s.cmdline("2000,1000").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let h = only_hatch(&s).1;
    assert_eq!((h.pattern.as_str(), h.scale), ("ANSI31", 1.0));
}

/// A routine's `(command …)` inside a script is still a routine's call: it takes the published
/// order, though the script's own HATCH line above does not.
#[test]
fn a_lisp_hatch_call_from_a_script_takes_the_published_order() {
    let mut s = Session::new();
    s.script("pline 0,0 4000,0 4000,2000 0,2000 c\n(command \"_.hatch\" \"dots\" 50 0 \"_l\" \"\")\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let h = only_hatch(&s).1;
    assert_eq!(h.pattern, "DOTS");
    assert!((h.scale - 50.0).abs() < 1e-9, "{}", h.scale);
}

/// A script that a routine starts with `(command "_.script" …)` runs its lines as a script: its
/// HATCH line takes the interface's options (A for the angle), not the routine's order.
#[test]
fn a_script_a_routine_starts_keeps_the_interface_prompts() {
    let dir = std::env::temp_dir().join(format!("cadcraft-hatch-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("angle.scr");
    std::fs::write(&file, "hatch A 45\n\n").unwrap();
    let mut s = Session::new();
    let path = file.to_string_lossy().replace('\\', "/");
    s.cmdline(&format!("(command \"_.script\" \"{path}\")")).unwrap();
    let a = s.doc().unwrap().header.f64("HPANG", 0.0);
    let _ = std::fs::remove_dir_all(&dir);
    assert!((a - std::f64::consts::FRAC_PI_4).abs() < 1e-9, "HPANG {a}; {}", s.prompt_text());
    assert!(!s.lisp_program_input(), "the routine's flag is restored after the script");
}

/// -HATCH keeps its own questions, a routine's included: it picks the boundary first, and the
/// Properties option takes the pattern, scale and angle as before.
#[test]
fn dash_hatch_keeps_its_pick_boundary_prompts() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    for name in ["-hatch", "-h", "-bh"] {
        s.cmdline(&format!("(command \"_.{name}\")")).unwrap();
        assert!(s.prompt_text().starts_with("-HATCH Pick internal point"), "{name}: {}", s.prompt_text());
        s.cancel();
    }
    // Typed by a person (the interface's dialog off) it is the same command line.
    s.start("hatch").unwrap();
    assert!(s.prompt_text().contains("Pick internal point"), "{}", s.prompt_text());
    s.cancel();
}

/// A user-defined hatch is saved as one (pattern `_USER`, pattern type 0, its double flag) and
/// read back with its angle, spacing and families.
#[test]
fn a_user_defined_hatch_survives_a_dxf_save_and_read() {
    let mut s = Session::new();
    lisp_rectangle(&mut s);
    s.cmdline("(command \"_.hatch\" \"_u\" 45 100 \"_y\" \"_l\" \"\")").unwrap();
    let text = cadcraft_io::write_dxf(s.doc().unwrap());
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let h = d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None }).unwrap();
    assert_eq!(h.pattern, cadcraft_doc::library::USER_PATTERN);
    assert!(!h.solid);
    assert!((h.scale - 100.0).abs() < 1e-9, "{}", h.scale);
    assert!((h.angle - 45f64.to_radians()).abs() < 1e-12, "{}", h.angle);
    assert_eq!(h.pattern_lines.len(), 2, "the doubled families are made again");
}

#[test]
fn hatch_appearance_is_local_and_undoable() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.doc_mut().unwrap().ensure_layer("Fills");
    let old = s.current_common();
    let args = json!({"points":[[5,5]],"pattern":"GRAVEL","color":"3","transparency":40,"layer":"Fills","drawOrder":"front"});
    let result = s.execute("hatch", &args).unwrap();
    let entity = s.doc().unwrap().model.last().unwrap();
    assert_eq!(result["handle"], entity.handle.hex());
    assert_eq!(entity.common.color, Color::Index(3));
    assert_eq!(entity.common.transparency, cadcraft_doc::Transparency::Percent(40));
    assert_eq!(entity.common.layer, "Fills");
    assert_eq!(s.current_common(), old);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 1);
    assert!(s.execute("hatch", &json!({"points":[[5,5]],"transparency":120})).is_err());
    assert_eq!(s.doc().unwrap().model.len(), 1);
}

#[test]
fn unknown_pattern_error_and_catalog_name_the_pat_file_route() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    let e = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "MISSING_QUARRY_TEST" })).unwrap_err();
    assert!(e.to_string().contains("patternFile"), "{e}");
    let spec = specs().into_iter().find(|c| c.id == "hatch").unwrap();
    assert!(spec.params.contains("patternFile") && spec.params.contains("patternText"), "{}", spec.params);
}

#[test]
fn json_hatch_refuses_an_undefined_pattern() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    let e = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "NOPE" })).unwrap_err();
    assert!(e.to_string().contains("unknown pattern NOPE"), "{e}");
    assert_eq!(s.doc().unwrap().model.len(), 1, "only the rectangle");
    for name in ["ansi31", "SOLID"] {
        s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": name })).unwrap();
    }
    assert_eq!(s.doc().unwrap().model.len(), 3);
}

#[test]
fn pattern_choices_list_the_library_with_its_lines() {
    let all = pattern_choices();
    assert_eq!(all.first().map(|c| c.name.as_str()), Some("SOLID"));
    assert!(all[0].lines.is_empty());
    let ansi31 = all.iter().find(|c| c.name == "ANSI31").unwrap();
    assert_eq!(ansi31.lines.len(), 1);
    assert!(!ansi31.description.is_empty());
}

#[test]
fn repeated_picks_and_handles_in_one_region_do_not_produce_duplicate_loops() {
    // One internal point
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap();
    let (_, h1) = only_hatch(&s);
    assert_eq!(h1.loops.len(), 1);

    // Two different points in the same rectangle
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("hatch", &json!({ "points": [[2, 2], [8, 8]], "pattern": "SOLID" })).unwrap();
    let (_, h2) = only_hatch(&s);
    assert_eq!(h2.loops.len(), 1, "two points in same region must deduplicate loops");

    // The same point twice
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("hatch", &json!({ "points": [[5, 5], [5, 5]], "pattern": "SOLID" })).unwrap();
    let (_, h3) = only_hatch(&s);
    assert_eq!(h3.loops.len(), 1, "identical points must deduplicate loops");

    // Three points in the same rectangle
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("hatch", &json!({ "points": [[2, 2], [5, 5], [8, 8]], "pattern": "SOLID" })).unwrap();
    let (_, h4) = only_hatch(&s);
    assert_eq!(h4.loops.len(), 1);

    // Same boundary handle twice
    let mut s = Session::new();
    let r = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    let handle = r["handle"].as_str().unwrap();
    s.execute("hatch", &json!({ "handles": [handle, handle], "pattern": "SOLID" })).unwrap();
    let (_, h5) = only_hatch(&s);
    assert_eq!(h5.loops.len(), 1, "repeated boundary handle must deduplicate loops");

    // Two points in disjoint rectangles: both regions preserved
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("rectang", &json!({ "p1": [20, 0], "p2": [30, 10] })).unwrap();
    s.execute("hatch", &json!({ "points": [[5, 5], [25, 5]], "pattern": "SOLID" })).unwrap();
    let (_, h6) = only_hatch(&s);
    assert_eq!(h6.loops.len(), 2, "disjoint rectangles must both be kept");

    // Gradient with duplicate points in the same rectangle
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("gradient", &json!({ "points": [[2, 2], [8, 8]], "color1": "1", "color2": "3" })).unwrap();
    let (_, hg) = only_hatch(&s);
    assert_eq!(hg.loops.len(), 1, "gradient with repeated picks in same region must deduplicate loops");
}

#[test]
fn inline_patterns_are_shared_only_after_successful_hatching() {
    let mut s = Session::new();
    let mut other = Session::new();
    let name = "ATOMIC_HATCH_TEST";
    let pattern = "*ATOMIC_HATCH_TEST,Original\n0,0,0,0,5\n";
    let lookup = |s: &mut Session| {
        s.execute("hatch.patterns", &json!({})).unwrap()["user"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == name)
            .map(|item| item["description"].clone())
    };
    assert!(s.execute("hatch", &json!({"pattern":name, "patternText":pattern})).is_err());
    assert_eq!(lookup(&mut other), None);
    s.execute("rectang", &json!({"p1":[0,0], "p2":[10,10]})).unwrap();
    s.execute("hatch", &json!({"pattern":name, "patternText":pattern, "points":[[5,5]]})).unwrap();
    let replacement = "*ATOMIC_HATCH_TEST,Replacement\n90,0,0,0,3\n";
    assert!(s.execute("hatch", &json!({"pattern":name, "patternText":replacement, "scale":-1})).is_err());
    assert_eq!(lookup(&mut other), Some(json!("Original")));
    other.execute("hatch.patterns", &json!({"text":replacement})).unwrap();
    assert_eq!(lookup(&mut s), Some(json!("Replacement")));
}

#[test]
fn a_routines_hatch_starts_at_the_internal_point_after_select_objects() {
    let circle = |s: &mut Session, x: f64, r: f64| s.execute("circle", &json!({ "center": [x, 0], "radius": r })).unwrap();
    // "Select objects" used before by a routine, then by a person.
    for person in [false, true] {
        let mut s = Session::new();
        circle(&mut s, 20.0, 1.0);
        if person {
            for answer in ["-hatch", "s"] {
                s.cmdline(answer).unwrap();
            }
            s.cancel();
        } else {
            s.cmdline("(command \"-HATCH\" \"S\" (entlast) \"\" \"\")").unwrap();
        }
        let before: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
        circle(&mut s, 0.0, 3.3);
        circle(&mut s, 0.0, 3.1);
        s.cmdline("(command \"-HATCH\" \"P\" \"ANSI31\" 0.02 0.0 '(3.2 0.0) \"\")").unwrap();
        assert!(s.running.is_none(), "person {person}: {}", s.prompt_text());
        let d = s.doc().unwrap();
        let new = d.model.iter().filter(|e| !before.contains(&e.handle));
        let hatches: Vec<&Hatch> = new.filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).collect();
        assert_eq!(hatches.len(), 1, "person {person}: {:?}", s.log);
        assert_eq!((hatches[0].loops.len(), hatches[0].scale), (2, 0.02), "person {person}");
    }
}

#[test]
fn only_a_person_is_offered_the_hatch_mode_they_used_last() {
    let mut s = Session::new();
    s.execute("circle", &json!({ "center": [20, 0], "radius": 1 })).unwrap();
    s.cmdline("(command \"-HATCH\" \"S\" (entlast) \"\" \"\")").unwrap();
    s.cmdline("-hatch").unwrap();
    assert!(s.prompt_text().starts_with("-HATCH Pick internal point"), "{}", s.prompt_text());
    s.cmdline("s").unwrap();
    s.cancel();
    s.script("-hatch\n").unwrap();
    assert!(s.prompt_text().starts_with("-HATCH Pick internal point"), "{}", s.prompt_text());
    s.cancel();
    s.cmdline("-hatch").unwrap();
    assert!(s.prompt_text().starts_with("-HATCH Select objects"), "{}", s.prompt_text());
}

#[test]
fn dash_boundary_advanced_options() {
    // Repro from #2996: Advanced options -> Boundary set -> New takes selection,
    // Enter returns to Advanced, Enter returns to point prompt, internal point creates boundary.
    let mut s = Session::new();
    s.cmdline("(command \"_.rectang\" (list 0 0) (list 10 10))").unwrap();
    s.cmdline("(command \"_.rectang\" (list 20 0) (list 30 10))").unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"\" (list 25 5) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), 3, "boundary polyline should be created");

    // Boundary set excludes the first rectangle, so picking inside it makes nothing;
    // switching back to Everything includes it again.
    let mut s = Session::new();
    s.cmdline("(command \"_.rectang\" (list 0 0) (list 10 10))").unwrap();
    s.cmdline("(command \"_.rectang\" (list 20 0) (list 30 10))").unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"\" (list 5 5) \"_A\" \"_B\" \"_E\" \"\" (list 5 5) \"\")")
        .unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), 3, "only the Everything pick should create a boundary");

    // Island detection: No creates only outer loop, Yes creates outer + island.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("circle", &json!({ "center": [10, 10], "radius": 3 })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_I\" \"_N\" \"\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), 3, "island detection No creates 1 outer polyline");
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("circle", &json!({ "center": [10, 10], "radius": 3 })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_I\" \"_Y\" \"\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), 4, "island detection Yes creates the outer polyline and the island's");

    // Object type: Region creates an EntityKind::Region.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 5 5) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let d = s.doc().unwrap();
    assert_eq!(d.model.len(), 2);
    assert!(matches!(d.model.iter().last().map(|e| &e.kind), Some(EntityKind::Region(_))));
}

#[test]
fn boundary_region_nests_nested_loops() {
    // Three nested squares: the innermost is an outer loop again (depth 2), so the region's
    // area is 400 - 144 + 16 = 272, not 400 - 144 - 16 = 240.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("rectang", &json!({ "p1": [4, 4], "p2": [16, 16] })).unwrap();
    s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let d = s.doc().unwrap();
    let r = d.model.iter().find_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).unwrap();
    assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false, true]);
    assert!((r.area() - 272.0).abs() < 1e-9, "area {}", r.area());
    assert!(r.loops.iter().all(|l| l.sources.is_empty()), "a region's loops keep no source handles");
}

#[test]
fn boundary_prompts_answer_text_that_is_no_option() {
    let mut s = Session::new();
    s.cmdline("-boundary").unwrap();
    s.cmdline("zzz").unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("Point or option keyword required."));
    s.cmdline("_A").unwrap();
    for (kw, prompt_end) in
        [("", "[Boundary set/Island detection/Object type]"), ("_B", "[New/Everything]"), ("_I", "[Yes/No]"), ("_O", "[Region/Polyline]")]
    {
        if !kw.is_empty() {
            s.cmdline(kw).unwrap();
        }
        s.log.clear();
        s.cmdline("zzz").unwrap();
        assert_eq!(s.log.last().map(String::as_str), Some("Invalid option keyword."), "after {kw:?}");
        assert!(s.prompt_text().contains(prompt_end), "{}", s.prompt_text());
        if !kw.is_empty() {
            s.cmdline("").unwrap();
        }
    }
}

#[test]
fn boundary_set_holding_only_a_region_keeps_its_holes() {
    // A region with a hole: a boundary traced inside it must have the hole loop too.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let before = s.doc().unwrap().model.len();
    let loops = {
        let d = s.doc().unwrap();
        let r = d.model.iter().find_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).unwrap();
        r.loops.len()
    };
    assert_eq!(loops, 2, "the region is a square with a square hole");
    // Boundary set -> New: only the region (the last object) is a candidate.
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), before + 2, "the region's hole is a boundary too");
}

#[test]
fn boundary_over_a_region_and_its_objects_makes_one_hole() {
    // A region with a hole, with the objects it was made from still in the drawing: both
    // supply the same hole, so a second boundary has one hole loop, not two.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
    let before = s.doc().unwrap().model.len();
    // Polyline output: the outer loop and one hole.
    s.cmdline("(command \"_.-boundary\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), before + 2, "one outer polyline and one hole polyline");
    // Region output: the hole is stored once, so the area is 400 - 16.
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let d = s.doc().unwrap();
    let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
    assert_eq!(r.loops.len(), 2, "the outer loop and one hole");
    assert!((r.area() - 384.0).abs() < 1e-9, "area {}", r.area());
}

#[test]
fn boundary_keeps_nearly_coincident_but_distinct_loops() {
    // Two inner squares 5e-7 apart: tracing keeps them apart, so they are two boundaries.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("rectang", &json!({ "p1": [4, 4], "p2": [16, 16] })).unwrap();
    s.execute("rectang", &json!({ "p1": [4.0000005, 4.0000005], "p2": [15.9999995, 15.9999995] })).unwrap();
    let before = s.doc().unwrap().model.len();
    s.cmdline("(command \"_.-boundary\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), before + 3, "the outer loop and both inner squares");
    // As a region, the inner square is filled again: the area is nearly the whole square.
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let d = s.doc().unwrap();
    let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
    assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false, true], "both inner squares stay, nested by depth");
    assert!(r.area() > 399.0, "area {}", r.area());
}

#[test]
fn boundary_inside_a_nested_region_keeps_its_inner_island() {
    // The three-square region from boundary_region_nests_nested_loops, then a boundary traced
    // inside its middle loop with only the region as the boundary set. The region's bounds
    // reach past the traced boundary, but its innermost loop is still an island: 144 - 16.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("rectang", &json!({ "p1": [4, 4], "p2": [16, 16] })).unwrap();
    s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"_O\" \"_R\" \"\" (list 5 5) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let d = s.doc().unwrap();
    let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
    assert_eq!(r.loops.len(), 2, "the traced outer loop and the innermost square as its island");
    assert!((r.area() - 128.0).abs() < 1e-9, "area {}", r.area());
}

#[test]
fn boundary_set_ignores_distant_objects_left_out_of_it() {
    // A unit square in the boundary set, and a rectangle far away that is not: the far one
    // must not make the square's edges shorter than the tracing tolerance.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [1e9, 0], "p2": [1e9 + 1.0, 1] })).unwrap();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [1, 1] })).unwrap();
    let before = s.doc().unwrap().model.len();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"\" (list 0.5 0.5) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), before + 1, "the unit square is traced");
}

#[test]
fn boundary_keeps_a_loop_just_inside_the_outer_one() {
    // A square inset by 2^-17: picked in the thin strip, it is an island even though its
    // area is within the outer loop's area tolerance.
    let e = 2f64.powi(-17);
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("rectang", &json!({ "p1": [e, e], "p2": [20.0 - e, 20.0 - e] })).unwrap();
    let before = s.doc().unwrap().model.len();
    s.execute("boundary", &json!({ "points": [[e / 2.0, 10]] })).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), before + 2, "the outer loop and the inset hole");
}

#[test]
fn boundary_merges_a_hole_whose_edge_has_an_extra_vertex() {
    // The region's hole has four corners; the polyline now in its place has a midpoint on
    // one side too. Both are the same hole, so it is made once.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    let b = s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
    s.execute("erase", &json!({ "handles": [b["handle"]] })).unwrap();
    s.cmdline("(command \"_.pline\" (list 8 8) (list 10 8) (list 12 8) (list 12 12) (list 8 12) \"_C\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let before = s.doc().unwrap().model.len();
    s.cmdline("(command \"_.-boundary\" (list 2 2) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), before + 2, "one outer polyline and one hole polyline");
}

#[test]
fn hatch_merges_region_hole_and_polyline_with_extra_vertex() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    let inner = s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
    let region_h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle;
    s.execute("erase", &json!({ "handles": [inner["handle"]] })).unwrap();
    s.cmdline("(command \"_.pline\" (list 8 8) (list 10 8) (list 12 8) (list 12 12) (list 8 12) \"_C\")").unwrap();
    let pline_h = s.doc().unwrap().model.iter().last().unwrap().handle;
    let hatch_r = s.execute("hatch", &json!({ "points": [[2, 2]] })).unwrap();
    let hatch_h = Handle::parse_hex(hatch_r["handle"].as_str().unwrap()).unwrap();
    let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch_h).unwrap().kind else { panic!("expected hatch") };
    assert_eq!(h.loops.len(), 2, "one outer loop and one merged island");
    let island = h.loops.iter().find(|l| !l.outer).expect("island loop");
    assert!(island.sources.contains(&region_h) && island.sources.contains(&pline_h), "sources: {:?}", island.sources);
    assert_eq!(cadcraft_render::hatch_fill_loops(h, 1e-3).len(), 2, "islands must not cancel in even-odd fill");
}

#[test]
fn hatch_and_boundary_merge_ellipse_and_its_region() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    let el = s.execute("ellipse", &json!({ "center": [10, 10], "major": [5, 0], "ratio": 0.5 })).unwrap();
    let ellipse_h = Handle::parse_hex(el["handle"].as_str().unwrap()).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 10 10) \"\")").unwrap();
    let region_h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle;

    let hatch_r = s.execute("hatch", &json!({ "points": [[1, 1]] })).unwrap();
    let hatch_h = Handle::parse_hex(hatch_r["handle"].as_str().unwrap()).unwrap();
    let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch_h).unwrap().kind else { panic!("expected hatch") };
    assert_eq!(h.loops.len(), 2, "one outer loop and one merged ellipse island");
    assert!(h.associative, "hatch over ellipse and its region stays associative");
    let island = h.loops.iter().find(|l| !l.outer).expect("island loop");
    assert!(island.sources.contains(&ellipse_h) && island.sources.contains(&region_h), "sources: {:?}", island.sources);
    assert_eq!(cadcraft_render::hatch_fill_loops(h, 1e-3).len(), 2, "ellipse island must not cancel");

    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 1 1) \"\")").unwrap();
    let d = s.doc().unwrap();
    let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
    assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false]);
    let expected = 400.0 - std::f64::consts::PI * 12.5;
    assert!((r.area() - expected).abs() < 1.0, "area {} expected {expected}", r.area());
}

#[test]
fn boundary_region_merges_overlapping_islands() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("circle", &json!({ "center": [8, 10], "radius": 3 })).unwrap();
    s.execute("circle", &json!({ "center": [11, 10], "radius": 3 })).unwrap();
    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 1 1) \"\")").unwrap();
    let d = s.doc().unwrap();
    let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
    assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false]);
    // Two radius-3 circles with centres 3 apart: union area is 2*9*pi - (6*pi - 9*sqrt(3)/2) = 12*pi + 4.5*sqrt(3).
    let expected = 400.0 - (12.0 * std::f64::consts::PI + 4.5 * 3.0_f64.sqrt());
    assert!((r.area() - expected).abs() < 0.5, "area {} expected {expected}", r.area());
}

#[test]
fn boundary_region_keeps_the_hole_of_a_holed_region_inside_the_picked_area() {
    // A 12 x 12 region with a 4 x 4 hole inside a 20 x 20 rectangle, picked outside the
    // region: the region's outer loop is an island and its hole is nested in it, so the
    // area is 400 - 144 + 16, whether or not the rectangles the region came from remain.
    for keep_sources in [false, true] {
        let mut s = Session::new();
        let a = s.execute("rectang", &json!({ "p1": [4, 4], "p2": [16, 16] })).unwrap();
        let b = s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 6 6) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        if !keep_sources {
            s.execute("erase", &json!({ "handles": [a["handle"], b["handle"]] })).unwrap();
        }
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let d = s.doc().unwrap();
        let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
        assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false, true], "keep_sources {keep_sources}");
        assert!((r.area() - 272.0).abs() < 1e-6, "keep_sources {keep_sources}: area {}", r.area());
    }
}

#[test]
fn join_collinear_drops_split_vertices_and_keeps_corners() {
    let v = |x: f64, y: f64| PolyVertex::new(Vec2::new(x, y));
    // A square with midpoints on two sides, and a run of collinear points on the closing side.
    let sq = [v(0.0, 0.0), v(2.0, 0.0), v(4.0, 0.0), v(4.0, 4.0), v(0.0, 4.0), v(0.0, 3.0), v(0.0, 2.0), v(0.0, 1.0)];
    let j = join_collinear(&sq, 1e-9);
    assert_eq!(j.iter().map(|q| (q.p.x, q.p.y)).collect::<Vec<_>>(), [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)]);
    // Three vertices are never joined.
    assert_eq!(join_collinear(&sq[..3], 1e-9).len(), 3);
}

#[test]
fn boundary_set_of_only_construction_lines_finds_boundary() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [1000, 1000], "p2": [1010, 1010] })).unwrap();
    let mut xhandles = Vec::new();
    for p in [
        json!({ "base": [0, 0], "ver": true }),
        json!({ "base": [10, 0], "ver": true }),
        json!({ "base": [0, 0], "hor": true }),
        json!({ "base": [0, 10], "hor": true }),
    ] {
        xhandles.push(s.execute("xline", &p).unwrap()["handle"].as_str().unwrap().to_string());
    }
    let ss = format!(
        "(ssadd (handent \"{}\") (ssadd (handent \"{}\") (ssadd (handent \"{}\") (ssadd (handent \"{}\")))))",
        xhandles[0], xhandles[1], xhandles[2], xhandles[3]
    );
    let before = s.doc().unwrap().model.len();
    s.cmdline(&format!("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" {ss} \"\" \"\" (list 5 5) \"\")")).unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let d = s.doc().unwrap();
    assert_eq!(d.model.len(), before + 1, "one boundary polyline from construction lines");
    let EntityKind::LwPolyline(pl) = &d.model.iter().last().unwrap().kind else { panic!("expected polyline") };
    assert!(pl.closed);
    let area = Polyline { vertices: pl.vertices.clone(), closed: true }.area().abs();
    assert!((area - 100.0).abs() < 1e-6, "area {area}");
}

#[test]
fn hatch_and_boundary_keep_close_independent_ellipses() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("ellipse", &json!({ "center": [10, 10], "major": [5, 0], "ratio": 0.5 })).unwrap();
    s.execute("ellipse", &json!({ "center": [10, 10], "major": [4.995, 0], "ratio": 0.5 })).unwrap();

    let hatch_r = s.execute("hatch", &json!({ "points": [[1, 1]] })).unwrap();
    let hatch_h = Handle::parse_hex(hatch_r["handle"].as_str().unwrap()).unwrap();
    let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch_h).unwrap().kind else { panic!("expected hatch") };
    assert_eq!(h.loops.len(), 3, "outer rectangle and both close ellipses stay distinct");
    let fill_loops = cadcraft_render::hatch_fill_loops(h, 1e-3);
    assert_eq!(fill_loops.len(), 3, "both ellipses survive for even-odd fill");
    assert!(fill_loops.iter().all(|lp| point_in_polygon(lp, Vec2::new(10.0, 10.0))), "centre (10,10) is inside all 3 loops");

    let before = s.doc().unwrap().model.len();
    s.cmdline("(command \"_.-boundary\" (list 1 1) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), before + 3, "BOUNDARY polyline keeps outer and both ellipses");

    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 1 1) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let d = s.doc().unwrap();
    let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
    assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false, true]);
    assert!(r.area() > 399.0, "area {} should include refilled inner ellipse", r.area());

    // In a clean drawing with both ellipses, a region traced from the inner ellipse merges
    // with its source ellipse while staying distinct from the outer ellipse.
    let mut s2 = Session::new();
    s2.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    let el_outer = s2.execute("ellipse", &json!({ "center": [10, 10], "major": [5, 0], "ratio": 0.5 })).unwrap();
    let el_inner = s2.execute("ellipse", &json!({ "center": [10, 10], "major": [4.995, 0], "ratio": 0.5 })).unwrap();
    let el_outer_h = Handle::parse_hex(el_outer["handle"].as_str().unwrap()).unwrap();
    let el_inner_h = Handle::parse_hex(el_inner["handle"].as_str().unwrap()).unwrap();
    s2.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 10 10) \"\")").unwrap();
    let region_h = s2.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle;
    let hatch2_r = s2.execute("hatch", &json!({ "points": [[1, 1]] })).unwrap();
    let hatch2_h = Handle::parse_hex(hatch2_r["handle"].as_str().unwrap()).unwrap();
    let EntityKind::Hatch(h2) = &s2.doc().unwrap().entity(hatch2_h).unwrap().kind else { panic!("expected hatch") };
    assert_eq!(h2.loops.len(), 3, "inner ellipse merges with its region while staying distinct from outer ellipse");
    let islands: Vec<&HatchLoop> = h2.loops.iter().filter(|l| !l.outer).collect();
    assert_eq!(islands.len(), 2);
    assert!(islands.iter().any(|l| l.sources.contains(&el_inner_h) && l.sources.contains(&region_h)), "inner ellipse merges with region");
    assert!(islands.iter().any(|l| l.sources.contains(&el_outer_h) && !l.sources.contains(&region_h)), "outer ellipse stays separate");
}

#[test]
fn hatch_and_boundary_keep_close_concentric_circles() {
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10000, 10000] })).unwrap();
    s.execute("circle", &json!({ "center": [5000, 5000], "radius": 100 })).unwrap();
    s.execute("circle", &json!({ "center": [5000, 5000], "radius": 101 })).unwrap();

    let hatch_r = s.execute("hatch", &json!({ "points": [[100, 100]] })).unwrap();
    let hatch_h = Handle::parse_hex(hatch_r["handle"].as_str().unwrap()).unwrap();
    let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch_h).unwrap().kind else { panic!("expected hatch") };
    assert_eq!(h.loops.len(), 3, "outer rectangle and both close circles stay distinct");

    let before = s.doc().unwrap().model.len();
    s.cmdline("(command \"_.-boundary\" (list 100 100) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.len(), before + 3, "BOUNDARY polyline keeps outer and both circles");

    s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 100 100) \"\")").unwrap();
    assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
    let d = s.doc().unwrap();
    let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
    assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, true, false]);
    let expected = 10000.0 * 10000.0 - std::f64::consts::PI * (101.0 * 101.0 - 100.0 * 100.0);
    assert!((r.area() - expected).abs() < 1.0, "area {} expected {expected}", r.area());
}
