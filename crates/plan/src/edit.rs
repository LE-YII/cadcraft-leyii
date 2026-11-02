//! The plan's command language: object-level edits an agent (or a user at the command line)
//! writes, instead of coordinates.
//!
//! ```text
//! W1 offset +120          # wall 1 moves 120 to its left
//! W2 move up 300           # wall 2 moves 300 up
//! A3 extend start 400      # axis 3 starts 400 further back
//! W4 trim W1               # cut wall 4 back to wall 1's centre line
//! W5 copy right 3000 array 3
//! O2 move +150             # door 2 slides 150 along its wall
//! O3 width 900
//! S1 name 客厅
//! W6 split 3000
//! W7 join W8
//! W9 delete
//! ```
//!
//! One command per line. `#` starts a comment. Object ids are the ones [`crate::Plan`] assigns;
//! a line naming an object that isn't there is reported, not silently skipped, so an agent can
//! correct itself. Chinese verbs (`移动`, `偏移`, `延申`, `修剪`, `删除`…) are accepted as well as
//! the English ones, since the interface is Chinese.

use cadcraft_geom::Vec2;

use crate::model::{Axis, Justify, Opening, OpeningKind, Plan, Side, Wall};

/// What applying a script did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditOutcome {
    /// The commands that ran, in order.
    pub applied: Vec<String>,
    /// The commands refused, with the reason.
    pub rejected: Vec<Rejected>,
    /// The plan ids the script created (new walls, openings, axes).
    pub created: Vec<String>,
    /// Ids the script removed.
    pub deleted: Vec<String>,
}

impl EditOutcome {
    pub fn is_empty(&self) -> bool {
        self.applied.is_empty() && self.rejected.is_empty()
    }
}

/// A command that did not run.
#[derive(Clone, Debug, PartialEq)]
pub struct Rejected {
    /// 1-based line number in the script.
    pub line: usize,
    pub command: String,
    pub reason: String,
}

/// Syntax help, for a command's parameter docs and for an agent that asks.
pub fn edit_help() -> &'static str {
    "One command per line: `ID verb args`. Walls (W): offset ±d | move dx,dy | move up|down|left|right d | \
     copy ... | array n ... | thickness d | justify center|left|right | split d | join W2 | trim W2 | reverse | axis A1|none | delete. \
     Axes (A): move ... | extend start|end d | trim start|end d | rotate deg | label text | delete. \
     Openings (O): move ±d | at d | width d | swing deg | hinge left|right | side left|right | sill d | height d | delete. \
     Spaces (S): name text | seed x,y | delete. Labels (T): text text | move dx,dy | height d | delete. \
     Add: `W add x,y x,y [thickness]`, `A add x,y x,y [label]`, `O add W1 door|window|opening at [width] [hinge]`, `T add x,y text`. \
     `#` starts a comment. Chinese verbs are accepted."
}

/// Apply a script. Commands run in order; a refused line leaves the plan as it was for that line
/// and the rest still run, so one bad id does not throw away the good work before it.
pub fn apply(p: &mut Plan, script: &str) -> EditOutcome {
    let mut out = EditOutcome::default();
    for (i, raw) in script.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        match run(p, line, &mut out) {
            Ok(()) => out.applied.push(line.to_string()),
            Err(reason) => out.rejected.push(Rejected { line: i + 1, command: line.to_string(), reason }),
        }
    }
    if !out.applied.is_empty() {
        p.touch();
        p.follow_axes();
    }
    out
}

fn tokens(line: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    v.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        v.push(cur);
    }
    v
}

fn number(s: &str) -> Result<f64, String> {
    let t = s.trim();
    let v = t.parse::<f64>().map_err(|_| format!("`{t}` is not a number"))?;
    if !v.is_finite() { Err(format!("`{t}` is not a finite number")) } else { Ok(v) }
}

fn point(s: &str) -> Result<Vec2, String> {
    let (a, b) = s.split_once(',').ok_or_else(|| format!("`{s}` is not a point (write dx,dy)"))?;
    Ok(Vec2::new(number(a)?, number(b)?))
}

/// A displacement from `dx,dy`, or a direction word and a distance (`up 300`).
fn displacement(first: &str, second: Option<&str>) -> Result<Vec2, String> {
    match second {
        Some(rest) => {
            let d = number(rest)?;
            let dir = direction(first).ok_or_else(|| format!("`{first}` is not a direction (up, down, left, right)"))?;
            Ok(dir * d)
        }
        None => point(first),
    }
}

/// The signed distance an offset moves a wall: positive to its left.
fn offset_amount(args: &[String]) -> Result<f64, String> {
    match args {
        [d] => number(d),
        [dir, d] => {
            let d = number(d)?;
            match dir.trim().to_ascii_lowercase().as_str() {
                "left" | "左" => Ok(d),
                "right" | "右" => Ok(-d),
                other => Err(format!("`{other}` is not a side (left or right)")),
            }
        }
        _ => Err("offset needs a distance (or a direction and a distance)".into()),
    }
}

fn direction(word: &str) -> Option<Vec2> {
    match word.trim().to_ascii_lowercase().as_str() {
        "up" | "上" | "+y" => Some(Vec2::Y),
        "down" | "下" | "-y" => Some(Vec2::new(0.0, -1.0)),
        "left" | "左" | "-x" => Some(Vec2::new(-1.0, 0.0)),
        "right" | "右" | "+x" => Some(Vec2::X),
        _ => None,
    }
}

/// A path moved off itself by `d` (left of its direction when positive), mitred at bends.
pub(crate) fn offset_path(path: &[Vec2], d: f64) -> Vec<Vec2> {
    let n = path.len();
    if n < 2 || d == 0.0 {
        return path.to_vec();
    }
    let dirs: Vec<Vec2> = path
        .windows(2)
        .filter_map(|w| match w {
            [a, b] if a.dist(*b) > 1e-12 => Some((*b - *a).normalized()),
            _ => None,
        })
        .collect();
    let Some(first) = dirs.first().copied() else { return path.to_vec() };
    let mut out = vec![path[0] + first.perp() * d];
    for k in 1..n {
        let prev = dirs.get(k.saturating_sub(1)).copied().unwrap_or(first);
        let cur = dirs.get(k).copied().unwrap_or(prev);
        let at = path[k];
        if prev.cross(cur).abs() < 1e-9 {
            out.push(at + prev.perp() * d);
            continue;
        }
        // Two offset segments meet where their endless lines cross; past a hairpin the far
        // intersection would throw the path across the drawing, so the corner point wins then.
        let a = path[k - 1] + prev.perp() * d;
        let b = at + cur.perp() * d;
        let joint = cadcraft_geom::line_line_infinite(a, a + prev, b, b + cur).map(|(p, _, _)| p).filter(|p| p.dist(at) <= d.abs() * 8.0 + 1.0);
        out.push(joint.unwrap_or(b));
    }
    out
}

/// Classify the id: the object kind it names.
fn kind_of(id: &str) -> Option<&'static str> {
    match id.chars().next()?.to_ascii_uppercase() {
        'A' => Some("axis"),
        'W' => Some("wall"),
        'O' => Some("opening"),
        'S' => Some("space"),
        'T' | 'L' => Some("label"),
        _ => None,
    }
}

fn is(verb: &str, words: &[&str]) -> bool {
    words.contains(&verb)
}

fn run(p: &mut Plan, line: &str, out: &mut EditOutcome) -> Result<(), String> {
    let t = tokens(line);
    let Some(id) = t.first() else { return Ok(()) };
    let verb = t.get(1).map(|v| v.to_ascii_lowercase()).unwrap_or_default();
    let args: Vec<String> = t.iter().skip(2).cloned().collect();
    match kind_of(id).ok_or_else(|| format!("`{id}` is not an object id (A1, W1, O1, S1 or T1)"))? {
        "axis" => axis(p, id, &verb, &args, out),
        "wall" => wall(p, id, &verb, &args, out),
        "opening" => opening(p, id, &verb, &args, out),
        "space" => space(p, id, &verb, &args, out),
        "label" => label(p, id, &verb, &args, out),
        other => Err(format!("{other} ids cannot be edited")),
    }
}

/// The `i`-th argument, or a message naming the verb that wanted it.
fn arg<'a>(args: &'a [String], verb: &str, i: usize) -> Result<&'a str, String> {
    args.get(i).map(String::as_str).ok_or_else(|| format!("`{verb}` needs an argument"))
}

fn axis(p: &mut Plan, id: &str, verb: &str, args: &[String], out: &mut EditOutcome) -> Result<(), String> {
    if is(verb, &["add", "添加", "新建"]) {
        let a = point(arg(args, verb, 0)?)?;
        let b = point(arg(args, verb, 1)?)?;
        if a.dist(b) < 1.0 {
            return Err("an axis needs two different points".into());
        }
        let new_id = p.next_id("A");
        p.axes.push(Axis { id: new_id.clone(), a, b, label: args.get(2).cloned().unwrap_or_default(), bubble: true });
        out.created.push(new_id);
        return Ok(());
    }
    let Some(i) = p.axes.iter().position(|a| a.id == id) else { return Err(format!("no axis `{id}`")) };
    if is(verb, &["delete", "删除"]) {
        p.axes.remove(i);
        out.deleted.push(id.to_string());
        return Ok(());
    }
    let axis = p.axes.get_mut(i).ok_or_else(|| format!("no axis `{id}`"))?;
    match verb {
        "move" | "移动" => {
            let d = displacement(arg(args, verb, 0)?, args.get(1).map(String::as_str))?;
            axis.a += d;
            axis.b += d;
        }
        "extend" | "延申" | "延伸" | "trim" | "修剪" => {
            let end = arg(args, verb, 0)?.to_ascii_lowercase();
            let d = number(arg(args, verb, 1)?)?;
            let d = if is(verb, &["trim", "修剪"]) { -d } else { d };
            let delta = axis.dir() * d;
            match end.as_str() {
                "start" | "s" | "起点" | "起" => axis.a -= delta,
                "end" | "e" | "终点" | "末" => axis.b += delta,
                other => return Err(format!("`{other}` is not start or end")),
            }
            if axis.len() < 1.0 {
                return Err("the axis would collapse".into());
            }
        }
        "rotate" | "旋转" => {
            let a = number(arg(args, verb, 0)?)?.to_radians();
            let c = axis.a.mid(axis.b);
            axis.a = axis.a.rotate_about(c, a);
            axis.b = axis.b.rotate_about(c, a);
        }
        "label" | "标号" => axis.label = arg(args, verb, 0)?.to_string(),
        _ => return Err(format!("unknown axis command `{verb}`")),
    }
    Ok(())
}

fn wall(p: &mut Plan, id: &str, verb: &str, args: &[String], out: &mut EditOutcome) -> Result<(), String> {
    if is(verb, &["add", "添加", "新建"]) {
        let a = point(arg(args, verb, 0)?)?;
        let b = point(arg(args, verb, 1)?)?;
        let thickness = args.get(2).map(|s| number(s)).transpose()?.unwrap_or(200.0);
        let new_id = p.next_id("W");
        p.walls.push(Wall::straight(new_id.clone(), a, b, thickness));
        out.created.push(new_id);
        return Ok(());
    }
    let Some(i) = p.walls.iter().position(|w| w.id == id) else { return Err(format!("no wall `{id}`")) };
    if is(verb, &["delete", "删除"]) {
        p.walls.remove(i);
        out.deleted.push(id.to_string());
        return Ok(());
    }
    // Copy and array work on a snapshot: they add walls, so the wall they start from can't be
    // borrowed from the plan while it grows.
    if is(verb, &["copy", "复制", "array", "阵列"]) {
        let Some(source) = p.wall(id).cloned() else { return Err(format!("no wall `{id}`")) };
        let array = is(verb, &["array", "阵列"]);
        let (count, at) = if array {
            let n = number(args.first().ok_or_else(|| "array needs a count".to_string())?)? as usize;
            (n, 1)
        } else {
            (1, 0)
        };
        if !(1..=100).contains(&count) {
            return Err("a copy count must be between 1 and 100".into());
        }
        let first = args.get(at).ok_or_else(|| "a copy needs a displacement".to_string())?;
        let d = displacement(first, args.get(at + 1).map(String::as_str))?;
        let mut copies = Vec::with_capacity(count);
        let mut created = Vec::new();
        for k in 1..=count {
            let mut copy = source.clone();
            copy.id = p.next_id("W");
            copy.axis = None;
            copy.follow = false;
            for q in &mut copy.path {
                *q += d * k as f64;
            }
            for o in &mut copy.openings {
                o.id = p.next_id("O");
                created.push(o.id.clone());
            }
            created.push(copy.id.clone());
            copies.push(copy);
        }
        p.walls.extend(copies);
        out.created.extend(created);
        return Ok(());
    }
    // `join` and `trim` look at two walls, so they run before this wall is borrowed mutably.
    if is(verb, &["join", "合并"]) {
        let other = arg(args, verb, 0)?;
        return join(p, id, other, out);
    }
    if is(verb, &["trim", "修剪"]) {
        let other = arg(args, verb, 0)?;
        return trim(p, id, other);
    }
    let known_axes: Vec<String> = p.axes.iter().map(|a| a.id.clone()).collect();
    // `split` adds a wall, so its new id is taken before the wall is borrowed mutably.
    if is(verb, &["split", "打断"]) {
        let at = number(arg(args, verb, 0)?)?;
        let Some(wall) = p.wall(id).cloned() else { return Err(format!("no wall `{id}`")) };
        let total = wall.length();
        if at <= 1e-6 || at >= total - 1e-6 {
            return Err(format!("{at} is not inside the wall (0..{total})"));
        }
        let Some(cut) = wall.at(at) else { return Err("the split point is off the wall".into()) };
        let new_id = p.next_id("W");
        let mut right = Wall {
            id: new_id.clone(),
            axis: None,
            follow: false,
            path: vec![cut, wall.path.last().copied().unwrap_or(cut)],
            thickness: wall.thickness,
            justify: wall.justify,
            height: wall.height,
            openings: Vec::new(),
            note: wall.note.clone(),
        };
        let right_len = right.length();
        let mut left_openings = Vec::new();
        let mut moved = Vec::new();
        for o in &wall.openings {
            if o.at > at {
                let mut o = o.clone();
                o.at = (o.at - at).clamp(0.0, right_len);
                moved.push(o);
            } else {
                left_openings.push(o.clone());
            }
        }
        right.openings = moved;
        if let Some(w) = p.wall_mut(id) {
            w.path = vec![wall.path.first().copied().unwrap_or(cut), cut];
            w.openings = left_openings;
        }
        p.walls.push(right);
        out.created.push(new_id);
        return Ok(());
    }
    // `join` removes a wall and changes another; handled off the snapshot.
    let wall = p.walls.get_mut(i).ok_or_else(|| format!("no wall `{id}`"))?;
    match verb {
        "offset" | "偏移" => {
            let d = offset_amount(args)?;
            wall.path = offset_path(&wall.path, d);
            wall.axis = None;
            wall.follow = false;
        }
        "move" | "移动" => {
            let d = displacement(arg(args, verb, 0)?, args.get(1).map(String::as_str))?;
            for q in &mut wall.path {
                *q += d;
            }
            wall.axis = None;
            wall.follow = false;
        }
        "thickness" | "墙厚" | "厚" => {
            let th = number(arg(args, verb, 0)?)?;
            if !(crate::model::MIN_WALL..=crate::model::MAX_WALL).contains(&th) {
                return Err(format!("thickness {th} is out of range"));
            }
            wall.thickness = th;
        }
        "height" | "高" => wall.height = number(arg(args, verb, 0)?)?,
        "justify" | "对齐" => {
            wall.justify = match arg(args, verb, 0)?.to_ascii_lowercase().as_str() {
                "center" | "centre" | "c" | "中" => Justify::Center,
                "left" | "l" | "左" => Justify::Left,
                "right" | "r" | "右" => Justify::Right,
                other => return Err(format!("`{other}` is not center, left or right")),
            }
        }
        "axis" | "轴线" => {
            let a = arg(args, verb, 0)?;
            if a.eq_ignore_ascii_case("none") || a == "-" {
                wall.axis = None;
                wall.follow = false;
            } else {
                if !known_axes.iter().any(|x| x.eq_ignore_ascii_case(a)) {
                    return Err(format!("no axis `{a}`"));
                }
                wall.axis = Some(a.to_string());
                wall.follow = true;
            }
            let total = wall.length();
            for o in &mut wall.openings {
                o.at = o.at.clamp(0.0, total);
            }
        }
        "reverse" | "反转" => {
            wall.path.reverse();
            let total = wall.length();
            for o in &mut wall.openings {
                o.at = total - o.at;
                o.hinge = o.hinge.flipped();
                o.swing_side = o.swing_side.flipped();
            }
        }
        "note" | "备注" => wall.note = args.join(" "),
        _ => return Err(format!("unknown wall command `{verb}`")),
    }
    Ok(())
}

/// Trim wall `id` back to where its centre line meets wall `target`'s.
fn trim(p: &mut Plan, id: &str, target: &str) -> Result<(), String> {
    let (Some(other), Some(wall)) = (p.wall(target).cloned(), p.wall(id).cloned()) else { return Err(format!("no wall `{target}`")) };
    let Some((a, b)) = other.segments().next() else { return Err(format!("wall `{target}` has no length")) };
    let Some((c, d)) = wall.segments().next() else { return Err(format!("wall `{id}` has no length")) };
    let Some((x, _, _)) = cadcraft_geom::line_line_infinite(a, b, c, d) else { return Err("the walls are parallel".into()) };
    let dir = (d - c).normalized();
    let t = (x - c).dot(dir);
    let len = c.dist(d);
    if t <= 0.0 || t >= len {
        return Err("the walls meet outside the wall".into());
    }
    // The end farthest from the crossing is the one that goes.
    let keep_start = t > len / 2.0;
    if let Some(w) = p.wall_mut(id) {
        if keep_start {
            if let Some(last) = w.path.last_mut() {
                *last = x;
            }
        } else if let Some(first) = w.path.first_mut() {
            *first = x;
        }
        let total = w.length();
        for o in &mut w.openings {
            o.at = o.at.clamp(0.0, total);
        }
    }
    Ok(())
}

/// Merge wall `b` into wall `a` when they meet end to end.
fn join(p: &mut Plan, a: &str, b: &str, out: &mut EditOutcome) -> Result<(), String> {
    let Some(wa) = p.wall(a).cloned() else { return Err(format!("no wall `{a}`")) };
    let Some(wb) = p.wall(b).cloned() else { return Err(format!("no wall `{b}`")) };
    let (Some((_, ea)), Some((sb, _))) = (wa.segments().last(), wb.segments().next()) else { return Err("a wall has no length".into()) };
    if ea.dist(sb) > 1.0 {
        return Err(format!("`{a}` and `{b}` do not meet end to end"));
    }
    let base = wa.length();
    if let Some(w) = p.wall_mut(a) {
        w.path.extend(wb.path.iter().skip(1).copied());
        for o in &wb.openings {
            let mut o = o.clone();
            o.at += base;
            w.openings.push(o);
        }
    }
    p.walls.retain(|w| w.id != b);
    out.deleted.push(b.to_string());
    Ok(())
}

fn opening(p: &mut Plan, id: &str, verb: &str, args: &[String], out: &mut EditOutcome) -> Result<(), String> {
    if is(verb, &["add", "添加", "新建"]) {
        let wall_id = arg(args, verb, 0)?;
        if p.wall(wall_id).is_none() {
            return Err(format!("no wall `{wall_id}`"));
        }
        let kind = opening_kind(arg(args, verb, 1)?)?;
        let at = number(arg(args, verb, 2)?)?;
        let width = args.get(3).map(|s| number(s)).transpose()?.unwrap_or(match kind {
            OpeningKind::Door => 900.0,
            OpeningKind::Window => 1500.0,
            OpeningKind::Opening => 1200.0,
        });
        let new_id = p.next_id("O");
        let hinge = args.get(4).and_then(|s| Side::parse(s)).unwrap_or(Side::Left);
        let o = Opening {
            id: new_id.clone(),
            kind,
            at,
            width,
            hinge,
            swing_side: Side::Left,
            swing: 90.0,
            sill: if kind == OpeningKind::Window { 900.0 } else { 0.0 },
            height: if kind == OpeningKind::Window { 1500.0 } else { 2100.0 },
        };
        if let Some(w) = p.wall_mut(wall_id) {
            let total = w.length();
            w.openings.push(o);
            for o in &mut w.openings {
                let half = (o.width / 2.0).min(total / 2.0);
                o.at = o.at.clamp(half, (total - half).max(half));
            }
        }
        out.created.push(new_id);
        return Ok(());
    }
    let Some((wi, oi)) = p.find_opening(id).map(|(w, i)| (w.id.clone(), i)) else { return Err(format!("no opening `{id}`")) };
    if is(verb, &["delete", "删除"]) {
        if let Some(w) = p.wall_mut(&wi) {
            w.openings.remove(oi);
        }
        out.deleted.push(id.to_string());
        return Ok(());
    }
    let total = p.wall(&wi).map(Wall::length).unwrap_or(0.0);
    let Some(w) = p.wall_mut(&wi) else { return Err(format!("no opening `{id}`")) };
    let Some(o) = w.openings.get_mut(oi) else { return Err(format!("no opening `{id}`")) };
    match verb {
        "move" | "移动" => {
            let half = (o.width / 2.0).min(total / 2.0);
            o.at = (o.at + number(arg(args, verb, 0)?)?).clamp(half, (total - half).max(half));
        }
        "at" | "位置" => {
            let half = (o.width / 2.0).min(total / 2.0);
            o.at = number(arg(args, verb, 0)?)?.clamp(half, (total - half).max(half));
        }
        "width" | "宽" => {
            let v = number(arg(args, verb, 0)?)?;
            if !(crate::model::MIN_OPENING..=crate::model::MAX_OPENING).contains(&v) {
                return Err(format!("width {v} is out of range"));
            }
            o.width = v;
        }
        "swing" | "角度" | "开向" => o.swing = number(arg(args, verb, 0)?)?.clamp(0.0, 180.0),
        "hinge" | "铰链" => {
            let v = arg(args, verb, 0)?;
            o.hinge = Side::parse(v).ok_or_else(|| format!("`{v}` is not left or right"))?;
        }
        "side" | "朝向" => {
            let v = arg(args, verb, 0)?;
            o.swing_side = Side::parse(v).ok_or_else(|| format!("`{v}` is not left or right"))?;
        }
        "sill" | "窗台" => o.sill = number(arg(args, verb, 0)?)?,
        "height" | "高" => o.height = number(arg(args, verb, 0)?)?,
        "kind" | "类型" => o.kind = opening_kind(arg(args, verb, 0)?)?,
        _ => return Err(format!("unknown opening command `{verb}`")),
    }
    Ok(())
}

fn opening_kind(s: &str) -> Result<OpeningKind, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "door" | "d" | "门" => Ok(OpeningKind::Door),
        "window" | "win" | "w" | "窗" => Ok(OpeningKind::Window),
        "opening" | "hole" | "洞" | "洞口" => Ok(OpeningKind::Opening),
        other => Err(format!("`{other}` is not door, window or opening")),
    }
}

fn space(p: &mut Plan, id: &str, verb: &str, args: &[String], out: &mut EditOutcome) -> Result<(), String> {
    if is(verb, &["delete", "删除"]) {
        if !p.spaces.iter().any(|s| s.id == id) {
            return Err(format!("no space `{id}`"));
        }
        p.spaces.retain(|s| s.id != id);
        out.deleted.push(id.to_string());
        return Ok(());
    }
    let Some(s) = p.space_mut(id) else { return Err(format!("no space `{id}`")) };
    match verb {
        "name" | "命名" => s.name = arg(args, verb, 0)?.to_string(),
        "seed" | "点" => s.seed = point(arg(args, verb, 0)?)?,
        _ => return Err(format!("unknown space command `{verb}` (name, seed or delete)")),
    }
    Ok(())
}

fn label(p: &mut Plan, id: &str, verb: &str, args: &[String], out: &mut EditOutcome) -> Result<(), String> {
    if is(verb, &["add", "添加", "新建"]) {
        let at = point(arg(args, verb, 0)?)?;
        let text = arg(args, verb, 1)?.to_string();
        let new_id = p.next_id("T");
        p.labels.push(crate::model::Label { id: new_id.clone(), at, text, height: 250.0, rotation: 0.0 });
        out.created.push(new_id);
        return Ok(());
    }
    if is(verb, &["delete", "删除"]) {
        if !p.labels.iter().any(|l| l.id == id) {
            return Err(format!("no label `{id}`"));
        }
        p.labels.retain(|l| l.id != id);
        out.deleted.push(id.to_string());
        return Ok(());
    }
    let Some(l) = p.label_mut(id) else { return Err(format!("no label `{id}`")) };
    match verb {
        "text" | "文字" => l.text = arg(args, verb, 0)?.to_string(),
        "move" | "移动" => l.at += point(arg(args, verb, 0)?)?,
        "height" | "高" => l.height = number(arg(args, verb, 0)?)?,
        _ => return Err(format!("unknown label command `{verb}` (text, move, height or delete)")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Plan {
        let mut p = Plan::new("t");
        p.axes.push(Axis { id: "A1".into(), a: Vec2::ZERO, b: Vec2::new(6000.0, 0.0), label: String::new(), bubble: true });
        let mut w = Wall::straight("W1", Vec2::ZERO, Vec2::new(6000.0, 0.0), 200.0);
        w.axis = Some("A1".into());
        p.walls.push(w);
        p
    }

    fn room(p: &mut Plan) {
        p.spaces.push(crate::model::Space {
            id: "S1".into(),
            name: String::new(),
            seed: Vec2::ZERO,
            polygon: vec![Vec2::ZERO, Vec2::new(4000.0, 0.0), Vec2::new(4000.0, 3000.0)],
            centroid: Vec2::new(2000.0, 1000.0),
        });
    }

    #[test]
    fn a_wall_moves_off_its_axis() {
        let mut p = plan();
        let out = apply(&mut p, "W1 offset +120");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert!(p.walls[0].path.iter().all(|q| (q.y - 120.0).abs() < 1e-9), "{:?}", p.walls[0].path);
        assert_eq!(p.walls[0].axis, None, "an offset wall no longer follows its axis");
    }

    #[test]
    fn a_comment_and_blank_lines_are_ignored() {
        let mut p = plan();
        let out = apply(&mut p, "\n# a note\n   \nW1 thickness 240 # inside\n");
        assert_eq!(out.applied.len(), 1);
        assert_eq!(p.walls[0].thickness, 240.0);
    }

    #[test]
    fn a_bad_id_is_reported_with_its_line_and_the_rest_still_runs() {
        let mut p = plan();
        let out = apply(&mut p, "W9 thickness 300\nW1 thickness 240");
        assert_eq!(out.rejected.len(), 1);
        assert_eq!(out.rejected[0].line, 1);
        assert_eq!(out.applied.len(), 1);
        assert_eq!(p.walls[0].thickness, 240.0);
    }

    #[test]
    fn a_door_slides_and_resizes() {
        let mut p = plan();
        let out = apply(&mut p, "O1 add W1 door 3000 900");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let id = out.created.first().cloned().expect("a created opening");
        let out = apply(&mut p, &format!("{id} move +150\n{id} width 1000"));
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let o = p.walls[0].openings.first().cloned().expect("the opening");
        assert!((o.at - 3150.0).abs() < 1e-9);
        assert!((o.width - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn a_door_hangs_inside_its_wall() {
        let mut p = plan();
        apply(&mut p, "O1 add W1 door 100 900");
        let o = p.walls[0].openings.first().cloned().expect("the opening");
        assert!((o.at - 450.0).abs() < 1e-6, "{}", o.at);
    }

    #[test]
    fn splitting_keeps_openings_on_the_side_they_were() {
        let mut p = plan();
        apply(&mut p, "O1 add W1 door 1000 900");
        let out = apply(&mut p, "W1 split 3000");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(p.walls.len(), 2);
        assert_eq!(p.walls[0].openings.len(), 1);
        assert!(p.walls[1].openings.is_empty());
    }

    #[test]
    fn joining_two_walls_puts_the_openings_at_the_merged_distance() {
        let mut p = plan();
        p.walls.push(Wall::straight("W2", Vec2::new(6000.0, 0.0), Vec2::new(6000.0, 3000.0), 200.0));
        apply(&mut p, "O1 add W2 door 1000 900");
        let out = apply(&mut p, "W1 join W2");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(p.walls.len(), 1);
        let o = p.walls[0].openings.first().cloned().expect("the opening moved over");
        assert!((o.at - 7000.0).abs() < 1e-6, "{}", o.at);
    }

    #[test]
    fn trimming_ends_a_wall_at_another() {
        let mut p = plan();
        p.walls.push(Wall::straight("W2", Vec2::new(3000.0, -2000.0), Vec2::new(3000.0, 2000.0), 200.0));
        let out = apply(&mut p, "W2 trim W1");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let w = p.wall("W2").expect("wall 2");
        assert!(w.path.iter().all(|q| q.y >= -1e-6), "the lower half is gone: {:?}", w.path);
    }

    #[test]
    fn an_axis_moves_its_walls() {
        let mut p = plan();
        let out = apply(&mut p, "A1 move 0,+500");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(p.walls[0].path[0], Vec2::new(0.0, 500.0));
    }

    #[test]
    fn a_space_is_named() {
        let mut p = plan();
        room(&mut p);
        let out = apply(&mut p, "S1 name 客厅");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(p.spaces[0].display_name(), "客厅");
    }

    #[test]
    fn a_quoted_name_keeps_its_spaces() {
        let mut p = plan();
        room(&mut p);
        apply(&mut p, "S1 name \"主 卧室\"");
        assert_eq!(p.spaces[0].name, "主 卧室");
    }

    #[test]
    fn chinese_verbs_work() {
        let mut p = plan();
        let out = apply(&mut p, "W1 偏移 200\nW1 墙厚 300\nA1 延申 end 500");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(p.walls[0].thickness, 300.0);
        assert!(p.walls[0].path.iter().all(|q| (q.y - 200.0).abs() < 1e-9), "{:?}", p.walls[0].path);
        assert!((p.axes[0].len() - 6500.0).abs() < 1e-6);
    }

    #[test]
    fn help_names_every_verb_family() {
        let h = edit_help();
        for word in ["offset", "split", "join", "trim", "swing", "name", "array"] {
            assert!(h.contains(word), "{word} is not documented");
        }
    }

    #[test]
    fn a_rotation_turns_about_the_middle() {
        let mut p = plan();
        let out = apply(&mut p, "A1 rotate 90");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let a = p.axes.first().cloned().expect("axis 1");
        assert!((a.len() - 6000.0).abs() < 1e-6);
        assert!(a.a.x > a.b.x || a.a.y.abs() > 1.0);
    }

    #[test]
    fn reversing_a_wall_mirrors_its_door() {
        let mut p = plan();
        apply(&mut p, "O1 add W1 door 1000 900");
        let out = apply(&mut p, "W1 reverse");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        let o = p.walls[0].openings.first().cloned().expect("the door");
        assert!((o.at - 5000.0).abs() < 1e-6, "{}", o.at);
    }

    #[test]
    fn a_copy_carries_its_openings_with_new_ids() {
        let mut p = plan();
        apply(&mut p, "O1 add W1 door 1000 900");
        let out = apply(&mut p, "W1 copy up 3000");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(p.walls.len(), 2);
        let copy = p.walls.last().expect("the copy");
        assert_eq!(copy.openings.len(), 1);
        assert_ne!(copy.openings[0].id, "O1");
        assert!(copy.path.iter().all(|q| (q.y - 3000.0).abs() < 1e-9));
    }

    #[test]
    fn an_array_makes_the_number_asked_for() {
        let mut p = plan();
        let out = apply(&mut p, "W1 array 3 up 2500");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(p.walls.len(), 4);
        assert_eq!(out.created.len(), 3);
    }

    #[test]
    fn a_move_accepts_a_direction_word() {
        let mut p = plan();
        let out = apply(&mut p, "W1 move left 500");
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        assert_eq!(p.walls[0].path[0], Vec2::new(-500.0, 0.0));
    }
}
