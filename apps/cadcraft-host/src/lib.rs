//! Common engine adapters. File pickers, cancellable desktop reads, printers and
//! browser delivery remain with their respective hosts.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use cadcraft_engine::cmd::file::{self, EntityCodec, FileServices, IoHooks, NotedIo};

/// Install the format services shared by the desktop, CLI and browser before opening a drawing.
pub fn install_io() -> Result<(), &'static str> {
    file::install_services(&SERVICES)
}

static SERVICES: FileServices = FileServices {
    io: IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: Some(|d, space, opts| cadcraft_io::plotter::plot(d, space, opts).map_err(|e| e.to_string())),
    },
    // The same writers, with what an image draws short of the drawing (dashed lines past the
    // dash limit), so EXPORT, SAVEAS and PLOT can say so.
    noted_io: NotedIo {
        write: |d, name, options| {
            let background = match options.background {
                cadcraft_engine::cmd::file::ImageBackground::Transparent => cadcraft_io::svg::SvgBackground::Transparent,
                cadcraft_engine::cmd::file::ImageBackground::White => cadcraft_io::svg::SvgBackground::White,
            };
            cadcraft_io::write_framed_noted_with_svg(d, name, None, cadcraft_io::svg::SvgOptions { background, true_size: options.true_size })
                .map_err(|e| e.to_string())
        },
        plot: |d, space, opts| cadcraft_io::plotter::plot_noted(d, space, opts).map_err(|e| e.to_string()),
    },
    image_decoder: |b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()),
    dwg_copy_lost: cadcraft_io::dwg_copy_lost,
    dwg_copy: |d, version| {
        let (bytes, omitted, report) = cadcraft_io::compatible_dwg(d, version).map_err(|e| e.to_string())?;
        if let Some(reason) = report.proxy_fallback {
            return Err(format!("DWG: failed to preserve proxy records: {reason}"));
        }
        let mut notes = Vec::new();
        if report.dictionary_links_changed {
            notes.push("DWG: proxy dictionary links changed; plug-in dependencies may be incomplete.".to_string());
        }
        if report.native_merge_skipped {
            notes.push("DWG: native plug-in records were converted to proxies; plug-in editing may differ.".to_string());
        }
        Ok((bytes, omitted, notes, report.dictionary_links_changed))
    },
    write_as: |d, name, o| {
        cadcraft_io::write_with(d, name, &cadcraft_io::SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string())
    },
    pdf_import: |bytes, options| cadcraft_io::pdf_read::read_json(bytes, options).map_err(|e| e.to_string()),
    // AutoLISP's entget, entmake and entmod see entities as DXF groups.
    entity_codec: EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups },
    // ... and one record after an entity's own (an INSERT's ATTRIBs and SEQEND) for `entnext`.
    entity_sub_record: cadcraft_io::entity_sub_record,
    // ... and non-graphic objects (tables, dictionaries, layouts) as DXF records.
    object_records: cadcraft_io::object_records,
    // What a DXF before 2007 leaves out for its proxies' string streams (#3229).
    proxies_lost: cadcraft_io::proxies_lost,
    dwg_compat_lost: cadcraft_io::dwg_compat_lost,
    dxf_compat_lost: cadcraft_io::dxf_compat_lost,
    recovery_write: |d| cadcraft_io::write_recovery(d).map_err(|e| e.to_string()),
    dwg_notes: cadcraft_io::dwg_notes,
};

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn shared_services_are_idempotent_and_cannot_be_partially_replaced() {
        assert!(file::io().is_none());
        install_io().unwrap();
        install_io().unwrap();
        assert!(!file::set_image_decoder(|_| Err("replacement".into())));
        assert!(std::ptr::eq(file::io().unwrap(), &SERVICES.io));
        assert!(std::ptr::eq(file::entity_codec().unwrap(), &SERVICES.entity_codec));
        assert!(file::write_as().is_some());
        assert_ne!(file::image_decoder().unwrap()(&[]).err().as_deref(), Some("replacement"));
    }
}
