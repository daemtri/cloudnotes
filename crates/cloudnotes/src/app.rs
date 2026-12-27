use std::sync::Arc;

use cloudnotes_core::{CloudNotesClient, Session};
use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div,
};

use crate::login_view::{LoginEvent, LoginView};
use crate::notes_view::{NewNote, NotesEvent, NotesView, RefreshNotes, SaveNote};
use crate::session_store;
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
    _subscriptions: Vec<Subscription>,
    _appearance_subscription: Subscription,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme_settings = cx.new(|cx| ThemeSettings::new(window, cx));
        cx.bind_keys([
            KeyBinding::new("ctrl-n", NewNote, Some("CloudNotes")),
            KeyBinding::new("ctrl-s", SaveNote, Some("CloudNotes")),
            KeyBinding::new("ctrl-r", RefreshNotes, Some("CloudNotes")),
        ]);
        let (screen, subscription) = match session_store::load_session() {
            Some(session) => create_notes_screen(session, theme_settings.clone(), window, cx),
            None => create_login_screen(None, theme_settings.clone(), window, cx),
        };
        let appearance_subscription = cx.observe_window_appearance(window, |this, window, cx| {
            this.theme_settings
                .update(cx, |settings, cx| settings.sync_with_system(window, cx));
        });
        Self {
            screen,
            theme_settings,
            _subscriptions: vec![subscription],
            _appearance_subscription: appearance_subscription,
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
        let notes = cx.new(|cx| NotesView::new(client, self.theme_settings.clone(), window, cx));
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
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> (Screen, Subscription) {
    let client = Arc::new(CloudNotesClient::new(session));
    let notes = cx.new(|cx| NotesView::new(client, theme_settings, window, cx));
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
