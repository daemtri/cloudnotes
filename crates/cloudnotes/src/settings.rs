use std::io;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Bounds, DisplayId, Pixels, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

use crate::theme::ThemePreference;

pub const DEFAULT_WINDOW_WIDTH: f32 = 1180.0;
pub const DEFAULT_WINDOW_HEIGHT: f32 = 760.0;
pub const MIN_WINDOW_WIDTH: f32 = 960.0;
pub const MIN_WINDOW_HEIGHT: f32 = 640.0;
pub const DEFAULT_SIDEBAR_REM: f32 = 13.0;
pub const DEFAULT_LIST_REM: f32 = 20.0;
pub const MIN_SIDEBAR_REM: f32 = 11.0;
pub const MAX_SIDEBAR_REM: f32 = 16.0;
pub const MIN_LIST_REM: f32 = 15.0;
pub const MAX_LIST_REM: f32 = 27.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
}

impl WindowState {
    pub fn from_window_bounds(bounds: WindowBounds) -> Option<Self> {
        let (bounds, maximized) = match bounds {
            WindowBounds::Windowed(bounds) => (bounds, false),
            WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds) => (bounds, true),
        };
        let x = bounds.origin.x.as_f32();
        let y = bounds.origin.y.as_f32();
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        if !x.is_finite()
            || !y.is_finite()
            || !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
        {
            return None;
        }
        Some(Self {
            x,
            y,
            width,
            height,
            maximized,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayoutState {
    pub sidebar_rem: f32,
    pub list_rem: f32,
    #[serde(default)]
    pub sidebar_collapsed: bool,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            sidebar_rem: DEFAULT_SIDEBAR_REM,
            list_rem: DEFAULT_LIST_REM,
            sidebar_collapsed: false,
        }
    }
}

impl LayoutState {
    pub fn clamped(&self) -> Self {
        let sidebar_rem = if self.sidebar_rem.is_finite() {
            self.sidebar_rem.clamp(MIN_SIDEBAR_REM, MAX_SIDEBAR_REM)
        } else {
            DEFAULT_SIDEBAR_REM
        };
        let list_rem = if self.list_rem.is_finite() {
            self.list_rem.clamp(MIN_LIST_REM, MAX_LIST_REM)
        } else {
            DEFAULT_LIST_REM
        };
        Self {
            sidebar_rem,
            list_rem,
            sidebar_collapsed: self.sidebar_collapsed,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AppSettings {
    pub theme: ThemePreference,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutState>,
}

pub struct RestoredWindow {
    pub bounds: WindowBounds,
    pub display_id: Option<DisplayId>,
}

/// `%APPDATA%\cloudnotes\settings.json`, with XDG/HOME fallbacks.
pub fn settings_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("cloudnotes").join("settings.json"))
}

pub fn load() -> AppSettings {
    settings_path()
        .map(|path| load_from(&path))
        .unwrap_or_default()
}

/// Missing, unreadable or malformed settings fall back field by field.
pub fn load_from(path: &Path) -> AppSettings {
    let Ok(text) = std::fs::read_to_string(path) else {
        return AppSettings::default();
    };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&text)
    else {
        return AppSettings::default();
    };
    let theme = map
        .get("theme")
        .and_then(|value| serde_json::from_value::<ThemePreference>(value.clone()).ok())
        .unwrap_or_default();
    let window = map
        .get("window")
        .and_then(|value| serde_json::from_value::<WindowState>(value.clone()).ok());
    let layout = map
        .get("layout")
        .and_then(|value| serde_json::from_value::<LayoutState>(value.clone()).ok());
    AppSettings {
        theme,
        window,
        layout,
    }
}

pub fn save_to(path: &Path, settings: &AppSettings) -> io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "配置路径缺少父目录",
        ));
    };
    std::fs::create_dir_all(parent)?;
    let text = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    std::fs::write(path, format!("{text}\n"))
}

pub fn update_at(path: &Path, edit: impl FnOnce(&mut AppSettings)) -> io::Result<()> {
    let mut settings = load_from(path);
    edit(&mut settings);
    save_to(path, &settings)
}

pub fn update(edit: impl FnOnce(&mut AppSettings)) -> io::Result<()> {
    let path = settings_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "无法确定配置目录"))?;
    update_at(&path, edit)
}

pub fn save_theme(theme: ThemePreference) -> io::Result<()> {
    update(|settings| settings.theme = theme)
}

pub fn save_layout(layout: LayoutState) -> io::Result<()> {
    update(|settings| settings.layout = Some(layout))
}

/// Whether the leftmost category sidebar is currently collapsed into a rail.
pub fn sidebar_collapsed() -> bool {
    load()
        .layout
        .map(|layout| layout.sidebar_collapsed)
        .unwrap_or(false)
}

pub fn set_sidebar_collapsed(collapsed: bool) -> io::Result<()> {
    let path = settings_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "无法确定配置目录"))?;
    set_sidebar_collapsed_at(&path, collapsed)
}

pub fn set_sidebar_collapsed_at(path: &Path, collapsed: bool) -> io::Result<()> {
    update_at(path, |settings| {
        let layout = settings.layout.get_or_insert_with(LayoutState::default);
        layout.sidebar_collapsed = collapsed;
    })
}

pub fn save_window_and_layout(window: &WindowState, layout: Option<LayoutState>) -> io::Result<()> {
    update(|settings| {
        settings.window = Some(window.clone());
        if let Some(layout) = layout {
            settings.layout = Some(layout);
        }
    })
}

pub fn normalized_window_size(width: f32, height: f32) -> (f32, f32) {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT);
    }
    (width.max(MIN_WINDOW_WIDTH), height.max(MIN_WINDOW_HEIGHT))
}

pub fn center_in_display(state: &WindowState) -> Option<(f32, f32)> {
    if !state.x.is_finite()
        || !state.y.is_finite()
        || !state.width.is_finite()
        || !state.height.is_finite()
        || state.width <= 0.0
        || state.height <= 0.0
    {
        return None;
    }
    Some((state.x + state.width / 2.0, state.y + state.height / 2.0))
}

pub fn layout_from_sizes(sizes: &[Pixels], rem_size: Pixels) -> Option<LayoutState> {
    let rem = rem_size.as_f32();
    if !rem.is_finite() || rem <= 0.0 {
        return None;
    }
    let sidebar = sizes.first()?.as_f32();
    let list = sizes.get(1)?.as_f32();
    if !sidebar.is_finite() || !list.is_finite() || sidebar <= 0.0 || list <= 0.0 {
        return None;
    }
    Some(
        LayoutState {
            sidebar_rem: sidebar / rem,
            list_rem: list / rem,
            sidebar_collapsed: false,
        }
        .clamped(),
    )
}

pub fn restore_window(saved: Option<&WindowState>, cx: &App) -> RestoredWindow {
    let Some(saved) = saved else {
        let bounds = WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(DEFAULT_WINDOW_WIDTH), px(DEFAULT_WINDOW_HEIGHT)),
            cx,
        ));
        return RestoredWindow {
            bounds,
            display_id: None,
        };
    };
    let (width, height) = normalized_window_size(saved.width, saved.height);
    let window_size = size(px(width), px(height));
    let with_mode = |restore: Bounds<Pixels>| {
        if saved.maximized {
            WindowBounds::Maximized(restore)
        } else {
            WindowBounds::Windowed(restore)
        }
    };
    let display = center_in_display(saved).and_then(|(x, y)| {
        let center = point(px(x), px(y));
        cx.displays().into_iter().find(|display| {
            let bounds = display.bounds();
            center.x >= bounds.left()
                && center.x <= bounds.right()
                && center.y >= bounds.top()
                && center.y <= bounds.bottom()
        })
    });
    match display {
        Some(display) => RestoredWindow {
            bounds: with_mode(Bounds::new(point(px(saved.x), px(saved.y)), window_size)),
            display_id: Some(display.id()),
        },
        None => RestoredWindow {
            bounds: with_mode(Bounds::centered(None, window_size, cx)),
            display_id: None,
        },
    }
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
            "cloudnotes-settings-{}-{nanos}-{name}",
            std::process::id()
        ))
    }

    fn sample_window() -> WindowState {
        WindowState {
            x: 120.0,
            y: 80.0,
            width: 1280.0,
            height: 820.0,
            maximized: false,
        }
    }

    #[test]
    fn defaults_and_roundtrip() {
        let defaults = AppSettings::default();
        assert_eq!(defaults.theme, ThemePreference::System);
        assert!(defaults.window.is_none());
        assert!(defaults.layout.is_none());
        assert_eq!(
            LayoutState::default(),
            LayoutState {
                sidebar_rem: DEFAULT_SIDEBAR_REM,
                list_rem: DEFAULT_LIST_REM,
                sidebar_collapsed: false,
            }
        );

        let dir = temp_path("roundtrip");
        let path = dir.join("nested").join("settings.json");
        let settings = AppSettings {
            theme: ThemePreference::Dark,
            window: Some(sample_window()),
            layout: Some(LayoutState {
                sidebar_rem: 14.5,
                list_rem: 22.0,
                sidebar_collapsed: true,
            }),
        };
        save_to(&path, &settings).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.theme, settings.theme);
        assert_eq!(loaded.window, settings.window);
        assert_eq!(loaded.layout, settings.layout);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn legacy_theme_only_settings_load() {
        let dir = temp_path("legacy");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{\"theme\":\"dark\"}").unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.theme, ThemePreference::Dark);
        assert!(loaded.window.is_none());
        assert!(loaded.layout.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn corrupt_fields_fall_back_independently() {
        let dir = temp_path("corrupt");
        std::fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("missing.json");
        let loaded = load_from(&missing);
        assert_eq!(loaded.theme, ThemePreference::System);
        assert!(loaded.window.is_none());
        assert!(loaded.layout.is_none());

        let cases = [
            ("not json", "bad.json"),
            (
                "{\"theme\":\"dark\",\"window\":\"bad\",\"layout\":42}",
                "wrong-types.json",
            ),
            (
                "{\"theme\":\"light\",\"window\":{\"x\":1}}",
                "partial-window.json",
            ),
        ];
        for (content, name) in cases {
            let file = dir.join(name);
            std::fs::write(&file, content).unwrap();
            let loaded = load_from(&file);
            match name {
                "bad.json" => {
                    assert_eq!(loaded.theme, ThemePreference::System);
                    assert!(loaded.window.is_none());
                    assert!(loaded.layout.is_none());
                }
                "wrong-types.json" => {
                    assert_eq!(loaded.theme, ThemePreference::Dark);
                    assert!(loaded.window.is_none());
                    assert!(loaded.layout.is_none());
                }
                _ => {
                    assert_eq!(loaded.theme, ThemePreference::Light);
                    assert!(loaded.window.is_none());
                    assert!(loaded.layout.is_none());
                }
            }
        }

        let mixed = dir.join("mixed.json");
        std::fs::write(
            &mixed,
            "{\"theme\":3,\"window\":{\"x\":1.0,\"y\":2.0,\"width\":1000.0,\"height\":700.0},\"layout\":{\"sidebar_rem\":14.0,\"list_rem\":22.0}}",
        )
        .unwrap();
        let loaded = load_from(&mixed);
        assert_eq!(loaded.theme, ThemePreference::System);
        assert_eq!(
            loaded.window,
            Some(WindowState {
                x: 1.0,
                y: 2.0,
                width: 1000.0,
                height: 700.0,
                maximized: false,
            })
        );
        assert_eq!(
            loaded.layout,
            Some(LayoutState {
                sidebar_rem: 14.0,
                list_rem: 22.0,
                sidebar_collapsed: false,
            })
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn legacy_layout_without_collapsed_flag_defaults_to_expanded() {
        let dir = temp_path("legacy-layout");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            "{\"layout\":{\"sidebar_rem\":14.0,\"list_rem\":21.0}}",
        )
        .unwrap();
        let loaded = load_from(&path);
        assert_eq!(
            loaded.layout,
            Some(LayoutState {
                sidebar_rem: 14.0,
                list_rem: 21.0,
                sidebar_collapsed: false,
            })
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn set_sidebar_collapsed_preserves_widths() {
        let dir = temp_path("collapsed");
        let path = dir.join("settings.json");
        let layout = LayoutState {
            sidebar_rem: 14.0,
            list_rem: 21.0,
            sidebar_collapsed: false,
        };
        save_to(
            &path,
            &AppSettings {
                theme: ThemePreference::Dark,
                window: Some(sample_window()),
                layout: Some(layout),
            },
        )
        .unwrap();

        set_sidebar_collapsed_at(&path, true).unwrap();
        let collapsed = load_from(&path);
        assert_eq!(collapsed.theme, ThemePreference::Dark);
        assert_eq!(collapsed.window, Some(sample_window()));
        assert_eq!(
            collapsed.layout,
            Some(LayoutState {
                sidebar_rem: 14.0,
                list_rem: 21.0,
                sidebar_collapsed: true,
            })
        );

        set_sidebar_collapsed_at(&path, false).unwrap();
        assert_eq!(
            load_from(&path).layout,
            Some(LayoutState {
                sidebar_rem: 14.0,
                list_rem: 21.0,
                sidebar_collapsed: false,
            })
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn update_at_preserves_other_fields() {
        let dir = temp_path("update");
        let path = dir.join("settings.json");

        update_at(&path, |settings| settings.theme = ThemePreference::Light).unwrap();
        let layout = LayoutState {
            sidebar_rem: 14.0,
            list_rem: 21.0,
            sidebar_collapsed: false,
        };
        update_at(&path, |settings| settings.layout = Some(layout)).unwrap();
        update_at(&path, |settings| settings.window = Some(sample_window())).unwrap();
        update_at(&path, |settings| settings.theme = ThemePreference::Dark).unwrap();

        let loaded = load_from(&path);
        assert_eq!(loaded.theme, ThemePreference::Dark);
        assert_eq!(loaded.window, Some(sample_window()));
        assert_eq!(loaded.layout, Some(layout));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_to_a_path_under_a_file_fails() {
        let blocker = temp_path("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let target = blocker.join("settings.json");
        assert!(save_to(&target, &AppSettings::default()).is_err());
        std::fs::remove_file(&blocker).unwrap();
    }

    #[test]
    fn window_state_from_window_bounds() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(1200.), px(800.)));
        let windowed = WindowState::from_window_bounds(WindowBounds::Windowed(bounds)).unwrap();
        assert_eq!(
            windowed,
            WindowState {
                x: 10.0,
                y: 20.0,
                width: 1200.0,
                height: 800.0,
                maximized: false,
            }
        );
        let maximized = WindowState::from_window_bounds(WindowBounds::Maximized(bounds)).unwrap();
        assert!(maximized.maximized);
        assert_eq!(maximized.width, 1200.0);
        let fullscreen = WindowState::from_window_bounds(WindowBounds::Fullscreen(bounds)).unwrap();
        assert!(fullscreen.maximized);

        let zero = Bounds::new(point(px(0.), px(0.)), size(px(0.), px(800.)));
        assert!(WindowState::from_window_bounds(WindowBounds::Windowed(zero)).is_none());
    }

    #[test]
    fn normalized_window_size_falls_back_and_clamps() {
        assert_eq!(normalized_window_size(1400.0, 900.0), (1400.0, 900.0));
        assert_eq!(
            normalized_window_size(f32::NAN, 900.0),
            (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT)
        );
        assert_eq!(
            normalized_window_size(0.0, -10.0),
            (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT)
        );
        assert_eq!(
            normalized_window_size(500.0, 300.0),
            (MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT)
        );
    }

    #[test]
    fn center_in_display_returns_window_center_or_none() {
        assert_eq!(center_in_display(&sample_window()), Some((760.0, 490.0)));
        let mut invalid = sample_window();
        invalid.x = f32::NAN;
        assert_eq!(center_in_display(&invalid), None);
        let mut bad_size = sample_window();
        bad_size.height = 0.0;
        assert_eq!(center_in_display(&bad_size), None);
    }

    #[test]
    fn layout_from_sizes_converts_and_rejects_invalid() {
        let rem = px(16.0);
        let sizes = vec![px(224.0), px(336.0), px(500.0)];
        assert_eq!(
            layout_from_sizes(&sizes, rem),
            Some(LayoutState {
                sidebar_rem: 14.0,
                list_rem: 21.0,
                sidebar_collapsed: false,
            })
        );
        assert!(layout_from_sizes(&[px(224.0)], rem).is_none());
        assert!(layout_from_sizes(&[px(f32::NAN), px(100.0)], rem).is_none());
        assert!(layout_from_sizes(&[px(0.0), px(100.0)], rem).is_none());
        assert!(layout_from_sizes(&sizes, px(0.0)).is_none());
        assert_eq!(
            layout_from_sizes(&[px(400.0), px(1000.0)], rem),
            Some(LayoutState {
                sidebar_rem: MAX_SIDEBAR_REM,
                list_rem: MAX_LIST_REM,
                sidebar_collapsed: false,
            })
        );
        assert_eq!(
            layout_from_sizes(&[px(16.0), px(16.0)], rem),
            Some(LayoutState {
                sidebar_rem: MIN_SIDEBAR_REM,
                list_rem: MIN_LIST_REM,
                sidebar_collapsed: false,
            })
        );
    }

    #[test]
    fn layout_clamped_limits_values() {
        assert_eq!(
            LayoutState {
                sidebar_rem: 5.0,
                list_rem: 100.0,
                sidebar_collapsed: true,
            }
            .clamped(),
            LayoutState {
                sidebar_rem: MIN_SIDEBAR_REM,
                list_rem: MAX_LIST_REM,
                sidebar_collapsed: true,
            }
        );
        assert_eq!(
            LayoutState {
                sidebar_rem: f32::NAN,
                list_rem: f32::INFINITY,
                sidebar_collapsed: false,
            }
            .clamped(),
            LayoutState::default()
        );
        let normal = LayoutState {
            sidebar_rem: 14.0,
            list_rem: 21.0,
            sidebar_collapsed: true,
        };
        assert_eq!(normal.clamped(), normal);
    }
}
