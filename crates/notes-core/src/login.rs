use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;

use crate::error::NotesError;
use crate::session::Session;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";
const LOGIN_REFERER: &str = "https://id1.cloud.huawei.com/CAS/portal/cloudIframeLogin.html?loginUrl=https%3A%2F%2Fcloud.huawei.com%3A443%2Fothers%2Flogin.action&service=https%3A%2F%2Fcloud.huawei.com%3A443%2Fothers%2Flogin.action&reqClientType=1&loginChannel=1000002&lang=zh-cn&countryCode=cn&scenesType=0&clientID=4805300&scope=https%3A%2F%2Fwww.huawei.com%2Fauth%2Faccount%2Fpwdlowlogin";
const DEFAULT_SERVICE: &str = "https://cloud.huawei.com:443/others/login.action";
const DEFAULT_GET_QR: &str = "https://id1.cloud.huawei.com/DimensionalCode/getqrInfo?appID=com.huawei.hwidweb&loginChannel=7000700&reqClientType=700&confirmFlag=1&version=40200&appBrand=HUAWEI";
const DEFAULT_ASYNC_URL: &str = "https://id1.cloud.huawei.com/DimensionalCode/async?version=40200";
const CAS_AJAX_BASE: &str = "https://id1.cloud.huawei.com/CAS/IDM_W/ajaxHandler";
const CAS_COOKIE_NAMES: [&str; 6] = [
    "CAS_THEME_NAME",
    "VERSION_NO",
    "CASTGC",
    "CASLOGINSITE",
    "LOGINACCSITE",
    "HuaweiID_CAS_ISCASLOGIN",
];

#[derive(Debug, Clone)]
pub struct LoginStart {
    pub qr_content: String,
    pub expires_at: i64,
    pub qr_code: String,
}

#[derive(Debug, Clone)]
pub struct ConfirmedLogin {
    pub user_id: String,
    pub site_id: String,
    pub account_type: String,
    pub code: String,
    pub user_account: String,
    pub op_type: String,
}

#[derive(Debug, Clone)]
pub enum QrPoll {
    Waiting,
    Scanned,
    Confirmed(ConfirmedLogin),
    Expired,
}

#[derive(Debug, Clone)]
struct LocalInfo {
    login_url: String,
    service: String,
    req_client_type: String,
    login_channel: String,
    lang: String,
    client_id: String,
    region_code: String,
    getqr_content: String,
    async_url: String,
}

impl Default for LocalInfo {
    fn default() -> Self {
        Self {
            login_url: DEFAULT_SERVICE.to_string(),
            service: DEFAULT_SERVICE.to_string(),
            req_client_type: "1".to_string(),
            login_channel: "1000002".to_string(),
            lang: "zh-cn".to_string(),
            client_id: "4805300".to_string(),
            region_code: "cn".to_string(),
            getqr_content: DEFAULT_GET_QR.to_string(),
            async_url: DEFAULT_ASYNC_URL.to_string(),
        }
    }
}

impl LocalInfo {
    fn from_response(json: &Value) -> Self {
        let mut info = Self::default();
        let Some(local) = json.get("localInfo") else {
            return info;
        };
        let text = |key: &str| {
            local
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|value| !value.is_empty())
        };
        if let Some(value) = text("loginUrl") {
            info.login_url = value;
        }
        if let Some(value) = text("service") {
            info.service = value;
        }
        if let Some(value) = text("reqClientType") {
            info.req_client_type = value;
        }
        if let Some(value) = text("loginChannel") {
            info.login_channel = value;
        }
        if let Some(value) = text("lang") {
            info.lang = value;
        }
        if let Some(value) = text("clientID") {
            info.client_id = value;
        }
        if let Some(value) = text("regionCode") {
            info.region_code = value;
        }
        if let Some(value) = text("getqrContent") {
            info.getqr_content = value;
        }
        if let Some(value) = text("asyncURL") {
            info.async_url = value;
        }
        info
    }
}

struct HttpResponse {
    status: u16,
    location: Option<String>,
    set_cookies: Vec<String>,
    json: Option<Value>,
}

/// State machine for Huawei ID QR login without a WebView.
///
/// Blocking; run calls on a background executor. The flow is:
/// `start()` → render `qr_content` → poll `poll()` until `Confirmed` →
/// `complete()` (CAS callback + OAuth + final cloud session cookies).
pub struct QrLoginFlow {
    agent: ureq::Agent,
    device_id: String,
    /// Cookies used by CAS / callback / OAuth steps (name keyed).
    shared: HashMap<String, String>,
    /// Cookies for `/DimensionalCode/*` only; its JSESSIONID differs from CAS.
    qr: HashMap<String, String>,
    page_token: String,
    page_token_key: String,
    local_info: LocalInfo,
    qr_token: String,
    qr_code_param: String,
}

impl QrLoginFlow {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build();
        let device_id = (0..32)
            .map(|_| format!("{:02x}", fastrand::u8(..)))
            .collect::<String>();
        Self {
            agent,
            device_id,
            shared: HashMap::new(),
            qr: HashMap::new(),
            page_token: String::new(),
            page_token_key: String::new(),
            local_info: LocalInfo::default(),
            qr_token: String::new(),
            qr_code_param: String::new(),
        }
    }

    /// Fetch page info + QR info and return the URL to render as a QR code.
    pub fn start(&mut self) -> Result<LoginStart, NotesError> {
        self.shared.clear();
        self.qr.clear();
        self.page_token.clear();
        self.page_token_key.clear();
        self.qr_token.clear();
        self.qr_code_param.clear();
        self.local_info = LocalInfo::default();

        // 1. getPageInfo: pageToken/pageTokenKey + CAS session cookie.
        let page_body = form_body(&[
            ("reqClientType", "1"),
            ("loginChannel", "1000002"),
            ("clientID", "4805300"),
            ("lang", "zh-cn"),
            ("languageCode", "zh-cn"),
            ("loginUrl", DEFAULT_SERVICE),
            ("service", DEFAULT_SERVICE),
            ("scenesType", "0"),
            ("scope", "https://www.huawei.com/auth/account/pwdlowlogin"),
            ("pageName", "login"),
            ("interfaceName", "login/getPageInfo"),
            ("supportHarmonyTheme", "false"),
            ("regionCode", "cn"),
        ]);
        let page_url = format!(
            "{CAS_AJAX_BASE}/login/getPageInfo?reflushCode={}&cVersion=UP_CAS_6.26.4.100_blue",
            rand_float()
        );
        let page = self.post_form(
            &page_url,
            &page_body,
            "https://id1.cloud.huawei.com",
            LOGIN_REFERER,
            &[],
            None,
        )?;
        if page.status != 200 {
            return Err(NotesError::Login(format!(
                "获取登录页信息失败（HTTP {}）",
                page.status
            )));
        }
        let page_json = page
            .json
            .as_ref()
            .ok_or_else(|| NotesError::Login("登录页信息响应不是有效 JSON".to_string()))?;
        let is_success = json_is_true(page_json.get("isSuccess"));
        if !is_success {
            return Err(NotesError::Login("获取登录页信息失败".to_string()));
        }
        let mut shared = std::mem::take(&mut self.shared);
        apply_cookies(&mut shared, &page.set_cookies);
        self.shared = shared;
        self.page_token = json_string(page_json.get("pageToken"));
        self.page_token_key = json_string(page_json.get("pageTokenKey"));
        self.local_info = LocalInfo::from_response(page_json);
        if self.page_token.is_empty() || self.page_token_key.is_empty() {
            return Err(NotesError::Login("登录页缺少 pageToken".to_string()));
        }

        // 2. getqrInfo: QR content URL + qrToken + QR-session cookies.
        let qr_url = format!(
            "{}&reflushCode={}",
            self.local_info.getqr_content,
            rand_float()
        );
        let qr_body = form_body(&[
            ("appID", "com.huawei.hwidweb"),
            ("confirmFlag", "1"),
            ("version", "40200"),
            ("reqClientType", "700"),
            ("loginChannel", "7000700"),
            ("appBrand", "HUAWEI"),
            ("deviceID", &self.device_id),
            ("deviceType", "7"),
        ]);
        let common_cookie = cookie_header_with(
            &self.shared,
            &[("hwid_cas_sid", &self.device_id), ("sid", &self.device_id)],
        );
        let qr_resp = self.post_form(
            &qr_url,
            &qr_body,
            "https://id1.cloud.huawei.com",
            LOGIN_REFERER,
            &[],
            Some(&common_cookie),
        )?;
        if qr_resp.status != 200 {
            return Err(NotesError::Login(format!(
                "获取二维码失败（HTTP {}）",
                qr_resp.status
            )));
        }
        let qr_json = qr_resp
            .json
            .as_ref()
            .ok_or_else(|| NotesError::Login("二维码响应不是有效 JSON".to_string()))?;
        let content = json_string(qr_json.get("content"));
        let qr_token = json_string(qr_json.get("qrToken"));
        let qr_code = json_string(qr_json.get("qrCode"));
        if content.is_empty() || qr_token.is_empty() {
            return Err(NotesError::Login("二维码响应缺少必要字段".to_string()));
        }
        apply_cookies(&mut self.qr, &qr_resp.set_cookies);
        self.qr_token = qr_token;
        self.qr_code_param = url_param(&content, "qRCode").unwrap_or_else(|| qr_code.clone());
        let expires_at = json_string(qr_json.get("expiredTime"))
            .parse::<i64>()
            .unwrap_or(0);
        Ok(LoginStart {
            qr_content: content,
            expires_at,
            qr_code,
        })
    }

    /// Poll the scanned/confirmed state once. Blocking; returns quickly.
    pub fn poll(&self) -> Result<QrPoll, NotesError> {
        if self.qr_token.is_empty() {
            return Err(NotesError::Login("尚未获取二维码".to_string()));
        }
        let url = format!("{}&t={}", self.local_info.async_url, rand_float());
        let body = form_body(&[("qrToken", &self.qr_token)]);
        let response = self.post_form(
            &url,
            &body,
            "https://id1.cloud.huawei.com",
            LOGIN_REFERER,
            &[],
            Some(&cookie_header(&self.qr)),
        )?;
        let json = response
            .json
            .as_ref()
            .ok_or_else(|| NotesError::Login("扫码状态响应不是有效 JSON".to_string()))?;
        Ok(parse_qr_poll(json))
    }

    /// Exchange the confirmed QR login for a cloud.huawei.com session.
    pub fn complete(&mut self, confirmed: &ConfirmedLogin) -> Result<Session, NotesError> {
        // 1. codeRemoteLogin -> callbackURL + CAS SSO cookies.
        let mut params: Vec<(&str, &str)> = vec![
            ("loginUrl", &self.local_info.login_url),
            ("reqClientType", &self.local_info.req_client_type),
            ("service", &self.local_info.service),
            ("loginChannel", &self.local_info.login_channel),
            ("lang", &self.local_info.lang),
            ("appID", "com.huawei.hwidweb"),
            ("userID", &confirmed.user_id),
            ("siteID", &confirmed.site_id),
            ("accountType", &confirmed.account_type),
            ("code", &confirmed.code),
            ("qrCode", &self.qr_code_param),
            ("userAccount", &confirmed.user_account),
            ("clientID", &self.local_info.client_id),
            ("languageCode", &self.local_info.lang),
            ("regionCode", &self.local_info.region_code),
            ("hwid_cas_sid", &self.device_id),
            ("pageToken", &self.page_token),
            ("pageTokenKey", &self.page_token_key),
        ];
        if !confirmed.op_type.is_empty() {
            params.push(("opType", &confirmed.op_type));
        }
        let remote_body = form_body(&params);
        let remote_url = format!(
            "{CAS_AJAX_BASE}/codeRemoteLogin?reflushCode={}&cVersion=UP_CAS_6.26.4.100_blue",
            rand_float()
        );
        let remote_cookie = cookie_header_with(
            &self.shared,
            &[("hwid_cas_sid", &self.device_id), ("sid", &self.device_id)],
        );
        let remote = self.post_form(
            &remote_url,
            &remote_body,
            "https://id1.cloud.huawei.com",
            LOGIN_REFERER,
            &[],
            Some(&remote_cookie),
        )?;
        apply_cookies(&mut self.shared, &remote.set_cookies);
        let remote_json = remote
            .json
            .as_ref()
            .ok_or_else(|| NotesError::Login("登录确认响应不是有效 JSON".to_string()))?;
        let callback_url = remote_json
            .get("callbackURL")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_default();
        if callback_url.is_empty() || !json_is_true(remote_json.get("isSuccess")) {
            let code = json_string(remote_json.get("errorCode"));
            let desc = json_string(remote_json.get("errorDesc"));
            return Err(NotesError::Login(format!(
                "确认登录失败：{desc}{}",
                if code.is_empty() {
                    String::new()
                } else {
                    format!("（{code}）")
                }
            )));
        }

        // 2. Follow the CAS callback once: sets cloud loginID/token and
        //    redirects to the OAuth authorize page.
        let callback_cookie = cookie_header(&self.shared);
        let callback = self.get_no_redirect(&callback_url, Some(&callback_cookie))?;
        apply_cookies(&mut self.shared, &callback.set_cookies);
        let authorize_url = callback
            .location
            .as_deref()
            .map(|location| resolve_location(&callback_url, location))
            .ok_or_else(|| NotesError::Login("登录回调没有返回授权地址".to_string()))?;

        // 3. OAuth getLoginWay -> CAS remoteLogin -> loginCallback.
        let authorize_query = query_string(&authorize_url).unwrap_or_default();
        let oauth_origin = origin_of(&authorize_url);
        let get_way_url = format!(
            "{oauth_origin}/oauth2/ajax/getLoginWay?reflushCode={}",
            rand_float()
        );
        let get_way = self.post_form(
            &get_way_url,
            &authorize_query,
            &oauth_origin,
            &authorize_url,
            &[("fromLoginAuth", "false"), ("interfaceVersion", "v3")],
            Some(&cookie_header(&self.shared)),
        )?;
        apply_cookies(&mut self.shared, &get_way.set_cookies);
        let get_way_json = get_way
            .json
            .as_ref()
            .ok_or_else(|| NotesError::Login("OAuth 授权响应不是有效 JSON".to_string()))?;
        if !json_is_true(get_way_json.get("isSuccess")) {
            return Err(NotesError::Login("OAuth 授权请求失败".to_string()));
        }
        let cas_redirect = get_way_json
            .pointer("/loginInteractInfo/cas/casLoginRedirectUrl")
            .and_then(Value::as_str)
            .map(|url| url.replace(":443", ""))
            .filter(|url| !url.is_empty())
            .ok_or_else(|| NotesError::Login("OAuth 未返回登录地址".to_string()))?;

        let remote_login_cookie = cookie_header(&self.shared);
        let remote_login = self.get_no_redirect(&cas_redirect, Some(&remote_login_cookie))?;
        apply_cookies(&mut self.shared, &remote_login.set_cookies);
        let login_callback_url = remote_login
            .location
            .as_deref()
            .map(|location| resolve_location(&cas_redirect, location))
            .ok_or_else(|| NotesError::Login("CAS 未返回登录回调地址".to_string()))?;

        // Load the callback page so its cookies (if any) are stored.
        let callback_page =
            self.get_no_redirect(&login_callback_url, Some(&cookie_header(&self.shared)))?;
        apply_cookies(&mut self.shared, &callback_page.set_cookies);

        // 4. OAuth login with the CAS ticket -> authorization code URL.
        let login_query = query_string(&login_callback_url).unwrap_or_default();
        let login_origin = origin_of(&login_callback_url);
        let oauth_login_url = format!(
            "{login_origin}/oauth2/ajax/login?reflushCode={}",
            rand_float()
        );
        let oauth_login = self.post_form(
            &oauth_login_url,
            &login_query,
            &login_origin,
            &login_callback_url,
            &[("fromLoginAuth", "false"), ("interfaceVersion", "v3")],
            Some(&cookie_header(&self.shared)),
        )?;
        apply_cookies(&mut self.shared, &oauth_login.set_cookies);
        let oauth_login_json = oauth_login
            .json
            .as_ref()
            .ok_or_else(|| NotesError::Login("OAuth 登录响应不是有效 JSON".to_string()))?;
        let code = oauth_login_json
            .get("code")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_default();
        if code.is_empty() || !json_is_true(oauth_login_json.get("isSuccess")) {
            return Err(NotesError::Login("OAuth 登录未返回授权码".to_string()));
        }

        // 5. Follow the authorization code redirect chain to cloud.huawei.com
        //    and collect the final session cookies.
        let mut code_url = code;
        for _ in 0..10 {
            let cookie = cookie_header(&self.shared);
            let response = self.get_no_redirect(&code_url, Some(&cookie))?;
            apply_cookies(&mut self.shared, &response.set_cookies);
            let Some(location) = response.location.as_deref() else {
                break;
            };
            code_url = resolve_location(&code_url, location);
        }

        let cookies = self
            .shared
            .iter()
            .filter(|(name, _)| !CAS_COOKIE_NAMES.contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), value.clone()));
        let session = Session::from_pairs(cookies);
        if !session.is_authenticated() {
            return Err(NotesError::Login(
                "登录完成但未获取到有效会话 Cookie".to_string(),
            ));
        }
        Ok(session)
    }

    fn post_form(
        &self,
        url: &str,
        body: &str,
        origin: &str,
        referer: &str,
        extra_headers: &[(&str, &str)],
        cookie: Option<&str>,
    ) -> Result<HttpResponse, NotesError> {
        let mut request = self
            .agent
            .post(url)
            .set("Content-Type", "application/x-www-form-urlencoded")
            .set("Accept", "application/json, text/plain, */*")
            .set("Origin", origin)
            .set("Referer", referer)
            .set("User-Agent", USER_AGENT)
            .set("DNT", "1");
        if let Some(cookie) = cookie.filter(|cookie| !cookie.is_empty()) {
            request = request.set("Cookie", cookie);
        }
        for (name, value) in extra_headers {
            request = request.set(name, value);
        }
        read_response(request.send_string(body))
    }

    fn get_no_redirect(&self, url: &str, cookie: Option<&str>) -> Result<HttpResponse, NotesError> {
        let mut request = self
            .agent
            .get(url)
            .set(
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .set("Referer", LOGIN_REFERER)
            .set("User-Agent", USER_AGENT);
        if let Some(cookie) = cookie.filter(|cookie| !cookie.is_empty()) {
            request = request.set("Cookie", cookie);
        }
        read_response(request.call())
    }
}

impl Default for QrLoginFlow {
    fn default() -> Self {
        Self::new()
    }
}

/// Parse a `/DimensionalCode/async` JSON body.
pub fn parse_qr_poll(json: &Value) -> QrPoll {
    let code = json_string(json.get("resultCode"));
    match code.as_str() {
        "0" => QrPoll::Confirmed(ConfirmedLogin {
            user_id: json_string(json.get("userID")),
            site_id: json_string(json.get("siteID")),
            account_type: json_string(json.get("accountType")),
            code: json_string(json.get("code")),
            user_account: json_string(json.get("userAccount")),
            op_type: json_string(json.get("opType")),
        }),
        "103000202" => QrPoll::Scanned,
        "103000201" => QrPoll::Expired,
        // 103000200 (and any other interim code) means "not confirmed yet";
        // the browser client also keeps polling for these.
        _ => QrPoll::Waiting,
    }
}

fn read_response(result: Result<ureq::Response, ureq::Error>) -> Result<HttpResponse, NotesError> {
    let response = match result {
        Ok(response) => response,
        Err(ureq::Error::Status(_, response)) => response,
        Err(error) => {
            return Err(NotesError::Transport(format!("登录网络请求失败：{error}")));
        }
    };
    let status = response.status();
    let location = response.header("location").map(str::to_string);
    let set_cookies: Vec<String> = response
        .all("set-cookie")
        .into_iter()
        .map(str::to_string)
        .collect();
    let text = response
        .into_string()
        .map_err(|error| NotesError::Transport(format!("读取登录响应失败：{error}")))?;
    let json = serde_json::from_str::<Value>(&text).ok();
    Ok(HttpResponse {
        status,
        location,
        set_cookies,
        json,
    })
}

fn apply_cookies(jar: &mut HashMap<String, String>, set_cookies: &[String]) {
    for cookie in set_cookies {
        let first = cookie.split(';').next().unwrap_or_default().trim();
        if let Some((name, value)) = first.split_once('=') {
            let name = name.trim();
            if !name.is_empty() {
                jar.insert(name.to_string(), value.trim().to_string());
            }
        }
    }
}

fn cookie_header(jar: &HashMap<String, String>) -> String {
    jar.iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn cookie_header_with(jar: &HashMap<String, String>, extra: &[(&str, &str)]) -> String {
    let mut pairs: Vec<(String, String)> = jar
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    for (name, value) in extra {
        pairs.retain(|(existing, _)| existing != name);
        pairs.push((name.to_string(), value.to_string()));
    }
    pairs
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn json_is_true(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(true)) => true,
        Some(Value::String(text)) => text == "true" || text == "1",
        Some(Value::Number(number)) => number.as_i64() == Some(1),
        _ => false,
    }
}

fn json_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(boolean)) => boolean.to_string(),
        _ => String::new(),
    }
}

fn rand_float() -> String {
    format!("0.{:016}", fastrand::u64(..))
}

fn encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn decode_component(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                if let Some(byte) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    out.push(byte);
                    index += 3;
                    continue;
                }
                out.push(bytes[index]);
                index += 1;
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn form_body(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", encode_component(name), encode_component(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn query_string(url: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    let query = query.split('#').next().unwrap_or(query);
    Some(query.to_string())
}

fn url_param(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1.split('#').next().unwrap_or_default();
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if decode_component(key) == name {
            return Some(decode_component(value));
        }
    }
    None
}

fn origin_of(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::new();
    };
    let host = rest.split('/').next().unwrap_or(rest);
    format!("{scheme}://{host}")
}

fn resolve_location(base: &str, location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        return location.to_string();
    }
    if let Some(rest) = location.strip_prefix("//") {
        let scheme = base
            .split_once("://")
            .map(|(scheme, _)| scheme)
            .unwrap_or("https");
        return format!("{scheme}://{rest}");
    }
    let origin = origin_of(base);
    if location.starts_with('/') {
        format!("{origin}{location}")
    } else {
        format!("{origin}/{location}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn poll_codes_map_to_states() {
        assert!(matches!(
            parse_qr_poll(&json!({"resultCode": "103000200", "errorDesc": "Please to login."})),
            QrPoll::Waiting
        ));
        assert!(matches!(
            parse_qr_poll(&json!({"resultCode": "103000202"})),
            QrPoll::Scanned
        ));
        assert!(matches!(
            parse_qr_poll(&json!({"resultCode": "103000201"})),
            QrPoll::Expired
        ));
        let QrPoll::Confirmed(info) = parse_qr_poll(&json!({
            "resultCode": "0", "userID": "80086", "siteID": "1", "accountType": 2,
            "code": "abc", "userAccount": "176******69"
        })) else {
            panic!("expected confirmed");
        };
        assert_eq!(info.user_id, "80086");
        assert_eq!(info.account_type, "2");
        assert_eq!(info.site_id, "1");
        assert_eq!(info.op_type, "");
    }

    #[test]
    fn form_and_query_helpers() {
        assert_eq!(
            form_body(&[
                ("userID", "80086"),
                (
                    "service",
                    "https://cloud.huawei.com:443/others/login.action"
                )
            ]),
            "userID=80086&service=https%3A%2F%2Fcloud.huawei.com%3A443%2Fothers%2Flogin.action"
        );
        let content = "https://id1.cloud.huawei.com/qrcode/login.jsp?loginChannel=7000700&qRCode=QrCode_abc&x=1";
        assert_eq!(url_param(content, "qRCode").as_deref(), Some("QrCode_abc"));
        assert_eq!(
            query_string("https://a/b?x=1&y=2").as_deref(),
            Some("x=1&y=2")
        );
        assert_eq!(
            origin_of("https://oauth-login1.cloud.huawei.com/oauth2/v3/loginCallback?x=1"),
            "https://oauth-login1.cloud.huawei.com"
        );
        assert_eq!(
            resolve_location("https://a.example/x", "/y?z=1"),
            "https://a.example/y?z=1"
        );
    }

    #[test]
    fn cookies_merge_and_cas_names_are_filtered() {
        let mut jar = HashMap::new();
        apply_cookies(
            &mut jar,
            &[
                "A=1; Path=/; HttpOnly".to_string(),
                "B=2; Domain=x".to_string(),
            ],
        );
        apply_cookies(&mut jar, &["A=3".to_string()]);
        assert_eq!(jar.get("A").map(String::as_str), Some("3"));
        assert_eq!(jar.get("B").map(String::as_str), Some("2"));

        let mut jar = HashMap::new();
        apply_cookies(
            &mut jar,
            &[
                "CASTGC=secret".to_string(),
                "loginID=1".to_string(),
                "token=2".to_string(),
            ],
        );
        let session = Session::from_pairs(
            jar.iter()
                .filter(|(name, _)| !CAS_COOKIE_NAMES.contains(&name.as_str()))
                .map(|(name, value)| (name.clone(), value.clone())),
        );
        assert!(session.is_authenticated());
        assert!(session.cookie("CASTGC").is_none());
    }
}
