//! Guard the exception to the default DWG 2004 floor. Never silently upgrade
//! a DWG 2000 on QSAVE or discard known incompatible edits to keep AC1015.
use cadcraft_color::Color;
use cadcraft_doc::{Drawing, EntityKind, TableStyle, Transparency};

pub const UNSUPPORTED: &str =
    "DWG 2000 cannot retain these colours, fills, transparency or tables. Nothing was saved. Use SAVEAS with a newer version.";

fn rgb(color: Color) -> bool {
    matches!(color, Color::True(_))
}

pub(super) fn requires_newer_version(d: &Drawing) -> bool {
    // Drawings with no stored table styles still have a built-in Standard.
    if d.table_styles.len() > 1
        || d.table_styles.iter().any(|s| *s != TableStyle::default() && *s != TableStyle::metric())
        || d.layers.iter().any(|l| !l.name.contains('|') && (rgb(l.color) || l.transparency != 0))
        || d.dim_styles
            .iter()
            .any(|s| !s.name.contains('|') && [s.dim_line_color, s.ext_line_color, s.text_color, s.text_fill_color].into_iter().any(rgb))
        || d.mline_styles.iter().any(|s| !s.name.contains('|') && (s.fill.is_some_and(rgb) || s.elements.iter().any(|e| rgb(e.color))))
    {
        return true;
    }
    std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .chain(d.blocks.values().filter(|b| b.xref_path.is_none()).map(|b| &b.entities))
        .flat_map(|space| space.iter())
        .any(|e| {
            rgb(e.common.color)
                || e.common.transparency != Transparency::ByLayer
                || match &e.kind {
                    EntityKind::Hatch(h) => h.gradient.is_some() || h.background.is_some(),
                    EntityKind::MText(t) => t.background.is_some(),
                    EntityKind::Table(_) => true,
                    EntityKind::AttDef(a) => a.props.color.is_some_and(rgb),
                    EntityKind::Insert(i) => i.attribs.iter().any(|a| a.props.color.is_some_and(rgb)),
                    _ => false,
                }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use serde_json::json;

    #[test]
    fn default_styles_are_safe_but_custom_styles_transparency_and_gradients_are_not() {
        for mut d in [Drawing::new_imperial(), Drawing::new_metric()] {
            assert!(!requires_newer_version(&d));
            d.layers[0].transparency = 50;
            assert!(requires_newer_version(&d));
            d.layers[0].transparency = 0;
            d.table_styles[0].text_height = 7.5;
            assert!(requires_newer_version(&d));
        }
        let mut s = Session::new();
        s.execute("rectang", &json!({"p1":[0,0],"p2":[10,10]})).unwrap();
        assert!(!requires_newer_version(s.doc().unwrap()));
        s.execute("gradient", &json!({"points":[[5,5]],"color1":"1","color2":"3"})).unwrap();
        assert!(requires_newer_version(s.doc().unwrap()));
        s.execute("u", &json!({})).unwrap();
        assert!(!requires_newer_version(s.doc().unwrap()));
    }
}
