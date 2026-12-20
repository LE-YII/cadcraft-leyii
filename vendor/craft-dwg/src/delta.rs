//! Bounded edit vocabulary shared by the host and its isolated native encoder.
//! A marker is never a valid standalone metadata snapshot for the DXF encoder.
pub(crate) const NATIVE: &[u8] = b"native-merge-v1";
pub const MAX_EDITS: usize = 100_000;
pub const MAX_NAME: usize = 1024;
pub const MAX_DELTA: usize = 16 << 20;
pub const LIMIT: &str = "DWG: native edit limit exceeded";
pub const UNSUPPORTED: &str = "DWG: cannot safely merge these edits with native plug-in records";
pub const VERSION: &str = "DWG: native plug-in records require the original DWG version";
pub const LINKED: &str = "DWG: an edited entity is linked to application data";
pub const MISMATCH: &str = "DWG: native plug-in records or edits changed on readback";

pub fn required(records: &[u8]) -> bool {
    records == NATIVE
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(no_dwg_bridge), derive(serde::Serialize, serde::Deserialize))]
pub enum Owner {
    Model,
    Block(String),
    Layout(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(no_dwg_bridge), derive(serde::Serialize, serde::Deserialize))]
pub enum Shape {
    Line([f64; 3], [f64; 3]),
    Circle([f64; 3], f64),
    Arc([f64; 3], f64, f64, f64),
    Point([f64; 3]),
}

#[derive(Debug)]
#[cfg_attr(not(no_dwg_bridge), derive(serde::Serialize, serde::Deserialize))]
pub struct Edit {
    pub handle: u64,
    pub owner: Owner,
    pub layer: String,
    pub before: Option<Shape>,
    pub after: Option<Shape>,
}

#[cfg(not(no_dwg_bridge))]
pub fn encode(source: &[u8], version: &str, edits: &[Edit]) -> Result<Vec<u8>, String> {
    if source.len() > super::Limits::DEFAULT.max_dwg_bytes || edits.len() > MAX_EDITS {
        return Err(LIMIT.into());
    }
    if version.len() != 6 || !source.starts_with(version.as_bytes()) {
        return Err(VERSION.into());
    }
    super::worker::merge(source, version, &frame(edits)?)
}

#[cfg(not(no_dwg_bridge))]
pub(super) fn frame(value: &(impl serde::Serialize + ?Sized)) -> Result<Vec<u8>, String> {
    use std::io::Write;
    // Bound serialization too, including escaping of names from the drawing.
    struct Frame(Vec<u8>);
    impl Write for Frame {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.0.len().saturating_add(data.len()) > MAX_DELTA {
                return Err(std::io::Error::other(LIMIT));
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut frame = Frame(Vec::new());
    serde_json::to_writer(&mut frame, value).map_err(|_| LIMIT)?;
    Ok(frame.0)
}

#[cfg(no_dwg_bridge)]
pub fn encode(_: &[u8], _: &str, _: &[Edit]) -> Result<Vec<u8>, String> {
    Err(UNSUPPORTED.into())
}
