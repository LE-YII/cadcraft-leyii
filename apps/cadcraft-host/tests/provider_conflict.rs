//! The partial host must run in its own process, separate from the full-host test.
use cadcraft_engine::cmd::file;

#[test]
fn a_partial_provider_rejects_the_entire_shared_bundle() {
    assert!(file::set_image_decoder(|_| Err("standalone".into())));
    assert!(cadcraft_host::install_io().is_err());
    assert!(file::io().is_none());
    assert!(file::entity_codec().is_none());
    assert!(file::write_as().is_none());
    assert!(!file::set_image_decoder(|_| Err("different".into())));
}
