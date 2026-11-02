//! The parametric building layer end to end: record walls and openings by id, draw them, and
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

/// Inserting a picture only inserts it: no plan is made and nothing is drawn.
/// A 4×3 white PNG, written byte for byte so the attach test needs no image encoder.
fn tiny_png() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
        0x03, 0x08, 0x02, 0x00, 0x00, 0x00, 0x3b, 0x96, 0x39, 0x91, 0x00, 0x00, 0x00, 0x0e, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0x8f,
        0x04, 0x18, 0x70, 0x72, 0x00, 0xbb, 0x87, 0x23, 0xdd, 0x93, 0xf9, 0xe4, 0x3c, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42,
        0x60, 0x82,
    ]
}

#[test]
fn inserting_a_picture_only_inserts_it() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cadcraft-iat-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("plan.png");
    std::fs::write(&path, tiny_png()).expect("write the picture");
    let p = path.to_string_lossy().to_string();
    let v = s.execute("imageattach", &json!({ "path": p, "width": 6000.0 })).expect("imageattach");
    assert_eq!(v["pixels"], json!([4, 3]));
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
    let _ = std::fs::remove_file(&path);
}

/// Only a PNG or JPEG can be attached: the size comes from the header, so the bytes are named.
#[test]
fn only_a_png_or_jpeg_can_be_attached() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("cadcraft-iat-bad-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("notes.txt");
    std::fs::write(&path, b"not a picture").expect("write the file");
    let e = s.execute("imageattach", &json!({ "path": path.to_string_lossy() })).expect_err("a text file is not a picture");
    assert!(e.to_string().contains("PNG"), "{e}");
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
