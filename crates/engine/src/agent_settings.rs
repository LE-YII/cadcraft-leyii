//! The agent settings of Options › AI Agents, shared by the app and `cadcraft-cli mcp`: the
//! control port agents connect on, the folders they may open from and save to, and what the CLI
//! does while CADCraft is closed. They are kept in [`FILE`] in the settings folder, beside the
//! connection file the app publishes for agents, so the CLI reads them without the app.
//!
//! Only the person changes them, in the Options dialog: the OPTIONS JSON form has no such keys,
//! so an agent can't widen its own folders through a command.

use std::io;
use std::path::Path;
use std::sync::Arc;

pub use craft_control::agents::{AgentSettings, WhenAppClosed};

use crate::file_access::AutomationRoots;

/// Older launcher-managed profiles serialize `allowAgentControl: true` even when the
/// person has never opted into standalone access. Never infer consent from that field.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    #[serde(default)]
    pub standalone_enabled: bool,
    #[serde(flatten)]
    pub settings: AgentSettings,
}

/// The bridge renews its status indicator only over an authenticated desktop connection.
pub const MCP_HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(2);

/// The settings file in the settings folder.
pub const FILE: &str = "agent-settings.json";

/// The largest settings file read; the settings are a few short fields.
const MAX_BYTES: usize = 64 * 1024;

/// Fresh standalone profiles accept authenticated local connections without a setup step.
/// Preserve explicit opt-outs and fail closed for unreadable or pre-standalone settings.
pub fn load(dir: &Path) -> Preferences {
    let path = dir.join(FILE);
    match crate::capped_read::read_capped(&path, MAX_BYTES) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            log::warn!("agent settings {}: {e}; using the defaults", path.display());
            Preferences::default()
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Preferences { standalone_enabled: true, ..Preferences::default() },
        Err(e) => {
            log::warn!("agent settings {}: {e}; using the defaults", path.display());
            Preferences::default()
        }
    }
}

/// Saves `settings` in the settings folder `dir` (made if missing), replacing the file whole.
pub fn save(dir: &Path, settings: &Preferences) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(settings).map_err(io::Error::other)?;
    crate::atomic_write::write_atomic_making_folders(&dir.join(FILE), &json)
}

/// The roots agent requests run in, for the agent folders `read` and `write`. A folder that is
/// missing or can't be opened grants nothing in its direction, and with neither every file is
/// refused: leaving the roots out would confine nothing. The error names the folders that could
/// not be used.
pub fn roots(read: Option<&Path>, write: Option<&Path>) -> (Arc<AutomationRoots>, Option<String>) {
    let mut problems = Vec::new();
    let read = read.filter(|r| AutomationRoots::new(Some(r), None).map_err(|e| problems.push(e)).is_ok());
    let write = write.filter(|w| AutomationRoots::new(None, Some(w)).map_err(|e| problems.push(e)).is_ok());
    let roots = AutomationRoots::new(read, write).ok().flatten().unwrap_or_else(AutomationRoots::none);
    (roots, (!problems.is_empty()).then(|| problems.join("; ")))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::file_access::{check_read, check_write, confine};

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cadcraft-agent-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// What the dialog saves is what the CLI reads; a damaged file reads as the defaults.
    #[test]
    fn saved_settings_read_back_and_a_damaged_file_is_the_defaults() {
        let dir = temp("round-trip");
        assert!(load(&dir).standalone_enabled, "no setup for a new profile");
        let mut settings = Preferences::default();
        settings.settings.read_root = "/agents/in".into();
        settings.settings.when_app_closed = WhenAppClosed::Headless;
        std::fs::write(dir.join(FILE), serde_json::to_vec(&settings.settings).unwrap()).unwrap();
        assert_eq!(load(&dir), settings, "old settings do not grant standalone control");
        settings.standalone_enabled = true;
        save(&dir, &settings).unwrap();
        assert_eq!(load(&dir), settings);
        std::fs::write(dir.join(FILE), b"{not json").unwrap();
        assert_eq!(load(&dir), Preferences::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Agent folders that can't be used refuse every file instead of confining nothing.
    #[test]
    fn folders_that_cannot_be_used_refuse_every_file() {
        let dir = temp("roots");
        let file = dir.join("plan.dxf");
        let (roots, problem) = roots(Some(&dir.join("missing")), None);
        assert!(problem.is_some());
        confine(Some(&roots), || {
            assert!(check_read(&file).is_err());
            assert!(check_write(&file).is_err());
        });
        let (roots, problem) = super::roots(Some(&dir), Some(&dir.join("gone")));
        assert!(problem.is_some(), "the missing write folder is named");
        confine(Some(&roots), || {
            assert!(check_read(&file).is_ok(), "the usable read folder still applies");
            assert!(check_write(&file).is_err());
        });
        std::fs::remove_dir_all(dir).unwrap();
    }
}
