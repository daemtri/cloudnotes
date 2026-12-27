use std::io;
use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::ThemeMode;
use gpui_kit::component::{
    Sizable, Theme,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};
use gpui_kit::{
    Anchor, AnyElement, App, Context, ElementId, Entity, IntoElement, Window, WindowAppearance,
};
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
    let Some(parent) = path.parent() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "配置路径缺少父目录",
        ));
    };
    std::fs::create_dir_all(parent)?;
    let settings = SettingsFile { theme: preference };
    let text = serde_json::to_string_pretty(&settings).map_err(io::Error::other)?;
    std::fs::write(path, format!("{text}\n"))
}

fn apply_preference(preference: ThemePreference, window: &mut Window, cx: &mut App) {
    match preference {
        ThemePreference::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        ThemePreference::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        ThemePreference::System => Theme::sync_system_appearance(Some(window), cx),
    }
    sync_titlebar(window, Theme::global(cx).is_dark());
}

#[cfg(target_os = "windows")]
fn sync_titlebar(window: &Window, dark: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as *mut core::ffi::c_void;
    let enabled: i32 = if dark { 1 } else { 0 };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&enabled as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn sync_titlebar(_window: &Window, _dark: bool) {}

/// Owns the persisted appearance preference and applies it to the GPUI theme.
pub struct ThemeSettings {
    preference: ThemePreference,
}

impl ThemeSettings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let preference = load_preference();
        apply_preference(preference, window, cx);
        Self { preference }
    }

    pub fn preference(&self) -> ThemePreference {
        self.preference
    }

    pub fn set(
        &mut self,
        preference: ThemePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preference = preference;
        if let Err(error) = save_preference(preference) {
            eprintln!("保存主题设置失败：{error}");
        }
        apply_preference(preference, window, cx);
    }

    /// Re-sync when the system appearance changes. Fixed preferences keep the
    /// chosen theme and only re-assert the native title bar on the next frame.
    pub fn sync_with_system(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preference == ThemePreference::System {
            apply_preference(self.preference, window, cx);
        } else {
            let dark = self.preference == ThemePreference::Dark;
            window.on_next_frame(move |window, _| sync_titlebar(window, dark));
        }
    }
}

/// Compact dropdown button showing the current appearance mode and letting the
/// user pick between light, dark and following the system.
pub fn theme_switcher(
    id: impl Into<ElementId>,
    settings: &Entity<ThemeSettings>,
    anchor: Anchor,
    cx: &App,
) -> AnyElement {
    let current = settings.read(cx).preference();
    let settings_for_menu = settings.clone();
    Button::new(id)
        .ghost()
        .small()
        .icon(current.icon())
        .label(current.label())
        .tooltip("切换外观")
        .dropdown_menu_with_anchor(anchor, move |menu, _window, cx| {
            let current = settings_for_menu.read(cx).preference();
            let mut menu = menu;
            for preference in ThemePreference::ALL {
                let settings = settings_for_menu.clone();
                menu = menu.item(
                    PopupMenuItem::new(preference.label())
                        .checked(preference == current)
                        .on_click(move |_, window, cx| {
                            settings
                                .update(cx, |settings, cx| settings.set(preference, window, cx));
                        }),
                );
            }
            menu
        })
        .into_any_element()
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
