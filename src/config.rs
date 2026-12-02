//! Small persisted UI settings. The kubeconfig itself is never written.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub theme: ThemeChoice,
    pub last_context: Option<String>,
    /// Selected namespace per context (`""` = all namespaces).
    pub namespaces: HashMap<String, String>,
    /// Last opened resource kind id per context (`pods`, `deployments.apps`).
    pub kinds: HashMap<String, String>,
}

pub fn config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("dev", "azorkai", "rudder")
        .map(|d| d.config_dir().join("config.json"))
}

pub fn load_from(path: &Path) -> Config {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_to(path: &Path, cfg: &Config) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(cfg).unwrap_or_default())?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let dir = std::env::temp_dir().join(format!("rudder-cfg-{}", std::process::id()));
        let p = dir.join("config.json");
        let mut c = Config {
            theme: ThemeChoice::Light,
            last_context: Some("prod".into()),
            ..Config::default()
        };
        c.namespaces.insert("prod".into(), "web".into());
        save_to(&p, &c).unwrap();
        let back = load_from(&p);
        assert_eq!(back.theme, ThemeChoice::Light);
        assert_eq!(back.namespaces["prod"], "web");
        // Corrupt file falls back to defaults instead of failing.
        std::fs::write(&p, b"{not json").unwrap();
        assert_eq!(load_from(&p).theme, ThemeChoice::Dark);
        // Unknown / missing fields are tolerated.
        std::fs::write(&p, br#"{"theme":"light","future":1}"#).unwrap();
        assert_eq!(load_from(&p).theme, ThemeChoice::Light);
        let _ = std::fs::remove_dir_all(dir);
    }
}
