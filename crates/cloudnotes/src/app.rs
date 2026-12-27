use std::sync::Arc;
use std::time::Duration;

use cloudnotes_core::{CloudNotesClient, Session};
use gpui_kit::component::resizable::{ResizablePanelEvent, ResizableState};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Window, div,
};

use crate::login_view::{LoginEvent, LoginView};
use crate::notes_view::{NewNote, NotesEvent, NotesView, RefreshNotes, SaveNote};
use crate::session_store;
use crate::settings::{self, WindowState};
use crate::theme::ThemeSettings;
use gpui_kit::KeyBinding;

enum Screen {
    Login(Entity<LoginView>),
    Notes(Entity<NotesView>),
}

/// Application shell: owns the active screen and swaps between the QR login
/// view and the notes workspace.
pub struct AppView {
    screen: Screen,
    theme_settings: Entity<ThemeSettings>,
    panes_state: Entity<ResizableState>,
    window_handle: AnyWindowHandle,
    save_seq: u64,
    _subscriptions: Vec<Subscription>,
    _appearance_subscription: Subscription,
    _bounds_subscription: Subscription,
    _panes_subscription: Subscription,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme_settings = cx.new(|cx| ThemeSettings::new(window, cx));
        let panes_state = cx.new(|_| ResizableState::default());
        cx.bind_keys([
            KeyBinding::new("ctrl-n", NewNote, Some("CloudNotes")),
            KeyBinding::new("ctrl-s", SaveNote, Some("CloudNotes")),
            KeyBinding::new("ctrl-r", RefreshNotes, Some("CloudNotes")),
        ]);
        let (screen, subscription) = match session_store::load_session() {
            Some(session) => create_notes_screen(
                session,
                theme_settings.clone(),
                panes_state.clone(),
                window,
                cx,
            ),
            None => create_login_screen(None, theme_settings.clone(), window, cx),
        };
        let appearance_subscription = cx.observe_window_appearance(window, |this, window, cx| {
            this.theme_settings
                .update(cx, |settings, cx| settings.sync_with_system(window, cx));
        });
        let bounds_subscription = cx.observe_window_bounds(window, |this, _window, cx| {
            this.schedule_window_save(cx);
        });
        let panes_subscription = cx.subscribe_in(
            &panes_state,
            window,
            |_this, state, event: &ResizablePanelEvent, window, cx| {
                if !matches!(event, ResizablePanelEvent::Resized) || settings::sidebar_collapsed() {
                    return;
                }
                if let Some(layout) =
                    settings::layout_from_sizes(state.read(cx).sizes(), window.rem_size())
                {
                    if let Err(error) = settings::save_layout(layout) {
                        eprintln!("保存布局设置失败：{error}");
                    }
                }
            },
        );
        let panes_for_close = panes_state.clone();
        window.on_window_should_close(cx, move |window, cx| {
            save_state_on_close(window, cx, &panes_for_close);
            true
        });
        Self {
            screen,
            theme_settings,
            panes_state,
            window_handle: window.window_handle(),
            save_seq: 0,
            _subscriptions: vec![subscription],
            _appearance_subscription: appearance_subscription,
            _bounds_subscription: bounds_subscription,
            _panes_subscription: panes_subscription,
        }
    }

    fn schedule_window_save(&mut self, cx: &mut Context<Self>) {
        self.save_seq = self.save_seq.wrapping_add(1);
        let seq = self.save_seq;
        let window_handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            cx.update_window(window_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.save_seq == seq {
                        this.flush_window_state(window, cx);
                    }
                });
            })
            .ok();
        })
        .detach();
    }

    /// Read bounds, visibility and pane sizes at flush time: the layout is
    /// rescaled on the frame after the resize, and a minimized window must not
    /// overwrite the saved window state.
    fn flush_window_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.visibility().is_visible() {
            return;
        }
        let layout = if settings::sidebar_collapsed() {
            None
        } else {
            settings::layout_from_sizes(self.panes_state.read(cx).sizes(), window.rem_size())
        };
        let Some(window_state) = WindowState::from_window_bounds(window.window_bounds()) else {
            return;
        };
        if let Err(error) = settings::save_window_and_layout(&window_state, layout) {
            eprintln!("保存窗口设置失败：{error}");
        }
    }

    fn on_login_event(&mut self, event: &LoginEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            LoginEvent::Authenticated(session) => {
                self.enter_notes(session.clone(), window, cx);
            }
        }
    }

    fn on_notes_event(&mut self, event: &NotesEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            NotesEvent::Logout => {
                session_store::clear_session();
                self.show_login(None, window, cx);
            }
            NotesEvent::SessionExpired => {
                session_store::clear_session();
                self.show_login(Some("登录已过期，请重新扫码登录".to_string()), window, cx);
            }
        }
    }

    fn enter_notes(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        session_store::save_session(&session);
        let client = Arc::new(CloudNotesClient::new(session));
        let notes = cx.new(|cx| {
            NotesView::new(
                client,
                self.theme_settings.clone(),
                self.panes_state.clone(),
                window,
                cx,
            )
        });
        let subscription = cx.subscribe_in(
            &notes,
            window,
            |this, _notes, event: &NotesEvent, window, cx| {
                this.on_notes_event(event, window, cx);
            },
        );
        notes.update(cx, |notes, cx| notes.start(window, cx));
        self.screen = Screen::Notes(notes);
        self._subscriptions = vec![subscription];
        cx.notify();
    }

    fn show_login(&mut self, message: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (screen, subscription) =
            create_login_screen(message, self.theme_settings.clone(), window, cx);
        self.screen = screen;
        self._subscriptions = vec![subscription];
        cx.notify();
    }
}

fn save_state_on_close(window: &mut Window, cx: &mut App, panes_state: &Entity<ResizableState>) {
    // While the sidebar is collapsed the resizable state reports stretched /
    // zero widths, so keep the last expanded sidebar and list widths instead.
    let layout = if settings::sidebar_collapsed() {
        None
    } else {
        settings::layout_from_sizes(panes_state.read(cx).sizes(), window.rem_size())
    };
    let window_state = if window.visibility().is_visible() {
        WindowState::from_window_bounds(window.window_bounds())
    } else {
        None
    };
    let result = match window_state {
        Some(window_state) => settings::save_window_and_layout(&window_state, layout),
        None => match layout {
            Some(layout) => settings::save_layout(layout),
            None => return,
        },
    };
    if let Err(error) = result {
        eprintln!("保存窗口设置失败：{error}");
    }
}

fn create_login_screen(
    message: Option<String>,
    theme_settings: Entity<ThemeSettings>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> (Screen, Subscription) {
    let login = cx.new(|cx| LoginView::new(window, cx, theme_settings, message));
    let subscription = cx.subscribe_in(
        &login,
        window,
        |this, _login, event: &LoginEvent, window, cx| {
            this.on_login_event(event, window, cx);
        },
    );
    login.update(cx, |login, cx| login.start(cx));
    (Screen::Login(login), subscription)
}

fn create_notes_screen(
    session: Session,
    theme_settings: Entity<ThemeSettings>,
    panes_state: Entity<ResizableState>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> (Screen, Subscription) {
    let client = Arc::new(CloudNotesClient::new(session));
    let notes = cx.new(|cx| NotesView::new(client, theme_settings, panes_state, window, cx));
    let subscription = cx.subscribe_in(
        &notes,
        window,
        |this, _notes, event: &NotesEvent, window, cx| {
            this.on_notes_event(event, window, cx);
        },
    );
    notes.update(cx, |notes, cx| notes.start(window, cx));
    (Screen::Notes(notes), subscription)
}

impl Render for AppView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.screen {
            Screen::Login(login) => div().size_full().child(login.clone()),
            Screen::Notes(notes) => div().size_full().child(notes.clone()),
        }
    }
}
