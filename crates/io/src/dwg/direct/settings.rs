use super::{Drawing, Vec3};
use cadcraft_doc::HVal;
use craft_dwg::direct::Settings;
pub(super) fn restore(d: &mut Drawing, s: &Settings) -> Option<()> {
    // Only deviations from the selected style are editor overrides.
    let style = d.dim_style(d.header.get("DIMSTYLE")?.as_str()?)?;
    let overrides = [
        ("DIMDEC", s.dim_decimals, i16::from(style.decimals)),
        ("DIMTAD", s.dim_above, i16::from(style.text_above)),
        ("DIMTIH", i16::from(s.dim_inside), i16::from(style.text_inside_horizontal)),
    ];
    let h = &mut d.header;
    h.set_f64("DIMSCALE", s.dim_scale);
    for (name, value, default) in overrides {
        if value != default {
            h.set_i64(name, i64::from(value));
        }
    }
    h.set_i64("PDMODE", i64::from(s.point_mode));
    h.set_f64("PDSIZE", s.point_size);
    h.set_f64("CELTSCALE", s.entity_scale);
    h.set_i64("LUNITS", i64::from(s.linear));
    h.set_i64("AUNITS", i64::from(s.angular));
    h.set_i64("AUPREC", i64::from(s.angle_precision));
    h.set_f64("ANGBASE", s.angle_base);
    h.set_i64("ANGDIR", i64::from(s.clockwise));
    h.set_i64("FILLMODE", i64::from(s.fill));
    h.set_f64("FILLETRAD", s.fillet);
    h.set_i64("INSUNITS", i64::from(s.units));
    h.set_i64("LUPREC", i64::from(s.precision));
    h.set_i64("MIRRTEXT", i64::from(s.mirror_text));
    let [x, y, z] = s.insertion;
    h.set("INSBASE", HVal::Point(Vec3::new(x, y, z)));
    for (name, [x, y]) in [("LIMMIN", s.min), ("LIMMAX", s.max)] {
        h.set(name, HVal::Point(Vec3::new(x, y, 0.)));
    }
    Some(())
}
pub(super) fn project(d: &Drawing, base: &mut Drawing) -> Option<Settings> {
    let h = &d.header;
    let p = h.point("INSBASE")?;
    let xy = |name| h.point(name).map(|p| [p.x, p.y]);
    let style = d.dim_style(h.get("DIMSTYLE")?.as_str()?)?;
    let s = Settings {
        dim_scale: h.get("DIMSCALE")?.as_f64()?,
        dim_decimals: h.i64("DIMDEC", i64::from(style.decimals)).try_into().ok()?,
        dim_above: h.i64("DIMTAD", i64::from(style.text_above)).try_into().ok()?,
        dim_inside: h.i64("DIMTIH", i64::from(style.text_inside_horizontal)) == 1,
        point_mode: h.get("PDMODE")?.as_i64()?.try_into().ok()?,
        point_size: h.get("PDSIZE")?.as_f64()?,
        entity_scale: h.get("CELTSCALE")?.as_f64()?,
        linear: h.get("LUNITS")?.as_i64()?.try_into().ok()?,
        angular: h.get("AUNITS")?.as_i64()?.try_into().ok()?,
        angle_precision: h.get("AUPREC")?.as_i64()?.try_into().ok()?,
        angle_base: h.get("ANGBASE")?.as_f64()?,
        clockwise: h.get("ANGDIR")?.as_i64()? == 1,
        fill: h.get("FILLMODE")?.as_i64()? == 1,
        fillet: h.get("FILLETRAD")?.as_f64()?,
        units: h.get("INSUNITS")?.as_i64()?.try_into().ok()?,
        precision: h.get("LUPREC")?.as_i64()?.try_into().ok()?,
        mirror_text: h.get("MIRRTEXT")?.as_i64()? == 1,
        insertion: [p.x, p.y, p.z],
        min: xy("LIMMIN")?,
        max: xy("LIMMAX")?,
    };
    restore(base, &s)?;
    Some(s)
}
