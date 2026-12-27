//! Workspace tooling: `cargo xtask <command>`.
//!
//! Pure Rust (std + serde_json). External tools (`cargo`, `curl`, `tar`) are
//! invoked through `std::process::Command`.

mod assets;
// Cargo builds the plain xtask binary for integration tests. On Windows that
// would replace the running xtask.exe during `cargo xtask ci`.
#[cfg(test)]
mod dwg_dependency_targets;
mod ico;
mod layers;
mod licences;
mod parity;
mod stats;
mod version;
mod web_fonts;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  assets          check that every icon/image/font/asset is attributed in ATTRIBUTION.md
  layers          enforce the crate dependency layering (docs/architecture.md)
  licences        every dependency's licence expression has an option whose every licence is on
                  deny.toml's allowlist; prints the licence elected from each `OR`
  wasm            cargo check --locked --target wasm32-unknown-unknown for the wasm-safe crates
  test            locked cargo test (unit, integration and doc tests)
  i18n            print the strings each interface language shows in English (never fails)
  ci              fmt --check, clippy -D warnings, test, i18n, assets, layers, wasm (stops at first failure)
  corpus [DIR] [--out DIR] [--keep-saved] [--same-format] [--baseline FILE [--update-baseline | --baseline-exact]]
                  open -> save -> reopen every DXF/DWG of a real-file corpus (DIR, default
                  $CADCRAFT_CORPUS_DIR or ../cadcraft-corpus) and write report.md + report.json
                  (default DIR/report); runs `cadcraft-cli roundtrip` in release mode. With --baseline FILE it
                  fails when a file does worse than the baseline says (--update-baseline rewrites it)
  stats [--exact] count tests and lines per crate (--exact: ask the test harness via `-- --list`)
  parity          recompute the AutoCAD menu-breadth checklist in docs/parity-checklist.md
  web-fonts       publish served web interface fonts into $TRUNK_STAGING_DIR/fonts/ui/ (Trunk hook)
  ico <out.ico> <in.png>...
                  pack square PNGs (<= 256 px) into a Windows .ico (see packaging/icons.sh)
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let result = match args.first().map(String::as_str) {
        Some("assets") => assets::run(&root()),
        Some("layers") => cmd_layers(),
        Some("licences") => licences::run(&root()),
        Some("wasm") => cmd_wasm(),
        Some("test") => cmd_test(),
        Some("i18n") => cmd_i18n(),
        Some("ci") => cmd_ci(),
        Some("corpus") => cmd_corpus(&rest),
        Some("stats") => stats::run(&root(), rest.contains(&"--exact")),
        Some("parity") => parity::run(&root()),
        Some("web-fonts") => web_fonts::run(&root()),
        Some("ico") => ico::run(&rest),
        Some("version") => version::run(&root(), &rest),
        Some("-h" | "--help" | "help") | None => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Prefer the checkout containing the invocation directory. Cached executables
/// may have been compiled before the checkout was moved to a different path.
pub fn root() -> PathBuf {
    resolve_root(std::env::current_dir().ok().as_deref(), Path::new(env!("CARGO_MANIFEST_DIR")))
}

fn resolve_root(current: Option<&Path>, compiled: &Path) -> PathBuf {
    current
        .and_then(workspace_root_from)
        .or_else(|| workspace_root_from(compiled))
        .unwrap_or_else(|| compiled.parent().unwrap_or(compiled).to_path_buf())
}

fn workspace_root_from(start: &Path) -> Option<PathBuf> {
    start.ancestors().find(|dir| dir.join("Cargo.toml").is_file() && dir.join("xtask/Cargo.toml").is_file()).map(Path::to_path_buf)
}

pub fn cargo() -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(root());
    c
}

fn run(mut cmd: Command, what: &str) -> Result<(), String> {
    eprintln!("$ {what}");
    let status = cmd.status().map_err(|e| format!("{what}: failed to spawn: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{what}: exited with {status}")) }
}

pub fn metadata() -> Result<serde_json::Value, String> {
    let out = cargo().args(["metadata", "--locked", "--format-version", "1", "--no-deps"]).output().map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))
}

fn cmd_layers() -> Result<(), String> {
    let crates = layers::from_metadata(&metadata()?)?;
    println!("Dependency layering (docs/architecture.md)\n");
    println!("{:<28} {:<14} workspace deps", "crate", "layer");
    for c in &crates {
        let ws: Vec<String> = c
            .deps
            .iter()
            .filter(|d| d.workspace)
            .map(|d| {
                let k = match d.kind {
                    layers::DepKind::Normal => "",
                    layers::DepKind::Dev => " (dev)",
                    layers::DepKind::Build => " (build)",
                };
                format!("{}{k}", layers::short_name(&d.name))
            })
            .collect();
        println!("{:<28} {:<14} {}", c.name, layers::describe(layers::classify(&c.name)), ws.join(", "));
    }
    let violations = layers::check(&crates);
    println!();
    if violations.is_empty() {
        println!("OK: {} crates, no layering violations.", crates.len());
        Ok(())
    } else {
        println!("{} violation(s):", violations.len());
        for v in &violations {
            println!("  - {v}");
        }
        Err(format!("{} layering violation(s)", violations.len()))
    }
}

/// Include the actual browser binary: native --all-targets sees only its stub.
fn wasm_package(name: &str) -> bool {
    matches!(layers::classify(name), Some(layers::Class::Layer(0..=4) | layers::Class::Standalone))
        || matches!(name, "cadcraft-ui-egui" | "cadcraft-host" | "cadcraft-web")
}

fn wasm_set() -> Result<Vec<String>, String> {
    let crates = layers::from_metadata(&metadata()?)?;
    let set: Vec<_> = crates.into_iter().map(|c| c.name).filter(|name| wasm_package(name)).collect();
    if !set.iter().any(|name| name == "cadcraft-web") {
        return Err("missing cadcraft-web browser target".into());
    }
    Ok(set)
}

fn cmd_wasm() -> Result<(), String> {
    let set = wasm_set()?;
    let mut c = cargo();
    c.args(["check", "--locked", "--target", "wasm32-unknown-unknown", "--keep-going"]);
    for pkg in &set {
        c.args(["-p", pkg]);
    }
    run(c, &format!("cargo check --locked --target wasm32-unknown-unknown --keep-going ({} crates)", set.len()))
        .map_err(|e| format!("wasm check failed: {e}"))
}

/// Use libtest everywhere, even when nextest happens to be on PATH. Shared
/// process tests must work without nextest's per-test process isolation.
fn cmd_test() -> Result<(), String> {
    for targets in [&["--lib", "--bins", "--tests"][..], &["--doc"]] {
        let mut c = cargo();
        c.args(["test", "--locked", "--workspace", "--no-fail-fast"]).args(targets);
        run(c, &format!("cargo test --locked --workspace --no-fail-fast {}", targets.join(" ")))?;
    }
    Ok(())
}

/// The translation gap report (`cadcraft-ui-egui`'s ignored `i18n::tests::translation_gaps`).
/// A missing translation shows in English and never fails a build, so neither does this step.
fn cmd_i18n() -> Result<(), String> {
    let mut c = cargo();
    // `--workspace` builds the same test binaries as the test step; `-p` alone would rebuild them.
    c.args(["test", "--locked", "--workspace", "--lib", "-q", "--", "--ignored", "--exact", "i18n::tests::translation_gaps", "--nocapture"]);
    if let Err(e) = run(c, "cargo test --locked --workspace --lib -q -- --ignored --exact i18n::tests::translation_gaps --nocapture") {
        eprintln!("note: the translation gap report did not run: {e}");
    }
    Ok(())
}

/// A green local build may depend on files absent from a patch or commit -am.
/// This is advisory: source archives and in-progress worktrees are valid CI inputs.
fn report_untracked_sources() {
    let root = root();
    if !root.join(".git").exists() {
        return;
    }
    let files = Command::new("git")
        .current_dir(root)
        .args(["ls-files", "--others", "--exclude-standard", "--", "*.rs", "Cargo.toml", "*/Cargo.toml", "rust-toolchain.toml"])
        .output();
    match files {
        Ok(out) if out.status.success() => {
            if !out.stdout.is_empty() {
                eprintln!("note: untracked build inputs (not included by git diff or commit -am):\n{}", String::from_utf8_lossy(&out.stdout));
            }
        }
        _ => eprintln!("note: could not check for untracked build inputs"),
    }
}

fn cmd_ci() -> Result<(), String> {
    report_untracked_sources();
    type Step = (&'static str, Box<dyn Fn() -> Result<(), String>>);
    let steps: Vec<Step> = vec![
        (
            "fmt",
            Box::new(|| {
                let mut c = cargo();
                c.args(["fmt", "--all", "--", "--check"]);
                run(c, "cargo fmt --all -- --check")
            }),
        ),
        (
            "clippy",
            Box::new(|| {
                let mut c = cargo();
                c.args(["clippy", "--locked", "--workspace", "--all-targets", "--keep-going", "--", "-D", "warnings"]);
                run(c, "cargo clippy --locked --workspace --all-targets --keep-going -- -D warnings")
            }),
        ),
        ("test", Box::new(cmd_test)),
        ("i18n", Box::new(cmd_i18n)),
        ("assets", Box::new(|| assets::run(&root()))),
        ("layers", Box::new(cmd_layers)),
        ("wasm", Box::new(cmd_wasm)),
    ];
    let mut done = Vec::new();
    for (name, f) in &steps {
        eprintln!("\n=== ci: {name} ===");
        if let Err(e) = f() {
            println!("\nCI summary:");
            for d in &done {
                println!("  ok    {d}");
            }
            println!("  FAIL  {name}: {e}");
            for (n, _) in steps.iter().skip(done.len() + 1) {
                println!("  skip  {n}");
            }
            return Err(format!("ci failed at `{name}`"));
        }
        done.push(*name);
    }
    println!("\nCI summary: all {} steps passed ({})", done.len(), done.join(", "));
    Ok(())
}

/// `corpus [DIR] [options]`: the round-trip report over a real-file corpus (gaps FF1, FF5). The
/// corpus lives outside this repo (storytold/cadcraft-corpus); its files are never committed here.
fn cmd_corpus(args: &[&str]) -> Result<(), String> {
    // `cadcraft-cli` runs from the repository root: relative paths are made absolute against the
    // folder `cargo xtask` was run from first, so they mean what the user typed.
    let here = std::env::current_dir().map_err(|e| format!("current folder: {e}"))?;
    let mut pass: Vec<String> = Vec::new();
    let mut dir: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--out" => {
                let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                pass.extend([a.to_string(), here.join(v).display().to_string()]);
            }
            "--baseline" => {
                let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                pass.extend([a.to_string(), here.join(v).display().to_string()]);
            }
            s if s.starts_with("--baseline=") => {
                let v = &s["--baseline=".len()..];
                pass.extend(["--baseline".to_string(), here.join(v).display().to_string()]);
            }
            "--tolerance" => {
                let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                pass.extend([a.to_string(), v.to_string()]);
            }
            s if s.starts_with("--out=") => {
                let v = &s["--out=".len()..];
                pass.extend(["--out".to_string(), here.join(v).display().to_string()]);
            }
            s if s.starts_with("--") => pass.push(s.to_string()),
            s if dir.is_none() => dir = Some(s.to_string()),
            _ => return Err("corpus takes one DIR".into()),
        }
    }
    let dir = dir
        .or_else(|| std::env::var("CADCRAFT_CORPUS_DIR").ok())
        .unwrap_or_else(|| root().parent().map(|p| p.join("cadcraft-corpus").display().to_string()).unwrap_or_else(|| "../cadcraft-corpus".into()));
    let dir = here.join(&dir);
    if !dir.is_dir() {
        return Err(format!(
            "no corpus at `{}`: clone storytold/cadcraft-corpus next to this repo, set CADCRAFT_CORPUS_DIR or pass DIR \
             (never commit corpus files to this repo)",
            dir.display()
        ));
    }
    let dir = dir.display().to_string();
    let mut c = cargo();
    c.args(["run", "--release", "-q", "-p", "cadcraft-cli", "--", "roundtrip", &dir]).args(&pass);
    run(c, &format!("cadcraft-cli roundtrip {dir} {}", pass.join(" ")))
}

#[cfg(test)]
mod root_tests {
    use super::*;

    #[test]
    fn browser_gate_includes_the_host_but_not_native_apps() {
        for name in ["cadcraft-engine", "cadcraft-ui-egui", "cadcraft-host", "cadcraft-web"] {
            assert!(wasm_package(name), "{name}");
        }
        for name in ["cadcraft", "cadcraft-cli", "cadcraft-mcp", "xtask"] {
            assert!(!wasm_package(name), "{name}");
        }
    }

    fn checkout() -> PathBuf {
        workspace_root_from(Path::new(env!("CARGO_MANIFEST_DIR"))).expect("test is built in a workspace")
    }

    #[test]
    fn moved_checkout_takes_precedence_over_stale_compiled_path() {
        let checkout = checkout();
        let stale = checkout.join("missing-old-checkout/xtask");
        assert_eq!(resolve_root(Some(&checkout), &stale), checkout);
    }

    #[test]
    fn invocation_from_a_nested_crate_finds_the_workspace() {
        let checkout = checkout();
        assert_eq!(workspace_root_from(&checkout.join("crates/ui-egui/src")), Some(checkout));
    }

    #[test]
    fn compiled_location_is_a_fallback_when_no_current_directory_is_available() {
        assert_eq!(resolve_root(None, Path::new(env!("CARGO_MANIFEST_DIR"))), checkout());
    }
}
