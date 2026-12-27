use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

/// Separator used by the classic note content format.
const LINE_SEPARATOR: &str = "<>><><<<";

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Same shape the web client uses for `currentNotePadVersion`:
/// `4 hex chars - millisecond timestamp - 5 random digits`.
pub fn gen_version() -> String {
    format!(
        "{:04x}-{}-{:05}",
        fastrand::u32(0..=0xffff),
        now_millis(),
        fastrand::u32(0..=99_999)
    )
}

/// Temporary guid for a new note.
pub fn gen_new_note_guid() -> String {
    format!("newNote{}", gen_version())
}

/// Trace id embedded in every request body.
pub fn gen_trace(prefix: &str) -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut suffix = String::with_capacity(8);
    for _ in 0..8 {
        suffix.push(char::from(b'0' + fastrand::u8(1..=9)));
    }
    format!("{prefix}_02_{secs}_{suffix}")
}

pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn decode_html_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        let Some(semi) = after.find(';').filter(|&semi| semi <= 12) else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let entity = &after[1..semi];
        let decoded = match entity {
            "nbsp" => Some(' '),
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            _ => {
                if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

fn parse_json_string(value: Option<&Value>) -> Option<Value> {
    let raw = value?.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    serde_json::from_str(raw).ok()
}

fn attr_value(open_tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = open_tag.find(&needle)? + needle.len();
    let rest = &open_tag[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn html_fragment_to_text(fragment: &str) -> String {
    let mut out = String::new();
    let mut rest = fragment;
    while !rest.is_empty() {
        if let Some(lt) = rest.find('<') {
            out.push_str(&rest[..lt]);
            let after = &rest[lt..];
            if after.len() >= 3 && after[..3].eq_ignore_ascii_case("<br") {
                if let Some(gt) = after.find('>') {
                    out.push('\n');
                    rest = &after[gt + 1..];
                    continue;
                }
            }
            if let Some(gt) = after.find('>') {
                rest = &after[gt + 1..];
                continue;
            }
            out.push('<');
            rest = &after[1..];
        } else {
            out.push_str(rest);
            break;
        }
    }
    decode_html_entities(&out)
}

fn parse_html_body(html: &str, title: &str) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut rest = html;
    let mut first_element = true;
    let mut found_element = false;
    while let Some(start) = rest.find("<element") {
        let after = &rest[start..];
        let Some(open_end) = after.find('>') else {
            break;
        };
        let open_tag = &after[..=open_end];
        let element_kind = attr_value(open_tag, "type").unwrap_or_else(|| "Text".to_string());
        let inner_start = start + open_end + 1;
        let Some(close_rel) = rest[inner_start..].find("</element>") else {
            break;
        };
        let inner = &rest[inner_start..inner_start + close_rel];
        rest = &rest[inner_start + close_rel + "</element>".len()..];

        let text = html_fragment_to_text(inner);
        let is_title_element = first_element
            && element_kind == "Text"
            && !title.trim().is_empty()
            && text.trim() == title.trim();
        first_element = false;
        if is_title_element {
            continue;
        }
        found_element = true;
        if element_kind == "Bullet" {
            let trimmed = text.strip_prefix(' ').unwrap_or(&text);
            let mut chars = trimmed.chars();
            match chars.next() {
                Some('1') => lines.push(format!("☑ {}", chars.as_str())),
                Some('0') => lines.push(format!("☐ {}", chars.as_str())),
                _ => lines.push(format!("• {}", text)),
            }
        } else if element_kind == "Text" {
            lines.push(text);
        } else {
            lines.push(format!("[{}]", element_kind));
        }
    }
    if !found_element {
        return None;
    }
    let body = lines.join("\n");
    Some(body.trim_end_matches('\n').to_string())
}

fn parse_classic_body(raw: &str) -> String {
    let mut lines = Vec::new();
    for segment in raw.split(LINE_SEPARATOR) {
        if segment.is_empty() {
            continue;
        }
        let (line_type, rest) = segment.split_once('|').unwrap_or(("Text", segment));
        match line_type {
            "Text" => lines.push(rest.trim_end_matches('\u{200b}').to_string()),
            "Bullet" => {
                let mut chars = rest.chars();
                match chars.next() {
                    Some('1') => lines.push(format!("☑ {}", chars.as_str())),
                    Some('0') => lines.push(format!("☐ {}", chars.as_str())),
                    _ => lines.push(format!("• {}", rest)),
                }
            }
            "Attachment" | "Video" | "Audio" | "File" => lines.push(format!("[{line_type}]")),
            _ => lines.push(rest.to_string()),
        }
    }
    lines.join("\n").trim_end_matches('\n').to_string()
}

fn data10_content_entries(content: &Value) -> Option<Vec<Value>> {
    let data10 = parse_json_string(content.get("data10"))?;
    let content_json = data10.get("contentJson")?.as_str()?.trim();
    if content_json.is_empty() {
        return None;
    }
    let entries: Vec<Value> = serde_json::from_str(content_json).ok()?;
    Some(entries)
}

fn parse_data10_body(content: &Value) -> Option<String> {
    let entries = data10_content_entries(content)?;
    let mut out = String::new();
    for entry in entries {
        if let Some(text) = entry.get("_content").and_then(Value::as_str) {
            out.push_str(text);
        }
    }
    let body = out.trim_end_matches('\n').to_string();
    if body.is_empty() { None } else { Some(body) }
}

/// Title stored in `data5.data1`; falls back to the first line of `title`.
pub fn parse_title(content: &Value) -> String {
    if let Some(data5) = parse_json_string(content.get("data5")) {
        if let Some(title) = data5.get("data1").and_then(Value::as_str) {
            let title = title.trim();
            if !title.is_empty() {
                return title.to_string();
            }
        }
    }
    content
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Plain-text body. Older notes keep it in `content`, classic HTML notes in
/// `html_content`, and rich notes in `data10.contentJson`.
pub fn parse_body(content: &Value) -> String {
    if let Some(raw) = content.get("content").and_then(Value::as_str) {
        if !raw.trim().is_empty() {
            return parse_classic_body(raw);
        }
    }
    let title = parse_title(content);
    if let Some(html) = content.get("html_content").and_then(Value::as_str) {
        if let Some(body) = parse_html_body(html, &title) {
            return body;
        }
    }
    parse_data10_body(content).unwrap_or_default()
}

/// Reason a note cannot be safely edited as plain text.
pub fn read_only_reason(data: &Value) -> Option<&'static str> {
    let content = data.get("content")?;
    let int_flag = |name: &str| content.get(name).and_then(Value::as_i64).unwrap_or(0);
    let non_empty_str = |name: &str| {
        content
            .get(name)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    };
    let non_empty_json_list = |name: &str| {
        content
            .get(name)
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|value| !value.is_empty() && value != "[]" && value != "null")
    };

    if int_flag("has_audio") == 1 || non_empty_str("data2") {
        return Some("语音笔记仅支持查看");
    }
    if non_empty_str("data8") {
        return Some("含网页卡片，仅支持查看");
    }
    if !data
        .get("fileList")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
        || int_flag("has_attachment") == 1
        || non_empty_str("first_attach_name")
        || non_empty_json_list("data3")
        || non_empty_json_list("unstructure")
    {
        return Some("含附件，仅支持查看");
    }
    if data10_content_entries(content).is_some_and(|entries| !entries.is_empty()) {
        return Some("富文本笔记仅支持查看");
    }
    if int_flag("has_todo") == 1 {
        return Some("待办笔记仅支持查看");
    }
    None
}

fn plain_fields(title: &str, body: &str) -> (String, String, String) {
    let lines: Vec<&str> = if body.is_empty() {
        Vec::new()
    } else {
        body.split('\n').collect()
    };
    let content = if lines.is_empty() {
        "Text|".to_string()
    } else {
        lines
            .iter()
            .map(|line| format!("Text|{}", line.trim_end_matches('\r')))
            .collect::<Vec<_>>()
            .join(LINE_SEPARATOR)
    };
    let mut html = format!(
        "<note><element type=\"Text\"><hw_font size =\"1.0\">{}</hw_font></element>",
        escape_html(title)
    );
    if lines.is_empty() {
        html.push_str("<element type=\"Text\"></element>");
    } else {
        for line in &lines {
            html.push_str(&format!(
                "<element type=\"Text\">{}</element>",
                escape_html(line.trim_end_matches('\r'))
            ));
        }
    }
    html.push_str("</note>");
    let title_field = if lines.is_empty() {
        format!("{title}\n")
    } else {
        format!("{title}\n{body}")
    };
    (content, html, title_field)
}

fn plain_data5(existing: Option<&Value>, title: &str) -> String {
    let mut map = existing
        .and_then(|value| parse_json_string(Some(value)))
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    map.insert("data1".to_string(), Value::String(title.to_string()));
    map.insert("data2".to_string(), Value::String("edit".to_string()));
    map.entry("data4".to_string())
        .or_insert_with(|| Value::String("1".to_string()));
    Value::Object(map).to_string()
}

/// A new plain-text note prepared for `/notepad/note/create`.
///
/// Returns `(temporary_guid, note_data)`; the note data is serialized into
/// `reqInfo.data` by [`crate::CloudNotesClient::create_note`].
pub fn build_new_note_data(title: &str, body: &str, tag_id: &str, now: i64) -> (String, Value) {
    let guid = gen_new_note_guid();
    let (content, html, title_field) = plain_fields(title, body);
    let content = json!({
        "filedir": "",
        "delete_flag": 0,
        "fold_id": 0,
        "is_lunar": 0,
        "need_reminded": 0,
        "prefix_uuid": "",
        "unstruct_uuid": "",
        "created": now,
        "data6": "0",
        "data5": plain_data5(None, title),
        "content": content,
        "html_content": html,
        "title": title_field,
        "favorite": 0,
        "has_todo": 0,
        "tag_id": tag_id,
        "first_attach_name": "",
        "has_attachment": 0,
        "modified": now,
        "unstructure": "[]",
        "version": "12",
        "data3": ""
    });
    let note = json!({
        "guid": guid,
        "simpleNote": "",
        "fileList": [],
        "content": content,
    });
    (guid, note)
}

/// Mutate an existing `rspInfo.data` object in place for `/notepad/note/update`.
///
/// Unknown fields are preserved; only text fields, timestamps and the
/// concurrency token are touched.
pub fn apply_draft_to_note_data(data: &mut Value, title: &str, body: &str, now: i64) {
    let Some(root) = data.as_object_mut() else {
        return;
    };
    if !root.get("content").is_some_and(Value::is_object) {
        root.insert("content".to_string(), Value::Object(Map::new()));
    }
    let content = root
        .get_mut("content")
        .and_then(Value::as_object_mut)
        .expect("content object was ensured above");

    let (content_str, html, title_field) = plain_fields(title, body);
    let data5 = plain_data5(content.get("data5"), title);
    content.insert("data5".to_string(), Value::String(data5));
    content.insert("content".to_string(), Value::String(content_str));
    content.insert("html_content".to_string(), Value::String(html));
    content.insert("title".to_string(), Value::String(title_field));
    content.insert("modified".to_string(), Value::from(now));
    content
        .entry("version".to_string())
        .or_insert_with(|| Value::String("12".to_string()));
    content
        .entry("unstructure".to_string())
        .or_insert_with(|| Value::String("[]".to_string()));
    content
        .entry("data3".to_string())
        .or_insert_with(|| Value::String(String::new()));

    root.insert(
        "currentNotePadVersion".to_string(),
        Value::String(gen_version()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_has_expected_shape() {
        let trace = gen_trace("03131");
        let parts: Vec<&str> = trace.split('_').collect();
        assert_eq!(parts.len(), 4, "trace: {trace}");
        assert_eq!(parts[0], "03131");
        assert_eq!(parts[1], "02");
        assert_eq!(parts[2].len(), 10);
        assert_eq!(parts[3].len(), 8);
        assert!(parts[3].chars().all(|ch| ('1'..='9').contains(&ch)));
    }

    #[test]
    fn version_and_new_guid_shape() {
        let version = gen_version();
        let parts: Vec<&str> = version.split('-').collect();
        assert_eq!(parts.len(), 3, "version: {version}");
        assert_eq!(parts[0].len(), 4);
        assert_eq!(parts[2].len(), 5);
        assert!(gen_new_note_guid().starts_with("newNote"));
    }

    #[test]
    fn html_entities_roundtrip() {
        let raw = "a < b & c > d \"quoted\" 'x'";
        let escaped = escape_html(raw);
        assert_eq!(decode_html_entities(&escaped), raw);
        assert_eq!(
            decode_html_entities("&#30465;&#x6570;&nbsp;x&amp;y"),
            "省数 x&y"
        );
    }

    #[test]
    fn parses_classic_lines() {
        let content = json!({
            "content": "Text|第一行<>><><<<Bullet|1完成<>><><<<Bullet|0未完成<>><><<<Text|",
        });
        assert_eq!(parse_body(&content), "第一行\n☑ 完成\n☐ 未完成");
    }

    #[test]
    fn parses_html_notes_and_skips_title_element() {
        let content = json!({
            "data5": "{\"data1\":\"标题\"}",
            "content": "",
            "html_content": "<note><element type=\"Text\"><hw_font size =\"1.0\">标题</hw_font></element><element type=\"Text\">正文 &amp; 更多</element><element type=\"Bullet\">1完成</element></note>"
        });
        assert_eq!(parse_title(&content), "标题");
        assert_eq!(parse_body(&content), "正文 & 更多\n☑ 完成");
    }

    #[test]
    fn parses_data10_rich_content() {
        let content_json = json!([
            {"_content": "第一段\n"},
            {"_content": "第二段"}
        ])
        .to_string();
        let data10 = json!({"contentJson": content_json}).to_string();
        let content = json!({
            "content": "",
            "html_content": "<note></note>",
            "data10": data10
        });
        assert_eq!(parse_body(&content), "第一段\n第二段");
    }

    #[test]
    fn title_falls_back_to_first_line() {
        let content = json!({"title": "标题\n正文"});
        assert_eq!(parse_title(&content), "标题");
    }

    #[test]
    fn new_note_payload_is_plain_and_editable() {
        let now = 1_798_367_689_938_i64;
        let (guid, note) = build_new_note_data("标题", "第一行\n第二行", "tag-1", now);
        assert!(guid.starts_with("newNote"));
        assert_eq!(note["guid"], guid);
        let content = &note["content"];
        assert_eq!(content["tag_id"], "tag-1");
        assert_eq!(content["content"], "Text|第一行<>><><<<Text|第二行");
        assert_eq!(parse_title(content), "标题");
        assert_eq!(parse_body(content), "第一行\n第二行");
        assert!(read_only_reason(&note).is_none());

        let data5: Value = serde_json::from_str(content["data5"].as_str().unwrap()).unwrap();
        assert_eq!(data5["data1"], "标题");
        assert_eq!(data5["data2"], "edit");
    }

    #[test]
    fn update_preserves_unknown_fields() {
        let now = 1_798_367_690_789_i64;
        let mut detail = json!({
            "guid": "note-guid",
            "simpleNote": "",
            "fileList": [],
            "content": {
                "created": 100,
                "favorite": 1,
                "tag_id": "tag-1",
                "data5": "{\"data1\":\"旧标题\",\"data2\":\"auto\",\"data4\":\"2\"}",
                "data3": "",
                "unstructure": "[]",
                "has_todo": 0,
                "has_attachment": 0,
                "content": "Text|旧正文",
                "html_content": "<note></note>",
                "title": "旧标题\n旧正文",
                "modified": 100
            }
        });
        apply_draft_to_note_data(&mut detail, "新标题", "新正文", now);
        let content = &detail["content"];
        assert_eq!(content["favorite"], 1);
        assert_eq!(content["tag_id"], "tag-1");
        assert_eq!(content["created"], 100);
        assert_eq!(content["modified"], now);
        assert_eq!(content["title"], "新标题\n新正文");
        assert_eq!(content["content"], "Text|新正文");
        let data5: Value = serde_json::from_str(content["data5"].as_str().unwrap()).unwrap();
        assert_eq!(data5["data1"], "新标题");
        assert_eq!(data5["data2"], "edit");
        assert_eq!(data5["data4"], "2", "existing editor background is kept");
        assert!(detail["currentNotePadVersion"].as_str().unwrap().len() > 10);
        assert!(read_only_reason(&detail).is_none());
    }

    #[test]
    fn read_only_detection() {
        let audio = json!({"content": {"has_audio": 1}});
        assert!(read_only_reason(&audio).is_some());

        let attachment = json!({"content": {"has_attachment": 0}, "fileList": [{"name": "a"}]});
        assert!(read_only_reason(&attachment).is_some());

        let todo = json!({"content": {"has_todo": 1}});
        assert!(read_only_reason(&todo).is_some());

        let rich =
            json!({"content": {"data10": "{\"contentJson\":\"[{\\\"_content\\\":\\\"x\\\"}]\"}"}});
        assert_eq!(read_only_reason(&rich), Some("富文本笔记仅支持查看"));

        let plain = json!({"content": {"has_todo": 0, "has_attachment": 0, "unstructure": "[]"}});
        assert!(read_only_reason(&plain).is_none());
    }
}
