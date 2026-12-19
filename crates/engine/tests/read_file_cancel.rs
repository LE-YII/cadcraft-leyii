//! A background open can be cancelled (#3830): `read_file_with` stops at its checks with an error
//! ending in `OPEN_CANCELLED`, hands its `ReadControl` to the installed controlled reader, and a
//! read cancelled while the reader runs is reported as cancelled, not as a drawing. `read_file`
//! keeps the plain `IoHooks::read`.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::Mutex;

use cadcraft_doc::Drawing;
use cadcraft_doc::read_control::{ReadControl, ReadStage};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, OPEN_CANCELLED, read_file, read_file_with, set_controlled_read, set_io};
use serde_json::json;

/// The names the plain reader ([`IoHooks::read`]) was given. Tests run in parallel, so each
/// looks only for its own file names.
static PLAIN_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The names the controlled reader was given.
static CONTROLLED_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn read_by(reader: &Mutex<Vec<String>>, name: &str) -> usize {
    reader.lock().unwrap().iter().filter(|s| s.contains(name)).count()
}

/// The controlled reader: reports a stage, and for a file named `cancel-inside` cancels its own
/// control, as a person pressing Cancel while the reader runs would.
fn controlled(_bytes: &[u8], name: &str, control: &ReadControl) -> Result<Drawing, String> {
    CONTROLLED_NAMES.lock().unwrap().push(name.to_string());
    control.report(ReadStage::ReadingRecords, 1, 2);
    #[cfg(windows)]
    if name.ends_with("lease-during-decode.dxf") {
        let writer = || std::fs::OpenOptions::new().write(true).open(name);
        assert_eq!(writer().unwrap_err().raw_os_error(), Some(32));
        std::thread::scope(|scope| scope.spawn(|| control.cancel()).join().unwrap());
        assert!(writer().is_ok(), "Cancel must release the lease before this decoder returns");
    }
    if name.contains("cancel-inside") {
        control.cancel();
    }
    Ok(Drawing::new_metric())
}

fn install() {
    set_io(IoHooks {
        read: |_, name| {
            #[cfg(windows)]
            if name.ends_with("recover-lease.dxf") {
                assert_eq!(std::fs::OpenOptions::new().write(true).open(name).unwrap_err().raw_os_error(), Some(32));
            }
            if name.ends_with("recover-race.dxf") {
                std::fs::write(name, b"a newer drawing").unwrap();
            }
            PLAIN_NAMES.lock().unwrap().push(name.to_string());
            Ok(Drawing::new_metric())
        },
        write: |_, _| Ok(Vec::new()),
        plot: None,
    });
    set_controlled_read(controlled);
}

struct Dir(std::path::PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("cadcraft-read-cancel-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn file(&self, name: &str) -> std::path::PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, b"0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n").unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_read_cancelled_before_it_starts_runs_no_reader() {
    install();
    let dir = Dir::new("before");
    let p = dir.file("cancelled-first.dxf");
    let control = ReadControl::new();
    control.cancel();
    let e = read_file_with(&p, &control).err().expect("a cancelled read is an error");
    assert!(e.ends_with(OPEN_CANCELLED) && e.contains("cancelled-first.dxf"), "{e}");
    let read = || (read_by(&CONTROLLED_NAMES, "cancelled-first"), read_by(&PLAIN_NAMES, "cancelled-first"));
    assert_eq!(read(), (0, 0), "no reader ran for the cancelled read");
    assert_eq!(control.progress(), (ReadStage::Starting, None), "not even the file was read");
    // The same file, not cancelled, goes to the controlled reader and not the plain one.
    assert!(read_file_with(&p, &ReadControl::new()).is_ok());
    assert_eq!(read(), (1, 0), "with a control, the controlled reader reads it");
}

#[test]
fn the_controlled_reader_gets_the_control_and_the_read_ends_finishing() {
    install();
    let dir = Dir::new("stages");
    let p = dir.file("plan.dxf");
    let control = ReadControl::new();
    let f = read_file_with(&p, &control);
    assert!(f.is_ok(), "{:?}", f.err());
    assert_eq!(control.progress(), (ReadStage::Finishing, None), "file, records, then finishing");
    // Finishing is set whichever reader ran: the controlled one is the reader that read it.
    assert_eq!((read_by(&CONTROLLED_NAMES, "plan.dxf"), read_by(&PLAIN_NAMES, "plan.dxf")), (1, 0));
}

#[test]
fn a_read_cancelled_while_the_reader_runs_is_reported_as_cancelled() {
    install();
    let dir = Dir::new("inside");
    let p = dir.file("cancel-inside.dxf");
    let e = read_file_with(&p, &ReadControl::new()).err().expect("the drawing read after the cancel is dropped");
    assert!(e.ends_with(OPEN_CANCELLED) && e.contains("cancel-inside.dxf"), "named like any failed open: {e}");
}

#[test]
fn read_file_without_a_control_still_opens_and_reports_errors_as_before() {
    install();
    let dir = Dir::new("plain");
    assert!(read_file(&dir.file("plain-only.dxf")).is_ok());
    assert_eq!((read_by(&PLAIN_NAMES, "plain-only"), read_by(&CONTROLLED_NAMES, "plain-only")), (1, 0), "read_file keeps IoHooks::read");
    let missing = dir.0.join("missing.dxf");
    let e = read_file(&missing).err().expect("a missing file is an error");
    assert!(!e.ends_with(OPEN_CANCELLED), "a failure is not a cancel: {e}");
}

#[test]
fn open_background_open_and_recover_preserve_the_same_source_but_not_for_a_copy() {
    install();
    let dir = Dir::new("binary-source");
    let path = dir.file("binary.dxf");
    let bytes = cadcraft_io::write_with(&Drawing::new_metric(), &path, &cadcraft_io::SaveOptions { version: None, binary: true }).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let stamp = cadcraft_engine::disk_stamp::DiskStamp::of(&bytes);
    for command in ["open", "background", "recover", "copy"] {
        let mut s = Session::empty();
        match command {
            "background" => s.finish_open(read_file(&path).unwrap()).unwrap(),
            "copy" => s.execute("recover", &json!({"path":path,"copy":true})).unwrap(),
            _ => s.execute(command, &json!({"path":path})).unwrap(),
        };
        let st = s.state().unwrap();
        let original = command != "copy";
        assert_eq!(st.path.as_deref(), original.then_some(path.to_str().unwrap()), "{command}");
        assert_eq!(st.disk, original.then_some(stamp), "{command}");
        assert_eq!(st.binary_dxf, original, "{command}");
    }
}

#[test]
fn recover_compares_against_the_bytes_it_actually_read() {
    install();
    let dir = Dir::new("recover-race");
    let path = dir.file("recover-race.dxf");
    let mut s = Session::empty();
    s.execute("recover", &json!({"path":path})).unwrap();
    let err = s.execute("qsave", &json!({})).unwrap_err().to_string();
    assert!(err.contains("changed on disk"), "{err}");
    assert_eq!(std::fs::read(path).unwrap(), b"a newer drawing");
}

#[cfg(windows)]
#[test]
fn recover_reserves_before_decoding_but_an_unsaved_copy_does_not() {
    install();
    let dir = Dir::new("recover-lease");
    let path = dir.file("recover-lease.dxf");
    let writer = || std::fs::OpenOptions::new().write(true).open(&path);
    let mut s = Session::empty();
    s.protect_drawings = true;
    s.execute("recover", &json!({"path":path})).unwrap();
    assert!(s.state().unwrap().disk.is_some());
    assert!(!s.state().unwrap().read_only());
    assert!(writer().is_err());
    let mut other = Session::empty();
    other.protect_drawings = true;
    other.execute("recover", &json!({"path":path})).unwrap();
    assert!(other.state().unwrap().read_only());
    drop(s);
    assert!(writer().is_ok());
    assert!(other.execute("qsave", &json!({"overwrite":true})).is_err());
    let copy = dir.file("copy.dxf");
    other.execute("recover", &json!({"path":copy,"copy":true})).unwrap();
    let st = other.state().unwrap();
    assert!(st.path.is_none() && st.disk.is_none() && !st.read_only());
    assert!(std::fs::OpenOptions::new().write(true).open(copy).is_ok());
}

#[cfg(windows)]
#[test]
fn cancel_releases_only_pending_desktop_leases() {
    use cadcraft_engine::cmd::file::{finish_open, read_desktop};
    install();
    let dir = Dir::new("lease-cancel");
    let decoding = dir.file("lease-during-decode.dxf");
    let err = read_desktop(&decoding, &ReadControl::new(), false).unwrap().err().unwrap();
    assert!(err.ends_with(OPEN_CANCELLED), "{err}");

    let path = dir.file("pending.dxf");
    let writer = || std::fs::OpenOptions::new().write(true).open(&path);
    let mut s = Session::empty();
    let control = ReadControl::new();
    let pending = read_desktop(&path, &control, false).unwrap().unwrap();
    assert!(writer().is_err());
    control.cancel();
    assert!(writer().is_ok());
    assert!(finish_open(&mut s, pending).is_err());
    assert!(s.docs.is_empty());

    let control = ReadControl::new();
    let ready = read_desktop(&path, &control, false).unwrap().unwrap();
    finish_open(&mut s, ready).unwrap();
    control.cancel();
    assert!(writer().is_err(), "after handoff the tab owns the reservation");
    drop(s);
    assert!(writer().is_ok());
}
