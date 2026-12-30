use std::path::{Path, PathBuf};

use super::args::{McpArgs, McpTarget};
use super::error::{CliError, Result};

/// Serve the desktop by default. Only an explicit --headless starts an independent backend.
pub(crate) fn mcp(a: &McpArgs) -> Result {
    let backend: Box<dyn cadcraft_mcp::Backend> = match a.target() {
        McpTarget::Connect { addr, lazy, launch } => {
            let remote = if lazy {
                cadcraft_mcp::Remote::lazy(&addr, launch)
            } else {
                cadcraft_mcp::Remote::connect(&addr).map_err(|source| CliError::McpConnect { addr, source })?
            };
            // Once the bridge serves: a failed start says only why it failed.
            eprintln!(
                "cadcraft-cli: `mcp --connect` is deprecated and goes in a later release; plain `cadcraft-cli mcp` finds the open CADCraft window automatically"
            );
            Box::new(remote)
        }
        McpTarget::Live { read_roots, write_roots, when_closed } => {
            let dir = config_dir(a.settings.config_dir.as_deref()).ok_or_else(|| {
                CliError::Usage("Desktop MCP needs a settings folder. Use the CLI beside CADCraft or specify --config-dir. Use --headless only for a separate drawing.".into())
            })?;
            cadcraft_engine::file_access::AutomationRoots::with_roots(&read_roots, &write_roots).map_err(CliError::AutomationRoots)?;
            let mut cfg = cadcraft_mcp::LiveConfig::new(dir);
            cfg.when_closed = when_closed;
            cfg.read_roots = read_roots.into_iter().map(PathBuf::from).collect();
            cfg.write_roots = write_roots.into_iter().map(PathBuf::from).collect();
            cfg.launch = std::env::current_exe().ok().and_then(|cli| cadcraft_mcp::live::launcher(&cli));
            Box::new(cadcraft_mcp::Live::new(cfg))
        }
        McpTarget::Headless { read_roots, write_roots } => headless(&read_roots, &write_roots)?,
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    cadcraft_mcp::Server::new(backend).serve(stdin.lock(), stdout.lock())?;
    Ok(())
}

/// A headless session held to the roots given, if any.
fn headless(read_roots: &[String], write_roots: &[String]) -> Result<Box<dyn cadcraft_mcp::Backend>> {
    let roots = cadcraft_engine::file_access::AutomationRoots::with_roots(read_roots, write_roots).map_err(CliError::AutomationRoots)?;
    Ok(Box::new(cadcraft_mcp::Headless::default().with_automation_roots(roots)))
}

/// The app's settings folder, where it publishes the agent connection: `--config-dir` or
/// `CADCRAFT_CONFIG_DIR` (`given`; blank: none), else a portable copy's `CADCraftData` beside the
/// CLI, else the platform's, as the app resolves it.
fn config_dir(given: Option<&Path>) -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    config_dir_from(given, exe_dir.as_deref(), |k| std::env::var_os(k))
}

/// [`config_dir`] with the CLI in `exe_dir` and `var` looking the platform's variables up.
fn config_dir_from(given: Option<&Path>, exe_dir: Option<&Path>, var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    match given {
        Some(dir) if dir.to_str().is_some_and(|d| d.trim().is_empty()) => None,
        Some(dir) => Some(dir.to_path_buf()),
        None => match exe_dir.filter(|d| d.join("portable.txt").is_file()) {
            Some(exe) => Some(exe.join("CADCraftData")),
            None => cadcraft_engine::settings_dir::platform(var),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    /// The CLI looks for the connection where the app publishes it: `--config-dir` (or its
    /// variable), a portable copy's folder beside it, or the platform's.
    #[test]
    fn the_settings_folder_is_the_apps() {
        let exe = std::env::temp_dir().join(format!("cadcraft-cli-portable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&exe);
        std::fs::create_dir_all(&exe).unwrap();
        let none = |_: &str| None::<OsString>;
        let given = Path::new("/private/cc");
        assert_eq!(config_dir_from(Some(given), Some(&exe), none), Some(given.to_path_buf()));
        assert_eq!(config_dir_from(Some(Path::new(" ")), Some(&exe), none), None);
        assert_eq!(config_dir_from(None, Some(&exe), none), cadcraft_engine::settings_dir::platform(none));
        std::fs::write(exe.join("portable.txt"), b"").unwrap();
        assert_eq!(config_dir_from(None, Some(&exe), none), Some(exe.join("CADCraftData")));
        assert_eq!(config_dir_from(Some(given), Some(&exe), none), Some(given.to_path_buf()), "the folder given wins");
        std::fs::remove_dir_all(exe).unwrap();
    }
}
