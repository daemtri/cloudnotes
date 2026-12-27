use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};

use crate::content;
use crate::error::NotesError;
use crate::model::{
    NoteDetail, NoteDetailInfo, NoteDetailResponse, NoteListItem, NoteListPage, SimpleNoteResponse,
    TagCatalog, TagQueryResponse,
};
use crate::session::Session;

const BASE_URL: &str = "https://cloud.huawei.com";
const REFERER_URL: &str = "https://cloud.huawei.com/home";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";

struct ClientState {
    session: Session,
    start_cursor: String,
    ctag_note_info: String,
    ctag_note_tag: String,
    ctag_task_info: String,
    discard_list: Vec<Value>,
    device_id: String,
}

struct Snapshot {
    session: Session,
    start_cursor: String,
    ctag_note_info: String,
    ctag_note_tag: String,
    discard_list: Vec<Value>,
}

/// Synchronous client for Huawei Cloud notes.
///
/// The client holds the session cookies and rotates `CSRFToken` automatically.
/// It is safe to call from several background threads; network calls are
/// blocking and should be run on a background executor.
pub struct CloudNotesClient {
    agent: ureq::Agent,
    state: Mutex<ClientState>,
    base_url: String,
}

impl CloudNotesClient {
    pub fn new(session: Session) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build();
        let device_id = (0..32)
            .map(|_| format!("{:02x}", fastrand::u8(..)))
            .collect::<String>();
        Self {
            agent,
            state: Mutex::new(ClientState {
                session,
                start_cursor: String::new(),
                ctag_note_info: String::new(),
                ctag_note_tag: String::new(),
                ctag_task_info: String::new(),
                discard_list: Vec::new(),
                device_id,
            }),
            base_url: BASE_URL.to_string(),
        }
    }

    pub fn session(&self) -> Session {
        self.state
            .lock()
            .map(|state| state.session.clone())
            .unwrap_or_default()
    }

    pub fn session_is_authenticated(&self) -> bool {
        self.state
            .lock()
            .map(|state| state.session.is_authenticated())
            .unwrap_or(false)
    }

    fn snapshot(&self) -> Result<Snapshot, NotesError> {
        let state = self
            .state
            .lock()
            .map_err(|_| NotesError::Transport("内部状态锁失败".to_string()))?;
        Ok(Snapshot {
            session: state.session.clone(),
            start_cursor: state.start_cursor.clone(),
            ctag_note_info: state.ctag_note_info.clone(),
            ctag_note_tag: state.ctag_note_tag.clone(),
            discard_list: state.discard_list.clone(),
        })
    }

    fn post(&self, path: &str, body: Value) -> Result<Value, NotesError> {
        let mut refreshed_csrf = false;
        loop {
            let (header_csrf, set_cookies, text) = self.send_post(path, &body)?;
            self.absorb_response_state(header_csrf, &set_cookies);
            // A stale CSRFToken makes write endpoints answer HTTP 200 with an
            // empty body. Fetch a fresh token from /home and retry once.
            if text.trim().is_empty() && !refreshed_csrf {
                refreshed_csrf = true;
                self.refresh_csrf()?;
                continue;
            }
            let json: Value = serde_json::from_str(&text).map_err(|_| {
                let preview: String = text.chars().take(160).collect();
                NotesError::Parse(format!("响应不是有效 JSON：{preview}"))
            })?;
            self.absorb_json_state(&json);
            check_api_result(&json)?;
            return Ok(json);
        }
    }

    /// The server rotates `CSRFToken` on writes and rejects stale tokens with
    /// an empty HTTP 200; loading `/home` hands out a fresh token.
    fn refresh_csrf(&self) -> Result<(), NotesError> {
        let snapshot = self.snapshot()?;
        let response = match self
            .agent
            .get(&format!("{}/home", self.base_url))
            .set(
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .set("Cookie", &snapshot.session.cookie_header())
            .set("User-Agent", USER_AGENT)
            .set("DNT", "1")
            .call()
        {
            Ok(response) => response,
            Err(ureq::Error::Status(401, _)) => return Err(NotesError::AuthExpired),
            Err(ureq::Error::Status(status, _)) => {
                return Err(NotesError::Transport(format!(
                    "刷新登录令牌失败（HTTP {status}）"
                )));
            }
            Err(error) => return Err(NotesError::Transport(error.to_string())),
        };
        let header_csrf = response.header("csrftoken").map(str::to_string);
        let set_cookies: Vec<String> = response
            .all("set-cookie")
            .into_iter()
            .map(str::to_string)
            .collect();
        let _ = response.into_string();
        self.absorb_response_state(header_csrf, &set_cookies);
        let has_token = self
            .state
            .lock()
            .map(|state| state.session.csrf_token().is_some())
            .unwrap_or(false);
        if !has_token {
            return Err(NotesError::Transport(
                "刷新登录令牌失败：响应未包含 csrftoken".to_string(),
            ));
        }
        Ok(())
    }

    fn send_post(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<(Option<String>, Vec<String>, String), NotesError> {
        let snapshot = self.snapshot()?;
        let device_id = self
            .state
            .lock()
            .map(|state| state.device_id.clone())
            .map_err(|_| NotesError::Transport("内部状态锁失败".to_string()))?;
        let session = &snapshot.session;

        let mut request = self
            .agent
            .post(&format!("{}{path}", self.base_url))
            .set("Content-Type", "application/json;charset=UTF-8")
            .set("Accept", "application/json, text/plain, */*")
            .set("Cache-Control", "no-cache")
            .set("Cookie", &session.cookie_header())
            .set("Origin", BASE_URL)
            .set("Referer", REFERER_URL)
            .set("User-Agent", USER_AGENT)
            .set("DNT", "1")
            .set("x-hw-device-category", "Web")
            .set("x-hw-device-type", "7")
            .set("x-hw-client-mode", "frontend")
            .set("x-hw-os-brand", "Web")
            .set("x-hw-app-brand-id", "1")
            .set("x-hw-account-brand-id", "0")
            .set("x-hw-device-brand", "HUAWEI")
            .set("x-hw-device-manufacturer", "HUAWEI")
            .set("x-hw-device-id", &device_id);
        if let Some(csrf) = session.csrf_token() {
            request = request.set("CSRFToken", csrf);
        }
        if let Some(user_id) = session.user_id() {
            request = request.set("userId", user_id);
        }

        let response = match request.send_json(body) {
            Ok(response) => response,
            Err(ureq::Error::Status(401, _)) => return Err(NotesError::AuthExpired),
            Err(ureq::Error::Status(status, response)) => {
                let text = response.into_string().unwrap_or_default();
                let preview: String = text.chars().take(200).collect();
                return Err(NotesError::Transport(format!(
                    "HTTP {status}{}",
                    if preview.is_empty() {
                        String::new()
                    } else {
                        format!("：{preview}")
                    }
                )));
            }
            Err(error) => return Err(NotesError::Transport(error.to_string())),
        };

        let header_csrf = response.header("csrftoken").map(str::to_string);
        let set_cookies: Vec<String> = response
            .all("set-cookie")
            .into_iter()
            .map(str::to_string)
            .collect();
        let text = response
            .into_string()
            .map_err(|error| NotesError::Transport(error.to_string()))?;
        Ok((header_csrf, set_cookies, text))
    }

    fn absorb_response_state(&self, header_csrf: Option<String>, set_cookies: &[String]) {
        if let Ok(mut state) = self.state.lock() {
            for cookie in set_cookies {
                state.session.apply_set_cookie(cookie);
            }
            if let Some(csrf) = header_csrf {
                state.session.update_csrf(&csrf);
            }
        }
    }

    fn absorb_json_state(&self, json: &Value) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(cursor) = json.get("startCursor").and_then(Value::as_str) {
                if !cursor.is_empty() {
                    state.start_cursor = cursor.to_string();
                }
            }
            if let Some(value) = json.get("ctagNoteInfo") {
                state.ctag_note_info = ctag_string(value);
            }
            if let Some(value) = json.get("ctagNoteTag") {
                state.ctag_note_tag = ctag_string(value);
            }
            if let Some(value) = json.get("ctagTaskInfo") {
                state.ctag_task_info = ctag_string(value);
            }
            if let Some(list) = json.get("discardList").and_then(Value::as_array) {
                state.discard_list = list.clone();
            }
        }
    }

    /// `/notepad/notetag/query`
    pub fn query_tags(&self) -> Result<TagCatalog, NotesError> {
        let json = self.post(
            "/notepad/notetag/query",
            json!({ "index": 0, "traceId": content::gen_trace("03135") }),
        )?;
        let response: TagQueryResponse = serde_json::from_value(json)
            .map_err(|error| NotesError::Parse(format!("分类响应解析失败：{error}")))?;
        Ok(TagCatalog::from_rsp(response.rsp_info))
    }

    /// `/notepad/simplenote/query` — fetch the full note list in one call.
    pub fn query_all_notes(&self) -> Result<NoteListPage, NotesError> {
        let json = self.post(
            "/notepad/simplenote/query",
            json!({
                "index": 0,
                "status": 0,
                "guids": "",
                "traceId": content::gen_trace("03131"),
            }),
        )?;
        let response: SimpleNoteResponse = serde_json::from_value(json)
            .map_err(|error| NotesError::Parse(format!("笔记列表响应解析失败：{error}")))?;
        Ok(NoteListPage {
            notes: response
                .rsp_info
                .note_list
                .into_iter()
                .map(NoteListItem::from_raw)
                .collect(),
            start_cursor: response.start_cursor.unwrap_or_default(),
        })
    }

    /// `/notepad/note/query`
    pub fn query_note(&self, guid: &str, kind: &str) -> Result<NoteDetail, NotesError> {
        let snapshot = self.snapshot()?;
        let json = self.post(
            "/notepad/note/query",
            json!({
                "ctagNoteInfo": snapshot.ctag_note_info,
                "startCursor": snapshot.start_cursor,
                "guid": guid,
                "kind": kind,
                "traceId": content::gen_trace("03131"),
            }),
        )?;
        let response: NoteDetailResponse = serde_json::from_value(json)
            .map_err(|error| NotesError::Parse(format!("笔记详情响应解析失败：{error}")))?;
        let info = response.rsp_info.ok_or(NotesError::NotFound)?;
        NoteDetail::from_info(info)
    }

    /// `/notepad/note/create`
    pub fn create_note(
        &self,
        title: &str,
        body: &str,
        tag_id: &str,
    ) -> Result<NoteDetailInfo, NotesError> {
        let snapshot = self.snapshot()?;
        let now = content::now_millis();
        let (new_guid, note_data) = content::build_new_note_data(title, body, tag_id, now);
        let json = self.post(
            "/notepad/note/create",
            json!({
                "reqInfo": {
                    "kind": "note",
                    "data": note_data.to_string(),
                    "simpleNote": "",
                },
                "ctagNoteInfo": snapshot.ctag_note_info,
                "ctagNoteTag": snapshot.ctag_note_tag,
                "startCursor": snapshot.start_cursor,
                "guid": new_guid,
                "traceId": content::gen_trace("03131"),
            }),
        )?;
        let response: NoteDetailResponse = serde_json::from_value(json)
            .map_err(|error| NotesError::Parse(format!("创建响应解析失败：{error}")))?;
        response
            .rsp_info
            .ok_or_else(|| NotesError::Parse("创建响应缺少 rspInfo".to_string()))
    }

    /// `/notepad/note/update`
    pub fn update_note(
        &self,
        detail: &NoteDetail,
        title: &str,
        body: &str,
    ) -> Result<NoteDetailInfo, NotesError> {
        let snapshot = self.snapshot()?;
        let mut data = detail.raw_data.clone();
        content::apply_draft_to_note_data(&mut data, title, body, content::now_millis());
        let json = self.post(
            "/notepad/note/update",
            json!({
                "reqInfo": {
                    "data": data.to_string(),
                    "guid": detail.guid,
                    "etag": detail.etag,
                    "simpleNote": "",
                    "kind": detail.kind,
                },
                "ctagNoteInfo": snapshot.ctag_note_info,
                "ctagNoteTag": snapshot.ctag_note_tag,
                "startCursor": snapshot.start_cursor,
                "traceId": content::gen_trace("03133"),
            }),
        )?;
        let response: NoteDetailResponse = serde_json::from_value(json)
            .map_err(|error| NotesError::Parse(format!("更新响应解析失败：{error}")))?;
        response
            .rsp_info
            .ok_or_else(|| NotesError::Parse("更新响应缺少 rspInfo".to_string()))
    }

    /// `/notepad/note/delete` — move the note out of the active list.
    pub fn delete_note(&self, item: &NoteListItem) -> Result<(), NotesError> {
        let snapshot = self.snapshot()?;
        self.post(
            "/notepad/note/delete",
            json!({
                "ctagNoteInfo": snapshot.ctag_note_info,
                "ctagNoteTag": snapshot.ctag_note_tag,
                "startCursor": snapshot.start_cursor,
                "notepadInfoList": [{
                    "simpleNote": "",
                    "etag": item.etag,
                    "uuid": item.uuid,
                    "guid": item.guid,
                    "kind": item.kind,
                }],
                "traceId": content::gen_trace("03134"),
            }),
        )?;
        Ok(())
    }

    /// `/notepad/note/hardDeleteNote`
    pub fn hard_delete_note(&self, item: &NoteListItem) -> Result<(), NotesError> {
        let snapshot = self.snapshot()?;
        self.post(
            "/notepad/note/hardDeleteNote",
            json!({
                "ctagNoteInfo": snapshot.ctag_note_info,
                "ctagNoteTag": snapshot.ctag_note_tag,
                "startCursor": snapshot.start_cursor,
                "discardList": snapshot.discard_list,
                "notepadInfoList": [{
                    "guid": item.guid,
                    "uuid": item.uuid,
                    "kind": item.kind,
                }],
                "traceId": content::gen_trace("03134"),
            }),
        )?;
        Ok(())
    }

    /// Soft delete followed by permanent delete.
    pub fn delete_note_permanently(&self, item: &NoteListItem) -> Result<(), NotesError> {
        self.delete_note(item)?;
        self.hard_delete_note(item)
    }
}

fn ctag_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn check_api_result(json: &Value) -> Result<(), NotesError> {
    let Some(result) = json.get("Result").or_else(|| json.get("result")) else {
        return Ok(());
    };
    let Some(code_value) = result.get("code") else {
        return Ok(());
    };
    let code = match code_value {
        Value::String(code) => code.clone(),
        Value::Number(number) => number.to_string(),
        _ => return Ok(()),
    };
    let desc = result
        .get("desc")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if code == "1001" {
        return Err(NotesError::LoggedInElsewhere);
    }
    if code != "0" {
        if desc.to_ascii_lowercase().contains("not found") {
            return Err(NotesError::NotFound);
        }
        return Err(NotesError::Api { code, desc });
    }
    if desc.to_ascii_lowercase().contains("resource not found") {
        return Err(NotesError::NotFound);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    #[derive(Debug)]
    struct TestRequest {
        method: String,
        path: String,
        headers: Vec<(String, String)>,
    }

    impl TestRequest {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        }
    }

    fn spawn_test_server(responses: Vec<String>) -> (String, mpsc::Receiver<TestRequest>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            for (stream, response) in listener.incoming().zip(responses) {
                let Ok(stream) = stream else {
                    break;
                };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or_default().to_string();
                let path = parts.next().unwrap_or_default().to_string();
                let mut headers = Vec::new();
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() {
                        break;
                    }
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    if let Some((key, value)) = line.split_once(':') {
                        let key = key.trim().to_string();
                        let value = value.trim().to_string();
                        if key.eq_ignore_ascii_case("content-length") {
                            content_length = value.parse().unwrap_or(0);
                        }
                        headers.push((key, value));
                    }
                }
                if content_length > 0 {
                    let mut body = vec![0u8; content_length];
                    let _ = reader.read_exact(&mut body);
                }
                let _ = sender.send(TestRequest {
                    method,
                    path,
                    headers,
                });
                let mut stream = stream;
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}"), receiver)
    }

    fn empty_response() -> String {
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
    }

    fn home_response() -> String {
        let body = "<html></html>";
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: CSRFToken=fresh-token; Path=/\r\ncsrftoken: fresh-token\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn json_response(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn test_client(base_url: String, csrf: &str) -> CloudNotesClient {
        let mut client = CloudNotesClient::new(Session::from_pairs([
            ("loginID", "login"),
            ("token", "token"),
            ("CSRFToken", csrf),
        ]));
        client.base_url = base_url;
        client
    }

    #[test]
    fn stale_csrf_empty_response_refreshes_and_retries() {
        let (base_url, requests) = spawn_test_server(vec![
            empty_response(),
            home_response(),
            json_response("{\"Result\":{\"code\":\"0\",\"desc\":\"success\"},\"value\":42}"),
        ]);
        let client = test_client(base_url, "stale-token");

        let json = client
            .post("/notepad/note/create", json!({"hello": "world"}))
            .unwrap();
        assert_eq!(json["value"], 42);

        let first = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        let second = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        let third = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first.method, "POST");
        assert_eq!(first.header("CSRFToken"), Some("stale-token"));
        assert_eq!(second.method, "GET");
        assert_eq!(second.path, "/home");
        assert_eq!(third.method, "POST");
        assert_eq!(third.path, "/notepad/note/create");
        assert_eq!(third.header("CSRFToken"), Some("fresh-token"));
        assert!(requests.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn valid_json_response_does_not_refresh_csrf() {
        let (base_url, requests) = spawn_test_server(vec![json_response(
            "{\"Result\":{\"code\":\"0\",\"desc\":\"success\"},\"value\":1}",
        )]);
        let client = test_client(base_url, "stale-token");

        let json = client.post("/notepad/notetag/query", json!({})).unwrap();
        assert_eq!(json["value"], 1);

        let first = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first.method, "POST");
        assert_eq!(first.header("CSRFToken"), Some("stale-token"));
        assert!(requests.recv_timeout(Duration::from_millis(150)).is_err());
    }

    #[test]
    fn empty_response_retries_csrf_refresh_only_once() {
        let (base_url, requests) =
            spawn_test_server(vec![empty_response(), home_response(), empty_response()]);
        let client = test_client(base_url, "stale-token");

        let error = client.post("/notepad/note/create", json!({})).unwrap_err();
        assert!(matches!(error, NotesError::Parse(_)), "got {error:?}");

        let first = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        let second = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        let third = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first.method, "POST");
        assert_eq!(second.method, "GET");
        assert_eq!(second.path, "/home");
        assert_eq!(third.method, "POST");
        assert_eq!(third.header("CSRFToken"), Some("fresh-token"));
        assert!(requests.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn result_codes_map_to_errors() {
        assert!(check_api_result(&json!({"Result": {"code": "0", "desc": "success"}})).is_ok());
        assert!(matches!(
            check_api_result(&json!({"Result": {"code": "0", "desc": "Resource not found"}})),
            Err(NotesError::NotFound)
        ));
        assert!(matches!(
            check_api_result(&json!({"Result": {"code": "1001", "desc": "other device"}})),
            Err(NotesError::LoggedInElsewhere)
        ));
        assert!(matches!(
            check_api_result(&json!({"Result": {"code": "40001", "desc": "limit"}})),
            Err(NotesError::Api { .. })
        ));
        assert!(matches!(
            check_api_result(&json!({"result": {"code": "0", "desc": "ok"}})),
            Ok(())
        ));
    }
}
