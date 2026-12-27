use std::sync::{Arc, Mutex};
use std::time::Duration;

use cloudnotes_core::{NotesError, QrLoginFlow, QrPoll, Session};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    spinner::Spinner,
    v_flex,
};
use gpui_kit::{
    Anchor, AnyElement, AppContext as _, Context, Entity, EventEmitter, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Task, Window, black, div,
    prelude::FluentBuilder as _, px, white,
};

use crate::theme::{ThemeSettings, theme_switcher};

pub enum LoginEvent {
    Authenticated(Session),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoginState {
    Starting,
    Waiting,
    Scanned,
    Completing,
    Expired,
    Error,
}

/// A QR matrix including a 4-module quiet zone.
struct QrMatrix {
    size: usize,
    modules: Vec<bool>,
}

impl QrMatrix {
    fn from_text(text: &str) -> Result<Self, String> {
        const QUIET_ZONE: usize = 4;
        let code = qrcode::QrCode::new(text.as_bytes()).map_err(|error| error.to_string())?;
        let width = code.width();
        let colors = code.to_colors();
        let size = width + QUIET_ZONE * 2;
        let mut modules = vec![false; size * size];
        for y in 0..width {
            for x in 0..width {
                if colors[y * width + x] == qrcode::types::Color::Dark {
                    modules[(y + QUIET_ZONE) * size + (x + QUIET_ZONE)] = true;
                }
            }
        }
        Ok(Self { size, modules })
    }
}

/// Huawei ID login screen rendered natively: it requests the QR content via
/// `DimensionalCode/getqrInfo`, renders the QR with GPUI, polls the scan state
/// and finishes the CAS + OAuth exchanges in the background.
pub struct LoginView {
    flow: Arc<Mutex<QrLoginFlow>>,
    qr: Option<QrMatrix>,
    state: LoginState,
    error: Option<SharedString>,
    message: Option<SharedString>,
    theme_settings: Entity<ThemeSettings>,
    task: Option<Task<()>>,
}

impl EventEmitter<LoginEvent> for LoginView {}

impl LoginView {
    pub fn new(
        _window: &mut Window,
        _cx: &mut Context<Self>,
        theme_settings: Entity<ThemeSettings>,
        message: Option<String>,
    ) -> Self {
        Self {
            flow: Arc::new(Mutex::new(QrLoginFlow::new())),
            qr: None,
            state: LoginState::Starting,
            error: None,
            message: message.map(Into::into),
            theme_settings,
            task: None,
        }
    }

    /// Request a fresh QR code and start polling. Called after the entity has
    /// been created, and again when the user refreshes an expired QR.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.state = LoginState::Starting;
        self.qr = None;
        self.error = None;
        self.message = None;
        cx.notify();

        let flow = self.flow.clone();
        let task = cx.spawn(async move |this, cx| {
            let start_result = cx
                .background_spawn({
                    let flow = flow.clone();
                    async move {
                        let mut guard = flow
                            .lock()
                            .map_err(|_| NotesError::Login("内部状态锁失败".to_string()))?;
                        guard.start()
                    }
                })
                .await;
            let start = match start_result {
                Ok(start) => start,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.state = LoginState::Error;
                        this.error = Some(error.to_string().into());
                        cx.notify();
                    });
                    return;
                }
            };

            let matrix = match QrMatrix::from_text(&start.qr_content) {
                Ok(matrix) => matrix,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.state = LoginState::Error;
                        this.error = Some(format!("无法生成二维码：{error}").into());
                        cx.notify();
                    });
                    return;
                }
            };
            let shown = this
                .update(cx, |this, cx| {
                    this.qr = Some(matrix);
                    this.state = LoginState::Waiting;
                    cx.notify();
                })
                .is_ok();
            if !shown {
                return;
            }

            loop {
                let poll_result = cx
                    .background_spawn({
                        let flow = flow.clone();
                        async move {
                            let guard = flow
                                .lock()
                                .map_err(|_| NotesError::Login("内部状态锁失败".to_string()))?;
                            guard.poll()
                        }
                    })
                    .await;
                match poll_result {
                    Ok(QrPoll::Waiting) => {
                        let keep = this
                            .update(cx, |this, cx| {
                                if this.state != LoginState::Waiting {
                                    this.state = LoginState::Waiting;
                                    cx.notify();
                                }
                            })
                            .is_ok();
                        if !keep {
                            return;
                        }
                    }
                    Ok(QrPoll::Scanned) => {
                        let keep = this
                            .update(cx, |this, cx| {
                                if this.state != LoginState::Scanned {
                                    this.state = LoginState::Scanned;
                                    cx.notify();
                                }
                            })
                            .is_ok();
                        if !keep {
                            return;
                        }
                    }
                    Ok(QrPoll::Expired) => {
                        let _ = this.update(cx, |this, cx| {
                            this.state = LoginState::Expired;
                            cx.notify();
                        });
                        return;
                    }
                    Ok(QrPoll::Confirmed(confirmed)) => {
                        let completing = this
                            .update(cx, |this, cx| {
                                this.state = LoginState::Completing;
                                cx.notify();
                            })
                            .is_ok();
                        if !completing {
                            return;
                        }
                        let complete_result = cx
                            .background_spawn({
                                let flow = flow.clone();
                                async move {
                                    let mut guard = flow.lock().map_err(|_| {
                                        NotesError::Login("内部状态锁失败".to_string())
                                    })?;
                                    guard.complete(&confirmed)
                                }
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| match complete_result {
                            Ok(session) => cx.emit(LoginEvent::Authenticated(session)),
                            Err(error) => {
                                this.state = LoginState::Error;
                                this.error = Some(error.to_string().into());
                                cx.notify();
                            }
                        });
                        return;
                    }
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.state = LoginState::Error;
                            this.error = Some(error.to_string().into());
                            cx.notify();
                        });
                        return;
                    }
                }
                cx.background_executor()
                    .timer(Duration::from_millis(1000))
                    .await;
            }
        });
        self.task = Some(task);
    }

    fn render_qr(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(matrix) = &self.qr else {
            return div().into_any_element();
        };
        // QR modules are raster data; whole physical pixels keep edges crisp
        // so phones can scan the code reliably at any display scale.
        let scale = window.scale_factor();
        let cell = px((6.0 * scale).round() / scale);
        let dark = black();
        let light = white();
        let rows: Vec<AnyElement> = matrix
            .modules
            .chunks(matrix.size)
            .map(|row| {
                h_flex()
                    .gap_0()
                    .children(row.iter().map(|&is_dark| {
                        div()
                            .w(cell)
                            .h(cell)
                            .bg(if is_dark { dark } else { light })
                            .into_any_element()
                    }))
                    .into_any_element()
            })
            .collect();
        v_flex()
            .p_4()
            .rounded(cx.theme().radius_lg)
            .bg(light)
            .border_1()
            .border_color(cx.theme().border)
            .child(v_flex().gap_0().children(rows))
            .into_any_element()
    }

    fn render_panel(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.state {
            LoginState::Starting => v_flex()
                .items_center()
                .gap_3()
                .child(Spinner::new())
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("正在获取二维码…"),
                )
                .into_any_element(),
            LoginState::Waiting | LoginState::Scanned => {
                let status = if self.state == LoginState::Scanned {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_color(cx.theme().primary)
                        .child(Icon::new(IconName::CircleCheck).small())
                        .child(div().text_sm().child("已扫码，请在手机上确认登录"))
                        .into_any_element()
                } else {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(IconName::CircleUser).small())
                        .child(div().text_sm().child("打开华为手机「扫一扫」扫描二维码"))
                        .into_any_element()
                };
                v_flex()
                    .items_center()
                    .gap_4()
                    .child(self.render_qr(window, cx))
                    .child(status)
                    .child(
                        Button::new("refresh-qr")
                            .ghost()
                            .small()
                            .label("刷新二维码")
                            .on_click(cx.listener(|this, _, _window, cx| this.start(cx))),
                    )
                    .into_any_element()
            }
            LoginState::Completing => v_flex()
                .items_center()
                .gap_3()
                .child(Spinner::new())
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("已确认，正在完成登录…"),
                )
                .into_any_element(),
            LoginState::Expired => v_flex()
                .items_center()
                .gap_3()
                .child(
                    Icon::new(IconName::CircleAlert)
                        .size_8()
                        .text_color(cx.theme().warning),
                )
                .child(div().text_base().child("二维码已过期"))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("请刷新后使用手机重新扫描"),
                )
                .child(
                    Button::new("renew-qr")
                        .primary()
                        .label("刷新二维码")
                        .on_click(cx.listener(|this, _, _window, cx| this.start(cx))),
                )
                .into_any_element(),
            LoginState::Error => v_flex()
                .items_center()
                .gap_3()
                .child(
                    Icon::new(IconName::CircleAlert)
                        .size_8()
                        .text_color(cx.theme().danger),
                )
                .child(div().text_base().child("登录失败"))
                .child(
                    div()
                        .max_w_96()
                        .text_center()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.error.clone().unwrap_or_else(|| "请稍后重试".into())),
                )
                .child(
                    Button::new("retry-qr")
                        .outline()
                        .label("重试")
                        .on_click(cx.listener(|this, _, _window, cx| this.start(cx))),
                )
                .into_any_element(),
        }
    }
}

impl Render for LoginView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .relative()
            .size_full()
            .items_center()
            .justify_center()
            .gap_6()
            .px_8()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().absolute().top_4().right_4().child(theme_switcher(
                "login-theme",
                &self.theme_settings,
                Anchor::TopRight,
                cx,
            )))
            .child(
                v_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("云空间备忘录"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("使用华为账号扫码登录，登录态仅保存在本机"),
                    ),
            )
            .when_some(self.message.clone(), |this, message| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .px_4()
                        .py_2()
                        .rounded(cx.theme().radius)
                        .bg(cx.theme().danger.opacity(0.1))
                        .text_color(cx.theme().danger)
                        .child(Icon::new(IconName::Info).small())
                        .child(div().text_sm().child(message)),
                )
            })
            .child(self.render_panel(window, cx))
    }
}
