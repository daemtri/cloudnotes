use thiserror::Error;

#[derive(Debug, Error)]
pub enum NotesError {
    #[error("网络请求失败：{0}")]
    Transport(String),
    #[error("登录状态已失效，请重新扫码登录")]
    AuthExpired,
    #[error("账号已在其他设备登录，请重新扫码登录")]
    LoggedInElsewhere,
    #[error("笔记不存在或已删除")]
    NotFound,
    #[error("接口返回错误（{code}）：{desc}")]
    Api { code: String, desc: String },
    #[error("解析响应失败：{0}")]
    Parse(String),
    #[error("登录失败：{0}")]
    Login(String),
}

impl NotesError {
    pub fn is_auth_error(&self) -> bool {
        matches!(self, Self::AuthExpired | Self::LoggedInElsewhere)
    }
}
