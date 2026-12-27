// Release builds are a pure GUI app: don't allocate a console window.
// Debug builds keep the console so logs remain visible.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod login_view;
mod notes_view;
mod session_store;
mod settings;
mod theme;

use app::AppView;
use gpui_kit::*;

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);

            let saved_window = settings::load().window;
            let restored = settings::restore_window(saved_window.as_ref(), cx);
            let options = WindowOptions {
                window_bounds: Some(restored.bounds),
                display_id: restored.display_id,
                window_min_size: Some(size(
                    px(settings::MIN_WINDOW_WIDTH),
                    px(settings::MIN_WINDOW_HEIGHT),
                )),
                titlebar: Some(TitlebarOptions {
                    title: Some("云空间备忘录".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                app_id: Some("cloudnotes".to_string()),
                ..Default::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| AppView::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
