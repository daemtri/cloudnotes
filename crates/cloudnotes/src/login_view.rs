use std::time::Duration;

use cloudnotes_core::Session;
use gpui_kit::component::{
    ActiveTheme, Sizable, button::Button, button::ButtonVariants, h_flex, v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use gpui_webview::WebView;

const LOGIN_URL: &str = "https://cloud.huawei.com/";

pub enum LoginEvent {
    Authenticated(Session),
}

/// Shows the Huawei Cloud login page in an embedded WebView and watches the
/// WebView cookie jar until `loginID` + `token` are present.
pub struct LoginView {
    webview: Option<Entity<WebView>>,
    message: Option<SharedString>,
    load_error: Option<SharedString>,
    _poll_task: Option<gpui_kit::Task<()>>,
}

impl EventEmitter<LoginEvent> for LoginView {}

impl LoginView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, message: Option<String>) -> Self {
        let builder = wry::WebViewBuilder::new()
            .with_url(LOGIN_URL)
            .with_navigation_handler(|_| true);
        let (webview, load_error) = match WebView::build(builder, window, cx) {
            Ok(view) => (Some(cx.new(|_| view)), None),
            Err(error) => (None, Some(error.to_string().into())),
        };
        Self {
            webview,
            message: message.map(Into::into),
            load_error,
            _poll_task: None,
        }
    }

    /// Start watching for the auth cookies. Call after the view entity exists.
    pub fn start_polling(&mut self, cx: &mut Context<Self>) {
        if self.webview.is_none() {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(700))
                    .await;
                let found = this.update(cx, |this, cx| {
                    let webview = this.webview.as_ref()?;
                    let cookies = webview.read(cx).raw().cookies().ok()?;
                    let session = session_from_cookies(&cookies);
                    session.is_authenticated().then_some(session)
                });
                match found {
                    Ok(Some(session)) => {
                        let _ =
                            this.update(cx, |_, cx| cx.emit(LoginEvent::Authenticated(session)));
                        break;
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        });
        self._poll_task = Some(task);
    }

    fn reload_page(&mut self, cx: &mut Context<Self>) {
        if let Some(webview) = &self.webview {
            webview.update(cx, |webview, _| webview.load_url(LOGIN_URL));
        }
    }
}

/// Merge cookies from the WebView. When a cookie name exists for several
/// Huawei domains, the one for `cloud.huawei.com` wins.
fn session_from_cookies(cookies: &[impl CookieLike]) -> Session {
    let mut entries: Vec<(u8, String, String)> = Vec::new();
    for cookie in cookies {
        let domain = cookie.domain().unwrap_or_default().trim_start_matches('.');
        let priority = if domain == "cloud.huawei.com" {
            3
        } else if domain.ends_with(".cloud.huawei.com") {
            2
        } else if domain.ends_with("huawei.com") {
            1
        } else {
            0
        };
        if priority == 0 {
            continue;
        }
        entries.push((
            priority,
            cookie.name().to_string(),
            cookie.value().to_string(),
        ));
    }
    entries.sort_by_key(|(priority, _, _)| *priority);
    Session::from_pairs(entries.into_iter().map(|(_, name, value)| (name, value)))
}

/// Minimal view of `cookie::Cookie` so this module does not depend on the
/// exact cookie crate version used by wry.
trait CookieLike {
    fn name(&self) -> &str;
    fn value(&self) -> &str;
    fn domain(&self) -> Option<&str>;
}

impl CookieLike for cookie::Cookie<'static> {
    fn name(&self) -> &str {
        self.name()
    }

    fn value(&self) -> &str {
        self.value()
    }

    fn domain(&self) -> Option<&str> {
        self.domain()
    }
}

impl Render for LoginView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_reload = self.webview.is_some();
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                v_flex()
                    .flex_none()
                    .px_6()
                    .py_4()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .child("云空间备忘录"),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("请在下方页面登录华为账号，推荐使用扫码登录"),
                                    ),
                            )
                            .when(can_reload, |this| {
                                this.child(
                                    Button::new("reload-login")
                                        .ghost()
                                        .small()
                                        .label("重新加载")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.reload_page(cx)),
                                        ),
                                )
                            }),
                    )
                    .when_some(self.message.clone(), |this, message| {
                        this.child(
                            h_flex()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded(cx.theme().radius)
                                .bg(cx.theme().danger.opacity(0.1))
                                .text_color(cx.theme().danger)
                                .child(div().text_sm().child(message)),
                        )
                    }),
            )
            .child(match (&self.webview, &self.load_error) {
                (Some(webview), _) => div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(webview.clone())
                    .into_any_element(),
                (None, Some(error)) => v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .px_8()
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("无法加载登录页面"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(error.clone()),
                    )
                    .into_any_element(),
                (None, None) => div().into_any_element(),
            })
    }
}
