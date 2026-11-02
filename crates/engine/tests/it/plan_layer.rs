//! The parametric building layer end to end: import a picture, correct it by id, draw it, and
//! check that what the drawing shows is what the parameters say.
//!
//! These run the public command path (`Session::execute`), so they cover the same route an agent
//! takes over MCP or the control channel.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Space};
use serde_json::json;

fn session() -> Session {
    let mut s = Session::new();
    s.new_drawing(false);
    s
}

/// A 400×300 white plan with a walled room: two lines 12 px apart on each side, and a partition
/// with a doorway.
fn plan_png() -> Vec<u8> {
    let (w, h) = (400u32, 300u32);
    let mut img = image::GrayImage::from_pixel(w, h, image::Luma([255u8]));
    let mut put = |x: u32, y: u32| {
        if x < w && y < h {
            img.put_pixel(x, y, image::Luma([0u8]));
        }
    };
    for x in 50..=350 {
        for y in [60u32, 72, 228, 240] {
            put(x, y);
        }
    }
    for y in 60..=240 {
        for x in [50u32, 62, 338, 350] {
            put(x, y);
        }
    }
    // A partition with a 60 px doorway in it.
    for y in [72u32, 228] {
        for x in 195..=215 {
            put(x, y);
        }
    }
    for y in 72..=228 {
        for x in [200u32, 212] {
            if !(100..=160).contains(&y) {
                put(x, y);
            }
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png).expect("encode");
    out.into_inner()
}

#[test]
fn an_image_becomes_a_plan_and_a_plan_becomes_entities() {
    let mut s = session();
    let data = cadcraft_engine::cmd::file::base64_encode(&plan_png());
    let imported = s.execute("plan.import", &json!({"data": data, "mmPerPixel": 25.0})).expect("plan.import");
    let walls = imported["plan"]["counts"]["walls"].as_u64().unwrap_or(0);
    assert!(walls >= 4, "the walls were found: {imported}");
    assert!(imported["report"]["guessedScale"] == json!(false));

    let built = s.execute("plan.build", &json!({})).expect("plan.build");
    let count = built["count"].as_u64().unwrap_or(0);
    assert!(count > 0);

    // Everything the build wrote is on one of the plan's layers, in model space.
    let d = s.doc().expect("a drawing");
    let store = d.space(&Space::Model).expect("model space");
    let layers: std::collections::BTreeSet<String> =
        store.iter().filter(|e| e.common.layer.starts_with("A-")).map(|e| e.common.layer.clone()).collect();
    assert!(layers.contains("A-WALL"), "{layers:?}");
    assert!(layers.contains("A-AXIS"), "{layers:?}");
}

#[test]
fn a_door_cuts_the_wall_faces_and_a_rebuild_stays_consistent() {
    let mut s = session();
    s.execute("plan.new", &json!({})).expect("plan.new");
    s.execute("plan.edit", &json!({"commands": "W1 add 0,0 6000,0 200\nW2 add 6000,0 6000,4000 200"})).expect("walls");
    s.execute("plan.edit", &json!({"commands": "O1 add W1 door 3000 900"})).expect("door");
    let v = s.execute("plan.inspect", &json!({})).expect("inspect");
    assert_eq!(v["counts"]["openings"], 1);
    let first = s.execute("plan.build", &json!({})).expect("build");
    let n = first["count"].as_u64().unwrap_or(0);
    let second = s.execute("plan.build", &json!({})).expect("rebuild");
    assert_eq!(second["replaced"].as_u64(), Some(n), "the rebuild replaced exactly the last build");
    let d = s.doc().expect("a drawing");
    let store = d.space(&Space::Model).expect("model space");
    assert_eq!(store.iter().count() as u64, n, "and left nothing behind");
}

#[test]
fn a_wall_model_recorded_by_hand_draws_with_its_openings() {
    let mut s = session();
    s.execute("plan.new", &json!({})).expect("plan.new");
    let script = "W1 add 0,0 6000,0 240\nO1 add W1 window 3000 1500\nO2 add W1 door 500 900";
    s.execute("plan.edit", &json!({"commands": script})).expect("edit");
    s.execute("plan.build", &json!({})).expect("build");
    let d = s.doc().expect("a drawing");
    let store = d.space(&Space::Model).expect("model space");
    let doors: Vec<_> = store.iter().filter(|e| e.common.layer == "A-DOOR").collect();
    let windows: Vec<_> = store.iter().filter(|e| e.common.layer == "A-WINDOW").collect();
    assert!(!doors.is_empty() && !windows.is_empty(), "a leaf and a window frame are drawn");
    // The leaf includes an arc and the window a frame line.
    assert!(doors.iter().any(|e| matches!(e.kind, EntityKind::Arc(_))), "the door's swing is an arc");
    assert!(windows.iter().any(|e| matches!(e.kind, EntityKind::Line(_))));
}

#[test]
fn a_plan_survives_a_save_and_an_open() {
    let mut s = session();
    s.execute("plan.new", &json!({"name": "Unit"})).expect("plan.new");
    s.execute("plan.edit", &json!({"commands": "W1 add 0,0 4000,0 200\nS1 name 客厅"})).ok();
    let dir = std::env::temp_dir().join(format!("cadcraft-plan-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("unit.cfplan");
    let p = path.to_string_lossy().to_string();
    s.execute("plan.save", &json!({"path": p})).expect("save");
    assert!(path.exists());

    let mut other = session();
    other.execute("plan.open", &json!({"path": p})).expect("open");
    let v = other.execute("plan.inspect", &json!({})).expect("inspect");
    assert_eq!(v["name"], "Unit");
    assert_eq!(v["counts"]["walls"], 1);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn the_plan_belongs_to_its_document() {
    let mut s = session();
    s.execute("plan.new", &json!({"name": "First"})).expect("plan.new");
    let first = s.active;
    s.execute("new", &json!({})).expect("a second drawing");
    let e = s.execute("plan.inspect", &json!({})).expect_err("the new drawing has no plan");
    assert!(e.to_string().contains("plan.new"), "{e}");
    s.execute("document.switch", &json!({"index": first})).expect("switch back");
    let v = s.execute("plan.inspect", &json!({})).expect("the first drawing still has its plan");
    assert_eq!(v["name"], "First");
}

#[test]
fn an_opening_added_at_a_wall_end_is_kept_inside_it() {
    let mut s = session();
    s.execute("plan.new", &json!({})).expect("plan.new");
    s.execute("plan.edit", &json!({"commands": "W1 add 0,0 3000,0 200\nO1 add W1 door 50 900"})).expect("edit");
    let v = s.execute("plan.inspect", &json!({})).expect("inspect");
    let at = v["walls"][0]["openings"][0]["at"].as_f64().unwrap_or(0.0);
    assert!((at - 450.0).abs() < 1e-6, "the door sits fully in the wall, got {at}");
}

#[test]
fn an_unknown_id_is_refused_with_the_line_that_holds_it() {
    let mut s = session();
    s.execute("plan.new", &json!({})).expect("plan.new");
    let v = s.execute("plan.edit", &json!({"commands": "W1 add 0,0 3000,0 200\nW9 thickness 300"})).expect("edit");
    assert_eq!(v["rejected"][0]["line"], 2);
    assert!(v["rejected"][0]["reason"].as_str().is_some_and(|r| r.contains("W9")));
}

#[test]
fn inserting_a_picture_only_inserts_it() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cadcraft-iat-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("plan.png");
    std::fs::write(&path, plan_png()).expect("write the picture");
    let p = path.to_string_lossy().to_string();
    let v = s.execute("imageattach", &json!({ "path": p, "width": 6000.0 })).expect("imageattach");
    assert_eq!(v["pixels"], json!([400, 300]));
    let h = v["handle"].as_str().expect("a handle").to_string();

    // The picture is in the drawing, and nothing was recognised or drawn: tracing is the next
    // step, not part of inserting.
    let d = s.doc().expect("a drawing");
    let store = d.space(&Space::Model).expect("model space");
    let entity = store.iter().find(|e| e.handle.hex().eq_ignore_ascii_case(&h)).expect("the image entity");
    assert!(matches!(entity.kind, EntityKind::Image(_)));
    assert_eq!(store.iter().count(), 1, "no walls were drawn");
    let plan = s.state().expect("a document").plan.clone();
    assert!(plan.plan.is_none(), "no plan was made");
    assert_eq!(plan.last_image.as_deref(), Some(p.as_str()));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn tracing_uses_the_picture_that_was_inserted() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cadcraft-trace-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("plan.png");
    std::fs::write(&path, plan_png()).expect("write the picture");
    s.execute("imageattach", &json!({ "path": path.to_string_lossy(), "width": 10000.0 })).expect("imageattach");
    // No path: the trace uses the picture just inserted.
    let v = s.execute("plan.import", &json!({ "mmPerPixel": 25.0 })).expect("plan.import");
    assert!(v["plan"]["counts"]["walls"].as_u64().unwrap_or(0) >= 4, "{v}");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_view_is_a_png_of_the_plan() {
    let mut s = session();
    s.execute("plan.new", &json!({})).expect("plan.new");
    s.execute("plan.edit", &json!({"commands": "W1 add 0,0 6000,0 200"})).expect("edit");
    let v = s.execute("plan.view", &json!({"width": 320, "height": 240})).expect("view");
    let png = v["pngBase64"].as_str().expect("a picture");
    let bytes = cadcraft_engine::cmd::file::base64_decode(png).expect("base64");
    assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']), "a PNG");
    assert_eq!(v["width"], 320);
}

#[test]
fn room_detection_labels_the_space_and_a_name_sticks() {
    let mut s = session();
    s.execute("plan.new", &json!({})).expect("plan.new");
    let square = "W1 add 0,0 4000,0 200\nW2 add 4000,0 4000,3000 200\nW3 add 4000,3000 0,3000 200\nW4 add 0,3000 0,0 200";
    s.execute("plan.edit", &json!({"commands": square})).expect("walls");
    let v = s.execute("plan.spaces", &json!({})).expect("spaces");
    assert_eq!(v["count"], 1, "{v}");
    let id = v["spaces"][0]["id"].as_str().unwrap_or("S1").to_string();
    let area = v["spaces"][0]["area"].as_f64().unwrap_or(0.0);
    assert!((area - 10.9).abs() < 1.0, "about 11 m² inside the walls, got {area}");
    s.execute("plan.edit", &json!({"commands": format!("{id} name 客厅")})).expect("name");
    let again = s.execute("plan.spaces", &json!({})).expect("spaces again");
    assert_eq!(again["spaces"][0]["name"], "客厅", "the name survives a re-detect");
}

/// The reason a desktop may word itself rides after a marker in the error text, so a script that
/// prints the error does not show it: `strip_detail` is what the CLI, MCP and the control channel
/// use. The sentence before it keeps naming the settings to change.
#[test]
fn a_failed_import_explains_why_and_marks_the_reason_for_a_front_end() {
    let mut s = session();
    // A blank picture has no ink at all, so nothing can be recognised.
    let w = 120u32;
    let img = image::GrayImage::from_pixel(w, 120, image::Luma([255u8]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png).expect("encode");
    let data = cadcraft_engine::cmd::file::base64_encode(out.get_ref());
    let e = s.execute("plan.import", &json!({"data": data})).expect_err("no walls in a blank picture");
    let text = e.to_string();
    let body = cadcraft_engine::strip_detail(&text);
    assert!(body.starts_with("invalid parameters for `plan.import`: no walls were recognised in this picture"), "{text}");
    let detail = text.split_once(cadcraft_engine::cmd::plan::ERROR_DETAIL).map(|(_, d)| d).expect("a marker and a reason");
    let v: serde_json::Value = serde_json::from_str(detail).expect("the reason is JSON");
    assert_eq!(v["kind"], json!("noWalls"));
    assert!(v["minRun"].as_u64().is_some_and(|n| n > 0), "{v}");
    assert!(!body.contains(cadcraft_engine::cmd::plan::ERROR_DETAIL), "the sentence alone is clean");
}

/// A picture that cannot be decoded says so, and the reason is marked the same way.
#[test]
fn an_unreadable_picture_says_so() {
    let mut s = session();
    let data = cadcraft_engine::cmd::file::base64_encode(b"not an image");
    let e = s.execute("plan.import", &json!({"data": data})).expect_err("garbage is not a picture");
    let text = e.to_string();
    let body = cadcraft_engine::strip_detail(&text);
    assert!(body.contains("cannot read the image"), "{text}");
    let detail = text.split_once(cadcraft_engine::cmd::plan::ERROR_DETAIL).map(|(_, d)| d).expect("a reason");
    assert_eq!(serde_json::from_str::<serde_json::Value>(detail).expect("JSON")["kind"], json!("unreadable"));
}

/// The engine's own text, when a command fails for a reason no front end knows, has no marker.
#[test]
fn an_ordinary_failure_carries_no_marker() {
    let mut s = session();
    let e = s.execute("line", &json!({"points": [[0, 0]]})).expect_err("one point is not a line");
    assert!(!e.to_string().contains(cadcraft_engine::cmd::plan::ERROR_DETAIL), "{e}");
}
