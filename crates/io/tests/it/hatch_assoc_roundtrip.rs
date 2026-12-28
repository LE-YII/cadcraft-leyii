//! The source boundary objects of an associative HATCH (group 97 count, 330 handles per loop,
//! DXF Reference) survive a DXF save and read (#451).

use cadcraft_doc::*;
use cadcraft_geom::{PolyVertex, Vec2};
use cadcraft_io::{read_dxf, write_dxf};

fn square(x0: f64, s: f64) -> Vec<PolyVertex> {
    [(x0, x0), (x0 + s, x0), (x0 + s, x0 + s), (x0, x0 + s)].into_iter().map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).collect()
}

fn hatch(loops: Vec<HatchLoop>, associative: bool) -> Hatch {
    Hatch {
        pattern: "ANSI31".into(),
        solid: false,
        loops,
        scale: 1.0,
        angle: 0.0,
        associative,
        style: 0,
        elevation: 0.0,
        gradient: None,
        origin: Vec2::ZERO,
        background: None,
        pattern_lines: Vec::new(),
        pixel_size: None,
    }
}

fn poly(d: &mut Drawing, vs: Vec<PolyVertex>) -> Handle {
    let k = EntityKind::LwPolyline(LwPolyline { vertices: vs, closed: true, const_width: 0.0, elevation: 0.0, plinegen: false });
    d.add(&Space::Model, Common::default(), k).expect("add")
}

fn hatches(d: &Drawing) -> Vec<Hatch> {
    d.model.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None }).collect()
}

#[test]
fn source_boundary_objects_roundtrip() {
    let mut d = Drawing::new_imperial();
    let outer = poly(&mut d, square(0.0, 20.0));
    let island = poly(&mut d, square(5.0, 5.0));
    let loops = vec![
        HatchLoop { vertices: square(0.0, 20.0), outer: true, boundary_flags: None, sources: vec![outer] },
        HatchLoop { vertices: square(5.0, 5.0), outer: false, boundary_flags: None, sources: vec![island] },
    ];
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(loops.clone(), true))).expect("add");
    // A non-associative hatch writes no sources; a source that is gone isn't written.
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(vec![HatchLoop { sources: vec![outer], ..loops[0].clone() }], false)))
        .expect("add");
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(vec![HatchLoop { sources: vec![Handle(0xFFFF)], ..loops[0].clone() }], true)))
        .expect("add");
    let text = write_dxf(&d);
    let back = read_dxf(text.as_bytes()).expect("read");
    let hs = hatches(&back);
    assert_eq!(hs.len(), 3);
    assert!(hs[0].associative);
    assert_eq!(hs[0].loops.iter().map(|l| l.sources.clone()).collect::<Vec<_>>(), vec![vec![outer], vec![island]]);
    assert!(hs[1].loops[0].sources.is_empty());
    assert!(hs[2].loops[0].sources.is_empty());
    // Saved again, the links stay.
    let again = read_dxf(write_dxf(&back).as_bytes()).expect("read");
    assert_eq!(hatches(&again)[0].loops, hs[0].loops);
}

/// (group code, value) pairs of a DXF text.
fn pairs(text: &str) -> Vec<(i32, String)> {
    let lines: Vec<&str> = text.lines().collect();
    lines.chunks(2).filter_map(|c| Some((c.first()?.trim().parse().ok()?, c.get(1)?.trim().to_string()))).collect()
}

fn join(p: &[(i32, String)]) -> String {
    p.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
}

#[test]
fn open_associative_edges_survive_without_filling_the_gap_or_reviving_a_deleted_source() {
    let mut d = Drawing::new_imperial();
    let outer = poly(&mut d, square(0., 20.));
    let loops = vec![HatchLoop { vertices: square(0., 20.), outer: true, boundary_flags: None, sources: vec![outer] }];
    let fill = d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(loops, true))).unwrap();
    let mut tags = pairs(&write_dxf(&d));
    let start = tags.iter().position(|(c, v)| *c == 0 && v == "HATCH").unwrap();
    let first = start + tags[start..].iter().position(|(c, _)| *c == 92).unwrap();
    let end = first + tags[first..].iter().position(|(c, _)| *c == 97).unwrap();
    tags.splice(first..end, pairs("92\n33\n93\n2\n72\n1\n10\n0\n20\n0\n11\n20\n21\n0\n72\n1\n10\n0\n20\n20\n11\n20\n21\n20\n"));
    let count = start + tags[start..].iter().position(|(c, _)| *c == 91).unwrap();
    tags[count].1 = "2".into();
    let last = first + tags[first..].iter().position(|(c, _)| *c == 97).unwrap() + 2;
    tags.splice(last..last, pairs("92\n33\n93\n1\n72\n1\n10\n0\n20\n5\n11\n20\n21\n5\n97\n0\n"));
    let mut d = read_dxf(join(&tags).as_bytes()).unwrap();
    let path = d.foreign.entities[&fill].open_hatch.clone().unwrap();
    assert_eq!(path.paths.len(), 2);
    assert!(path.paths[1].sources.is_empty());
    assert_eq!(path.paths[0].sources, vec![outer]);
    assert_eq!(path.paths[0].edges.len(), 2);
    cadcraft_io::dwg_worker::allow_in_process();
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2004), binary: false };
    let bytes = cadcraft_io::write_with(&d, "test.dwg", &opts).unwrap();
    let back = cadcraft_io::read(&bytes, "test.dwg").unwrap();
    assert!(hatches(&back)[0].associative && hatches(&back)[0].loops.is_empty());
    assert_eq!(back.foreign.entities[&fill].open_hatch.as_ref(), Some(&path));
    d.model.remove(outer);
    let without = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    assert!(without.foreign.entities.get(&fill).and_then(|e| e.open_hatch.as_ref()).is_none());
}

#[test]
fn mixed_open_tail_is_kept_only_while_closed_siblings_are_unchanged() {
    let mut d = Drawing::new_imperial();
    let outer = poly(&mut d, square(0., 20.));
    let loops = vec![HatchLoop { vertices: square(0., 20.), outer: true, boundary_flags: None, sources: vec![outer] }];
    let fill = d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(loops, true))).unwrap();
    let mut tags = pairs(&write_dxf(&d));
    let start = tags.iter().position(|(c, v)| *c == 0 && v == "HATCH").unwrap();
    let count = start + tags[start..].iter().position(|(c, _)| *c == 91).unwrap();
    tags[count].1 = "2".into();
    let end = count + tags[count..].iter().position(|(c, _)| *c == 75).unwrap();
    tags.splice(end..end, pairs(&format!("92\n32\n93\n1\n72\n1\n10\n0\n20\n5\n11\n20\n21\n5\n97\n1\n330\n{}\n", outer.hex())));
    let mut d = read_dxf(join(&tags).as_bytes()).unwrap();
    let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(hatches(&back)[0].loops.len(), 1);
    assert_eq!(back.foreign.entities[&fill].open_hatch.as_ref().unwrap().paths.len(), 1);
    d.model.modify(fill, |e| {
        if let EntityKind::Hatch(h) = &mut e.kind {
            h.loops[0].vertices[0].p.x += 1.;
        }
    });
    let edited = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    assert!(edited.foreign.entities.get(&fill).and_then(|e| e.open_hatch.as_ref()).is_none());
}

/// A HATCH whose edge boundary has a spline edge with fit data (its own 97 count) followed by
/// the source objects, and hostile counts and handles.
#[test]
fn sources_after_spline_fit_data_and_hostile_counts() {
    let mut d = Drawing::new_imperial();
    let outer = poly(&mut d, square(0.0, 20.0));
    let loops = vec![HatchLoop { vertices: square(0.0, 20.0), outer: true, boundary_flags: None, sources: vec![outer] }];
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(loops, true))).expect("add");
    let p = pairs(&write_dxf(&d));
    let start = p.iter().position(|(c, v)| *c == 0 && v == "HATCH").expect("HATCH");
    let at = start + p.iter().skip(start).position(|(c, _)| *c == 92).expect("92");
    let end = at + p.iter().skip(at).position(|(c, _)| *c == 97).expect("97");
    assert_eq!(p.get(end + 1), Some(&(330, outer.hex())), "sources written after the boundary");
    let with = |boundary: &str, sources: &str| {
        let mut q: Vec<(i32, String)> = p[..at].to_vec();
        q.extend(pairs(boundary));
        q.extend(pairs(sources));
        q.extend(p[end + 2..].iter().cloned());
        read_dxf(join(&q).as_bytes()).expect("read")
    };
    let src = format!("97\n1\n330\n{}\n", outer.hex());
    // An edge boundary: one spline edge with two fit points.
    let spline = "92\n1\n93\n1\n72\n4\n94\n3\n73\n0\n74\n0\n95\n8\n96\n4\n40\n0\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n40\n1\n10\n0\n20\n0\n10\n20\n20\n0\n10\n20\n20\n20\n10\n0\n20\n20\n97\n2\n11\n0\n21\n0\n11\n0\n21\n20\n";
    assert_eq!(hatches(&with(spline, &src))[0].loops[0].sources, vec![outer]);
    // No fit data: the 97 after the control points is the source count, not a fit
    // count (pre-2010 files carry no fit block). Reading it as one loses the sources.
    let spline_no_fit = "92\n1\n93\n1\n72\n4\n94\n3\n73\n0\n74\n0\n95\n8\n96\n4\n40\n0\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n40\n1\n10\n0\n20\n0\n10\n20\n20\n0\n10\n20\n20\n20\n10\n0\n20\n20\n";
    assert_eq!(hatches(&with(spline_no_fit, &src))[0].loops[0].sources, vec![outer]);
    // In the R2004 compatibility bridge the final spline's fit count must not eat
    // the boundary's source count. Use a line to close the cubic before the spline.
    let closed = spline_no_fit.replacen("93\n1\n", "93\n2\n72\n1\n10\n0\n20\n20\n11\n0\n21\n0\n", 1);
    let drawing = with(&closed, &src);
    cadcraft_io::dwg_worker::allow_in_process();
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2004), binary: false };
    let bytes = cadcraft_io::write_with(&drawing, "test.dwg", &opts).unwrap();
    let back = cadcraft_io::read(&bytes, "test.dwg").unwrap();
    let saved = &hatches(&back)[0];
    assert!(saved.associative);
    assert_eq!(saved.loops[0].sources, vec![outer]);
    assert_eq!(saved.loops[0].boundary_flags, Some(1 | HatchLoop::SAMPLED_CURVE));
    // An explicit zero fit count on a non-final spline edge, followed by the next
    // edge, is skipped by the next edge's seek_code(72) — not read as a zero
    // source count that truncates the loop.
    let spline_zero_fit = format!("{}97\n0\n72\n1\n10\n0\n20\n0\n11\n1\n21\n1\n", spline_no_fit.replacen("93\n1\n", "93\n2\n", 1));
    assert_eq!(hatches(&with(&spline_zero_fit, &src))[0].loops[0].sources, vec![outer]);
    // A zero fit count on the final spline edge, followed by the source count:
    // the 97 0 reads as the (empty) fit block, and the sources still follow.
    let spline_final_zero_fit = format!("{spline_no_fit}97\n0\n");
    assert_eq!(hatches(&with(&spline_final_zero_fit, &src))[0].loops[0].sources, vec![outer]);
    // Fit points followed by tangent groups, then the sources.
    let spline_tangents = format!("{spline}41\n0\n42\n0\n41\n0\n42\n0\n");
    assert_eq!(hatches(&with(&spline_tangents, &src))[0].loops[0].sources, vec![outer]);
    let poly_loop = join(&p[at..end]);
    // Hostile: a huge count, unparsable and zero handles; a negative count.
    let back = with(&poly_loop, "97\n999999999999\n330\nZZZ\n330\n0\n330\n1F\n");
    assert_eq!(hatches(&back)[0].loops[0].sources, vec![Handle(0x1F)]);
    assert!(hatches(&with(&poly_loop, "97\n-5\n"))[0].loops[0].sources.is_empty());
}

/// The groups of the first record of type `kind` with handle `h`.
fn record(p: &[(i32, String)], kind: &str, h: Handle) -> Vec<(i32, String)> {
    let starts: Vec<usize> = p.iter().enumerate().filter(|(_, (c, _))| *c == 0).map(|(i, _)| i).collect();
    starts
        .iter()
        .enumerate()
        .map(|(n, &s)| p[s..starts.get(n + 1).copied().unwrap_or(p.len())].to_vec())
        .find(|r| r.first().is_some_and(|(_, v)| v == kind) && r.get(1) == Some(&(5, h.hex())))
        .unwrap_or_default()
}

/// An associative hatch inside a block keeps its boundary object, and the boundary carries the
/// hatch as a persistent reactor (as AutoCAD writes them), so a stretched boundary still drags
/// the fill along in AutoCAD (dynamic blocks).
#[test]
fn a_hatch_in_a_block_keeps_its_boundary_and_the_boundary_its_reactor() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_imperial();
    let mut b = Block::new("Tag");
    let outline = d.new_handle();
    let fill = d.new_handle();
    let k = EntityKind::LwPolyline(LwPolyline { vertices: square(0.0, 10.0), closed: true, const_width: 0.0, elevation: 0.0, plinegen: false });
    b.entities.push(Entity::new(outline, k));
    let loops = vec![HatchLoop { vertices: square(0.0, 10.0), outer: true, boundary_flags: None, sources: vec![outline] }];
    b.entities.push(Entity::new(fill, EntityKind::Hatch(hatch(loops, true))));
    d.blocks.insert("Tag".into(), std::sync::Arc::new(b));
    // A model-space hatch whose source is in the block is not linked to it.
    let stray = vec![HatchLoop { vertices: square(0.0, 10.0), outer: true, boundary_flags: None, sources: vec![outline] }];
    let other = d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(stray, true))).expect("add");
    let p = pairs(&write_dxf(&d));
    let poly = record(&p, "LWPOLYLINE", outline);
    let reactors = ["{ACAD_REACTORS", &fill.hex(), "}"].map(String::from);
    assert!(poly.windows(3).any(|w| w.iter().map(|(_, v)| v.clone()).eq(reactors.iter().cloned())), "{poly:?}");
    assert!(!poly.iter().any(|(c, v)| *c == 330 && *v == other.hex()), "{poly:?}");
    let h = record(&p, "HATCH", fill);
    let at = h.iter().position(|(c, _)| *c == 97).expect("97");
    assert_eq!(h[at..at + 2], [(97, "1".to_string()), (330, outline.hex())]);
    assert!(record(&p, "HATCH", other).contains(&(97, "0".to_string())));
    // Read back, from DXF and from DWG.
    let back = read_dxf(join(&p).as_bytes()).expect("read");
    let dwg = cadcraft_io::write(&d, "x.dwg").expect("dwg");
    let from_dwg = cadcraft_io::read(&dwg, "x.dwg").expect("read dwg");
    for (what, back) in [("dxf", &back), ("dwg", &from_dwg)] {
        let blk = back.block("Tag").expect("block");
        let sources: Vec<Vec<Handle>> = blk
            .entities
            .iter()
            .filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.loops.iter().flat_map(|l| l.sources.clone()).collect()) } else { None })
            .collect();
        assert_eq!(sources, vec![vec![outline]], "{what}");
    }
}

#[test]
fn spline_boundary_survives_resave_but_does_not_override_an_edited_loop() {
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nHATCH\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n\
               10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n0\n91\n1\n92\n1\n93\n2\n\
               72\n4\n94\n2\n73\n0\n74\n0\n95\n6\n96\n3\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n\
               10\n0\n20\n0\n10\n5\n20\n10\n10\n10\n20\n0\n97\n0\n72\n1\n10\n10\n20\n0\n11\n0\n21\n0\n\
               97\n0\n75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n";
    let mut drawing = read_dxf(dxf.as_bytes()).unwrap();
    let original = hatches(&drawing)[0].loops[0].clone();
    assert_eq!(original.boundary_flags, Some(1 | HatchLoop::SAMPLED_CURVE));
    for _ in 0..2 {
        let saved = write_dxf(&drawing);
        assert!(pairs(&saved).windows(2).any(|p| p[0] == (72, "4".into()) && p[1] == (94, "2".into())));
        drawing = read_dxf(saved.as_bytes()).unwrap();
        assert_eq!(hatches(&drawing)[0].loops[0], original);
    }
    drawing
        .modify_entity(Handle(0x100), |e| {
            if let EntityKind::Hatch(h) = &mut e.kind {
                h.loops[0].vertices[1].p.y += 1.;
            }
        })
        .unwrap();
    let edited = hatches(&drawing)[0].loops[0].clone();
    let reopened = read_dxf(write_dxf(&drawing).as_bytes()).unwrap();
    let actual = &hatches(&reopened)[0].loops[0];
    assert_eq!(actual.boundary_flags, Some(3));
    assert_eq!(actual.vertices, edited.vertices);
    assert_ne!(actual.vertices, original.vertices);
}

#[test]
fn dense_closed_spline_rechecks_every_sample_before_replay() {
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nHATCH\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n\
               10\n0\n20\n0\n30\n0\n2\nSOLID\n70\n1\n71\n0\n91\n1\n92\n1\n93\n1\n\
               72\n4\n94\n3\n73\n0\n74\n0\n95\n8\n96\n4\n40\n0\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n40\n1\n\
               10\n0\n20\n0\n10\n10000\n20\n10000\n10\n10000\n20\n0\n10\n0\n20\n0\n97\n0\n97\n0\n75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n";
    let mut d = read_dxf(dxf.as_bytes()).unwrap();
    let paths = d.foreign.entities[&Handle(0x100)].hatch_paths.as_ref().unwrap();
    assert!(paths[&0].vertices.is_none());
    let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(hatches(&back)[0].loops, hatches(&d)[0].loops);
    d.modify_entity(Handle(0x100), |e| {
        if let EntityKind::Hatch(h) = &mut e.kind {
            h.loops[0].vertices[128].p.x += 1.;
        }
    })
    .unwrap();
    let back = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(hatches(&back)[0].loops[0].vertices, hatches(&d)[0].loops[0].vertices);
}
