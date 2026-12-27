use chrono::{Datelike, Local, TimeZone};
use serde::Deserialize;
use serde_json::Value;

use crate::content;
use crate::error::NotesError;

// ---------------------------------------------------------------------------
// Tags / categories
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct RawTagItem {
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub etag: String,
    #[serde(default)]
    pub guid: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct TagRspInfo {
    #[serde(default, rename = "noteList")]
    pub note_list: Vec<RawTagItem>,
    #[serde(default, rename = "backLoglist")]
    pub todo_list: Vec<RawTagItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TagQueryResponse {
    #[serde(rename = "rspInfo")]
    pub rsp_info: TagRspInfo,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct TagData {
    #[serde(default)]
    content: TagContent,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct TagContent {
    #[serde(default)]
    name: String,
    #[serde(default, rename = "type")]
    kind: u32,
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    color: String,
    #[serde(default)]
    user_order: i64,
    #[serde(default)]
    version: String,
    #[serde(default)]
    create_time: i64,
    #[serde(default)]
    last_update_time: i64,
}

#[derive(Debug, Clone)]
pub struct Tag {
    pub guid: String,
    pub etag: String,
    pub name: String,
    pub display_name: String,
    pub uuid: String,
    pub kind: u32,
    pub color: String,
    pub user_order: i64,
    pub version: String,
    pub create_time: i64,
    pub last_update_time: i64,
    pub raw_data: String,
}

impl Tag {
    fn from_raw(raw: RawTagItem) -> Self {
        let parsed: TagData = serde_json::from_str(&raw.data).unwrap_or_default();
        let content = parsed.content;
        let display_name = display_tag_name(&content.name);
        Self {
            guid: raw.guid,
            etag: raw.etag,
            name: content.name,
            display_name,
            uuid: content.uuid,
            kind: content.kind,
            color: content.color,
            user_order: content.user_order,
            version: content.version,
            create_time: content.create_time,
            last_update_time: content.last_update_time,
            raw_data: raw.data,
        }
    }

    /// `type = 0` is the system "untagged" category.
    pub fn is_untagged(&self) -> bool {
        self.kind == 0 || self.name == "sys-def-Untagged"
    }
}

fn display_tag_name(name: &str) -> String {
    match name {
        "sys-def-Untagged" => "未分类".to_string(),
        "sys-def-work" => "工作".to_string(),
        "sys-def-life" => "生活".to_string(),
        "sys-def-personal" => "个人".to_string(),
        "sys-def-travel" => "旅游".to_string(),
        other => other.strip_prefix("sys-def-").unwrap_or(other).to_string(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct TagCatalog {
    pub note_tags: Vec<Tag>,
    pub todo_tags: Vec<Tag>,
}

impl TagCatalog {
    pub(crate) fn from_rsp(info: TagRspInfo) -> Self {
        Self {
            note_tags: info.note_list.into_iter().map(Tag::from_raw).collect(),
            todo_tags: info.todo_list.into_iter().map(Tag::from_raw).collect(),
        }
    }

    /// Note categories shown in the sidebar: system and custom categories
    /// first, untagged handled separately.
    pub fn sidebar_tags(&self) -> Vec<&Tag> {
        let mut tags: Vec<&Tag> = self
            .note_tags
            .iter()
            .filter(|tag| !tag.is_untagged())
            .collect();
        tags.sort_by_key(|tag| {
            (
                if tag.kind == 1 { 0 } else { 1 },
                tag.user_order,
                tag.display_name.clone(),
            )
        });
        tags
    }

    pub fn untagged(&self) -> Option<&Tag> {
        self.note_tags.iter().find(|tag| tag.is_untagged())
    }
}

/// The active sidebar destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CategoryFilter {
    All,
    Favorite,
    Uncategorized,
    Tag { uuid: String, name: String },
}

impl CategoryFilter {
    pub fn title(&self) -> String {
        match self {
            Self::All => "全部笔记".to_string(),
            Self::Favorite => "我的收藏".to_string(),
            Self::Uncategorized => "未分类".to_string(),
            Self::Tag { name, .. } => name.clone(),
        }
    }

    pub fn matches(&self, summary: &NoteSummary) -> bool {
        match self {
            Self::All => true,
            Self::Favorite => summary.favorite,
            Self::Uncategorized => summary.tag_id.trim().is_empty(),
            Self::Tag { uuid, .. } => summary.tag_id == *uuid,
        }
    }

    /// Category uuid used when creating a note in this view.
    pub fn new_note_tag_id(&self) -> &str {
        match self {
            Self::Tag { uuid, .. } => uuid.as_str(),
            _ => "",
        }
    }
}

// ---------------------------------------------------------------------------
// Note summary (list item)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
struct ListNoteData {
    #[serde(default)]
    title: String,
    #[serde(default)]
    tag_id: String,
    #[serde(default)]
    favorite: i64,
    #[serde(default)]
    modified: i64,
    #[serde(default)]
    created: i64,
    #[serde(default)]
    data5: String,
    #[serde(default)]
    data6: String,
    #[serde(default)]
    has_todo: i64,
    #[serde(default)]
    has_attachment: i64,
    #[serde(default)]
    version: String,
    #[serde(default)]
    delete_flag: i64,
}

#[derive(Debug, Clone, Default)]
pub struct NoteSummary {
    /// Raw title stored in `content.data5.data1`, or first line of `title`.
    pub title: String,
    /// Title + body preview as stored in the list's `data.title`.
    pub full_title: String,
    /// Lines after the first line in `data.title`.
    pub preview: String,
    pub tag_id: String,
    pub favorite: bool,
    pub pinned: bool,
    pub modified: i64,
    pub created: i64,
    pub has_todo: bool,
    pub has_attachment: bool,
    pub version: String,
    pub delete_flag: i64,
}

impl NoteSummary {
    fn from_raw_data(raw: &str) -> Self {
        let parsed: ListNoteData = serde_json::from_str(raw).unwrap_or_default();
        let data5_title = serde_json::from_str::<Value>(&parsed.data5)
            .ok()
            .and_then(|value| {
                value
                    .get("data1")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let full_title = parsed.title.trim_end().to_string();
        let mut lines = full_title.lines();
        let first_line = lines.next().unwrap_or_default().trim();
        let title = if data5_title.trim().is_empty() {
            first_line.to_string()
        } else {
            data5_title.trim().to_string()
        };
        let preview = lines
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        Self {
            title,
            full_title,
            preview,
            tag_id: parsed.tag_id,
            favorite: parsed.favorite != 0,
            pinned: parsed.data6.trim() == "1",
            modified: parsed.modified,
            created: parsed.created,
            has_todo: parsed.has_todo == 1,
            has_attachment: parsed.has_attachment == 1,
            version: parsed.version,
            delete_flag: parsed.delete_flag,
        }
    }

    pub fn display_title(&self) -> &str {
        if self.title.trim().is_empty() {
            "无标题"
        } else {
            self.title.trim()
        }
    }

    pub fn modified_text(&self) -> String {
        format_time(self.modified)
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct RawNoteItem {
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub etag: String,
    #[serde(default)]
    pub guid: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub luid: String,
    #[serde(default, rename = "recycleTime")]
    pub recycle_time: i64,
    #[serde(default)]
    pub status: i64,
}

#[derive(Debug, Clone)]
pub struct NoteListItem {
    pub guid: String,
    pub uuid: String,
    pub luid: String,
    pub kind: String,
    pub etag: String,
    pub status: i64,
    pub recycle_time: i64,
    pub summary: NoteSummary,
}

impl NoteListItem {
    pub(crate) fn from_raw(raw: RawNoteItem) -> Self {
        Self {
            guid: raw.guid,
            uuid: raw.uuid,
            luid: raw.luid,
            kind: raw.kind,
            etag: raw.etag,
            status: raw.status,
            recycle_time: raw.recycle_time,
            summary: NoteSummary::from_raw_data(&raw.data),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct SimpleNoteRspInfo {
    #[serde(default, rename = "noteList")]
    pub note_list: Vec<RawNoteItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SimpleNoteResponse {
    #[serde(default, rename = "startCursor")]
    pub start_cursor: Option<String>,
    #[serde(rename = "rspInfo")]
    pub rsp_info: SimpleNoteRspInfo,
}

#[derive(Debug, Clone, Default)]
pub struct NoteListPage {
    pub notes: Vec<NoteListItem>,
    pub start_cursor: String,
}

// ---------------------------------------------------------------------------
// Note detail
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NoteDetailInfo {
    #[serde(default)]
    pub attachments: Vec<Value>,
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub etag: String,
    #[serde(default)]
    pub guid: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub luid: String,
    #[serde(default)]
    pub uuid: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct NoteDetailResponse {
    #[serde(default, rename = "rspInfo")]
    pub rsp_info: Option<NoteDetailInfo>,
}

#[derive(Debug, Clone, Default)]
pub struct NoteView {
    pub title: String,
    pub body: String,
    pub editable: bool,
    pub read_only_reason: Option<String>,
    pub tag_id: String,
    pub favorite: bool,
    pub created: i64,
    pub modified: i64,
    pub version: String,
}

impl NoteView {
    pub fn display_title(&self) -> &str {
        if self.title.trim().is_empty() {
            "无标题"
        } else {
            self.title.trim()
        }
    }

    pub fn modified_text(&self) -> String {
        format_time(self.modified)
    }
}

#[derive(Debug, Clone)]
pub struct NoteDetail {
    pub guid: String,
    pub uuid: String,
    pub luid: String,
    pub kind: String,
    pub etag: String,
    pub attachments: Vec<Value>,
    /// Parsed `rspInfo.data`, kept verbatim so updates preserve unknown fields.
    pub raw_data: Value,
    pub view: NoteView,
}

impl NoteDetail {
    pub(crate) fn from_info(info: NoteDetailInfo) -> Result<Self, NotesError> {
        let raw_data: Value = serde_json::from_str(&info.data)
            .map_err(|err| NotesError::Parse(format!("笔记 data 解析失败：{err}")))?;
        let content = raw_data.get("content").cloned().unwrap_or(Value::Null);
        let reason = content::read_only_reason(&raw_data).map(str::to_string);
        let view = NoteView {
            title: content::parse_title(&content),
            body: content::parse_body(&content),
            editable: reason.is_none(),
            read_only_reason: reason,
            tag_id: content
                .get("tag_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            favorite: content.get("favorite").and_then(Value::as_i64).unwrap_or(0) != 0,
            created: content
                .get("created")
                .and_then(Value::as_i64)
                .unwrap_or_default(),
            modified: content
                .get("modified")
                .and_then(Value::as_i64)
                .unwrap_or_default(),
            version: content
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        };
        Ok(Self {
            guid: info.guid,
            uuid: info.uuid,
            luid: info.luid,
            kind: info.kind,
            etag: info.etag,
            attachments: info.attachments,
            raw_data,
            view,
        })
    }

    pub fn display_title(&self) -> &str {
        self.view.display_title()
    }
}

/// Format a millisecond timestamp in local time.
pub fn format_time(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let Some(dt) = Local.timestamp_millis_opt(ms).single() else {
        return String::new();
    };
    let now = Local::now();
    if dt.date_naive() == now.date_naive() {
        dt.format("%H:%M").to_string()
    } else if dt.year() == now.year() {
        dt.format("%m月%d日 %H:%M").to_string()
    } else {
        dt.format("%Y年%m月%d日").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_names_are_localized_and_sorted() {
        let raw = |name: &str, kind: u32, order: i64, uuid: &str| {
            RawTagItem {
            data: serde_json::json!({
                "content": {"name": name, "type": kind, "uuid": uuid, "user_order": order, "version": "1"}
            })
            .to_string(),
            etag: "1".into(),
            guid: "guid".into(),
        }
        };
        let catalog = TagCatalog::from_rsp(TagRspInfo {
            note_list: vec![
                raw("sys-def-Untagged", 0, 1, "untagged"),
                raw("sys-def-work", 1, 2, "work"),
                raw("通话摘要", 2, 0, "custom"),
                raw("sys-def-life", 1, 3, "life"),
            ],
            todo_list: vec![],
        });
        let tags = catalog.sidebar_tags();
        let names: Vec<&str> = tags.iter().map(|tag| tag.display_name.as_str()).collect();
        assert_eq!(names, vec!["工作", "生活", "通话摘要"]);
        assert_eq!(catalog.untagged().unwrap().display_name, "未分类");
    }

    #[test]
    fn list_item_parses_title_and_preview() {
        let raw = RawNoteItem {
            data: serde_json::json!({
                "title": "标题\n第一行\n第二行",
                "tag_id": "tag-1",
                "favorite": 1,
                "modified": 1_798_367_690_789_i64,
                "data5": "{\"data1\":\"标题\"}",
                "data6": "1",
                "version": "69"
            })
            .to_string(),
            etag: "2".into(),
            guid: "g1".into(),
            kind: "note".into(),
            uuid: "u1".into(),
            luid: "".into(),
            recycle_time: 0,
            status: 2,
        };
        let item = NoteListItem::from_raw(raw);
        assert_eq!(item.summary.display_title(), "标题");
        assert_eq!(item.summary.preview, "第一行 · 第二行");
        assert!(item.summary.favorite);
        assert!(item.summary.pinned);
        assert_eq!(item.etag, "2");
    }

    #[test]
    fn detail_parses_editable_plain_note() {
        let data = serde_json::json!({
            "guid": "g1",
            "simpleNote": "",
            "fileList": [],
            "content": {
                "has_todo": 0,
                "has_attachment": 0,
                "unstructure": "[]",
                "data3": "",
                "data5": "{\"data1\":\"标题\"}",
                "content": "Text|正文",
                "title": "标题\n正文",
                "favorite": 0,
                "created": 100,
                "modified": 200,
                "version": "12"
            }
        });
        let detail = NoteDetail::from_info(NoteDetailInfo {
            data: data.to_string(),
            guid: "g1".into(),
            kind: "note".into(),
            etag: "1".into(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(detail.view.title, "标题");
        assert_eq!(detail.view.body, "正文");
        assert!(detail.view.editable);
        assert!(detail.view.read_only_reason.is_none());
    }

    #[test]
    fn category_filter_matches() {
        let summary = NoteSummary {
            tag_id: "tag-1".into(),
            favorite: true,
            ..Default::default()
        };
        assert!(CategoryFilter::All.matches(&summary));
        assert!(CategoryFilter::Favorite.matches(&summary));
        assert!(!CategoryFilter::Uncategorized.matches(&summary));
        assert!(
            CategoryFilter::Tag {
                uuid: "tag-1".into(),
                name: "工作".into()
            }
            .matches(&summary)
        );
        assert_eq!(
            CategoryFilter::Tag {
                uuid: "tag-1".into(),
                name: "工作".into()
            }
            .new_note_tag_id(),
            "tag-1"
        );
        assert_eq!(CategoryFilter::All.new_note_tag_id(), "");
    }
}
