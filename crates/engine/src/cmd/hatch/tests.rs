//! End-to-end hatch command tests, including LISP, scripts and DXF round trips.
use super::settings::HatchSettings;
use super::{pattern_choices, specs};
use crate::{Input, Picker, Session};
use cadcraft_color::Color;
use cadcraft_doc::library::MIN_HATCH_PATTERN_SCALE;
use cadcraft_doc::{EntityKind, Hatch, Space};
use cadcraft_geom::{Bounds2, Vec2};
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
