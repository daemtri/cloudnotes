use std::io;
use std::path::{Path, PathBuf};

use gpui_kit::WindowAppearance;
use gpui_kit::assets::IconName;
use gpui_kit::component::ThemeMode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    Light,
    Dark,
    #[default]
    System,
}

impl ThemePreference {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::System];

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "浅色",
            Self::Dark => "深色",
            Self::System => "跟随系统",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Light => IconName::Sun,
            Self::Dark => IconName::Moon,
            Self::System => IconName::Monitor,
        }
    }

    pub fn resolve(self, system: WindowAppearance) -> ThemeMode {
        match self {
            Self::Light => ThemeMode::Light,
            Self::Dark => ThemeMode::Dark,
            Self::System => ThemeMode::from(system),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SettingsFile {
    #[serde(default)]
    theme: ThemePreference,
}

/// `%APPDATA%\cloudnotes\settings.json`, with XDG/HOME fallbacks.
pub fn settings_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("cloudnotes").join("settings.json"))
}

pub fn load_preference() -> ThemePreference {
    settings_path()
        .map(|path| load_from(&path))
        .unwrap_or_default()
}

/// Missing, unreadable or malformed settings fall back to following the system.
pub fn load_from(path: &Path) -> ThemePreference {
    let Ok(text) = std::fs::read_to_string(path) else {
        return ThemePreference::default();
    };
    serde_json::from_str::<SettingsFile>(&text)
        .map(|settings| settings.theme)
        .unwrap_or_default()
}

pub fn save_preference(preference: ThemePreference) -> io::Result<()> {
    let path = settings_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "无法确定配置目录"))?;
    save_to(&path, preference)
}

pub fn save_to(path: &Path, preference: ThemePreference) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let settings = SettingsFile { theme: preference };
    let text = serde_json::to_string_pretty(&settings).map_err(io::Error::other)?;
    std::fs::write(path, format!("{text}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "cloudnotes-theme-{}-{nanos}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn default_is_system_and_labels_match() {
        assert_eq!(ThemePreference::default(), ThemePreference::System);
        assert_eq!(ThemePreference::ALL.len(), 3);
        assert_eq!(ThemePreference::Light.label(), "浅色");
        assert_eq!(ThemePreference::Dark.label(), "深色");
        assert_eq!(ThemePreference::System.label(), "跟随系统");
    }

    #[test]
    fn preferences_serialize_as_lowercase_names() {
        for (preference, text) in [
            (ThemePreference::Light, "\"light\""),
            (ThemePreference::Dark, "\"dark\""),
            (ThemePreference::System, "\"system\""),
        ] {
            assert_eq!(serde_json::to_string(&preference).unwrap(), text);
            assert_eq!(
                serde_json::from_str::<ThemePreference>(text).unwrap(),
                preference
            );
        }
    }

    #[test]
    fn invalid_or_missing_settings_fall_back_to_system() {
        let missing = temp_path("missing.json");
        assert_eq!(load_from(&missing), ThemePreference::System);

        let dir = temp_path("invalid-dir");
        std::fs::create_dir_all(&dir).unwrap();
        for (name, content) in [
            ("bad.json", "not json"),
            ("unknown.json", "{\"theme\":\"purple\"}"),
            ("wrong-type.json", "{\"theme\": 3}"),
            ("empty.json", ""),
            ("no-theme.json", "{}"),
        ] {
            let file = dir.join(name);
            std::fs::write(&file, content).unwrap();
            assert_eq!(load_from(&file), ThemePreference::System, "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = temp_path("roundtrip");
        let path = dir.join("nested").join("settings.json");
        for preference in ThemePreference::ALL {
            save_to(&path, preference).unwrap();
            assert_eq!(load_from(&path), preference);
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("\"theme\""));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_to_a_path_under_a_file_fails() {
        let blocker = temp_path("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let target = blocker.join("settings.json");
        assert!(save_to(&target, ThemePreference::Dark).is_err());
        std::fs::remove_file(&blocker).unwrap();
    }

    #[test]
    fn resolve_maps_preference_and_system_appearance() {
        use WindowAppearance::*;
        assert_eq!(ThemePreference::Light.resolve(Dark), ThemeMode::Light);
        assert_eq!(ThemePreference::Dark.resolve(Light), ThemeMode::Dark);
        assert_eq!(ThemePreference::System.resolve(Light), ThemeMode::Light);
        assert_eq!(
            ThemePreference::System.resolve(VibrantLight),
            ThemeMode::Light
        );
        assert_eq!(ThemePreference::System.resolve(Dark), ThemeMode::Dark);
        assert_eq!(
            ThemePreference::System.resolve(VibrantDark),
            ThemeMode::Dark
        );
    }
}
