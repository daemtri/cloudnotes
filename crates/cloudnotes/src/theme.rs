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

use crate::settings;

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

fn apply_preference(preference: ThemePreference, window: &mut Window, cx: &mut App) {
    let mode = preference.resolve(window.appearance());
    Theme::change(mode, Some(window), cx);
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
        let preference = settings::load().theme;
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
        if let Err(error) = settings::save_theme(preference) {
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
