use std::sync::Arc;

use cloudnotes_core::{
    CategoryFilter, CloudNotesClient, NoteDetail, NoteListItem, NoteListPage, NotesError,
    TagCatalog,
};
use gpui_kit::assets::IconName as CatalogIconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable, WindowExt,
    button::{Button, ButtonVariant, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
    resizable::{ResizableState, h_resizable, resizable_panel},
    scroll::ScrollableElement,
    spinner::Spinner,
    v_flex,
};
use gpui_kit::{
    Anchor, AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, EventEmitter,
    FocusHandle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, SharedString, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};

use crate::settings::{self, LayoutState};
use crate::theme::{ThemePreference, ThemeSettings, theme_switcher};

gpui_kit::actions!(cloudnotes, [NewNote, SaveNote, RefreshNotes]);

/// Split actions are limited to what the sidebar, editor and list need.
pub enum NotesEvent {
    Logout,
    SessionExpired,
}

impl EventEmitter<NotesEvent> for NotesView {}

#[derive(Clone)]
enum ListLoadState {
    Loading,
    Ready,
    Error(String),
}

#[derive(Clone)]
enum DetailState {
    Empty,
    Loading,
    Ready(NoteDetail),
    NewDraft { tag_id: String },
    Error { message: String },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusKind {
    Success,
    Error,
}

#[derive(Clone)]
struct Status {
    kind: StatusKind,
    text: SharedString,
}

impl Status {
    fn saved() -> Self {
        Self {
            kind: StatusKind::Success,
            text: "已保存".into(),
        }
    }

    fn error(text: impl Into<SharedString>) -> Self {
        Self {
            kind: StatusKind::Error,
            text: text.into(),
        }
    }
}

#[derive(Clone)]
enum PendingAction {
    SelectNote { guid: String, kind: String },
    NewNote,
    ChangeCategory(CategoryFilter),
    Refresh,
}

pub struct NotesView {
    client: Arc<CloudNotesClient>,
    window_handle: AnyWindowHandle,
    focus_handle: FocusHandle,
    catalog: TagCatalog,
    notes: Vec<NoteListItem>,
    list_state: ListLoadState,
    list_seq: u64,
    selected_category: CategoryFilter,
    search_input: Entity<InputState>,
    search_text: String,
    selected_guid: Option<String>,
    detail: DetailState,
    detail_seq: u64,
    title_input: Entity<InputState>,
    body_input: Entity<TextareaState>,
    dirty: bool,
    saving: bool,
    deleting: bool,
    status: Option<Status>,
    theme_settings: Entity<ThemeSettings>,
    panes_state: Entity<ResizableState>,
    initial_layout: LayoutState,
    sidebar_collapsed: bool,
    _subscriptions: Vec<Subscription>,
}

impl NotesView {
    pub fn new(
        client: Arc<CloudNotesClient>,
        theme_settings: Entity<ThemeSettings>,
        panes_state: Entity<ResizableState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_layout = settings::load().layout.unwrap_or_default().clamped();
        let sidebar_collapsed = initial_layout.sidebar_collapsed;
        let window_handle = window.window_handle();
        let focus_handle = cx.focus_handle();
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索笔记"));
        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder("标题"));
        let body_input = cx.new(|cx| TextareaState::new(window, cx).placeholder("开始输入正文…"));

        let search_sub = cx.subscribe_in(
            &search_input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.search_text = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let title_sub = cx.subscribe_in(
            &title_input,
            window,
            |this, _state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_editor_changed(cx);
                }
            },
        );
        let body_sub = cx.subscribe_in(
            &body_input,
            window,
            |this, _state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_editor_changed(cx);
                }
            },
        );

        Self {
            client,
            window_handle,
            focus_handle,
            catalog: TagCatalog::default(),
            notes: Vec::new(),
            list_state: ListLoadState::Loading,
            list_seq: 0,
            selected_category: CategoryFilter::All,
            search_input,
            search_text: String::new(),
            selected_guid: None,
            detail: DetailState::Empty,
            detail_seq: 0,
            title_input,
            body_input,
            dirty: false,
            saving: false,
            deleting: false,
            status: None,
            theme_settings,
            panes_state,
            initial_layout,
            sidebar_collapsed,
            _subscriptions: vec![search_sub, title_sub, body_sub],
        }
    }

    /// Focus the workspace and start the initial load. Called once after the
    /// entity has been created.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.load_all(cx);
    }

    fn spawn_task<T, F, H>(
        client: Arc<CloudNotesClient>,
        window_handle: AnyWindowHandle,
        cx: &mut Context<Self>,
        work: F,
        on_done: H,
    ) where
        T: Send + 'static,
        F: FnOnce(Arc<CloudNotesClient>) -> T + Send + 'static,
        H: FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    {
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { work(client) }).await;
            cx.update_window(window_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    on_done(this, result, window, cx);
                    cx.notify();
                });
            })
            .ok();
        })
        .detach();
    }

    fn on_editor_changed(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.detail,
            DetailState::Ready(_) | DetailState::NewDraft { .. }
        ) {
            self.dirty = true;
            if matches!(
                self.status,
                Some(Status {
                    kind: StatusKind::Success,
                    ..
                })
            ) {
                self.status = None;
            }
            cx.notify();
        }
    }

    fn is_editable(&self) -> bool {
        match &self.detail {
            DetailState::NewDraft { .. } => true,
            DetailState::Ready(detail) => detail.view.editable,
            _ => false,
        }
    }

    fn current_display_title(&self, cx: &App) -> String {
        let value = self.title_input.read(cx).value().trim().to_string();
        if value.is_empty() {
            "未命名笔记".to_string()
        } else {
            value
        }
    }

    /// Pinned notes first, then newest modified first; equal timestamps keep
    /// the server order.
    fn set_notes(&mut self, mut notes: Vec<NoteListItem>) {
        notes.sort_by(|a, b| {
            b.summary
                .pinned
                .cmp(&a.summary.pinned)
                .then_with(|| b.summary.modified.cmp(&a.summary.modified))
        });
        self.notes = notes;
    }

    fn count_matching(&self, filter: &CategoryFilter) -> usize {
        self.notes
            .iter()
            .filter(|item| filter.matches(&item.summary))
            .count()
    }

    fn filtered_indices(&self) -> Vec<usize> {
        let query = self.search_text.trim().to_lowercase();
        self.notes
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                self.selected_category.matches(&item.summary)
                    && (query.is_empty() || item.summary.full_title.to_lowercase().contains(&query))
            })
            .map(|(ix, _)| ix)
            .collect()
    }

    fn category_name_for_tag(&self, tag_id: &str) -> String {
        if tag_id.trim().is_empty() {
            return "未分类".to_string();
        }
        self.catalog
            .note_tags
            .iter()
            .find(|tag| tag.uuid == tag_id)
            .map(|tag| tag.display_name.clone())
            .unwrap_or_else(|| "分类".to_string())
    }

    fn show_auth_error_or(&mut self, error: &NotesError, cx: &mut Context<Self>) -> bool {
        if error.is_auth_error() {
            cx.emit(NotesEvent::SessionExpired);
            true
        } else {
            false
        }
    }

    // ------------------------------------------------------------------
    // Loading
    // ------------------------------------------------------------------

    fn load_all(&mut self, cx: &mut Context<Self>) {
        self.list_state = ListLoadState::Loading;
        self.list_seq += 1;
        let seq = self.list_seq;
        cx.notify();

        let client = self.client.clone();
        let window_handle = self.window_handle;
        Self::spawn_task(
            client,
            window_handle,
            cx,
            |client| -> Result<(TagCatalog, NoteListPage), NotesError> {
                let tags = client.query_tags()?;
                let page = client.query_all_notes()?;
                Ok((tags, page))
            },
            move |this, result, window, cx| {
                if this.list_seq != seq {
                    return;
                }
                match result {
                    Ok((tags, page)) => {
                        this.catalog = tags;
                        this.set_notes(page.notes);
                        this.list_state = ListLoadState::Ready;
                        let current = this.selected_guid.clone();
                        if let Some(guid) = current {
                            let item = this.notes.iter().find(|item| item.guid == guid).cloned();
                            if let Some(item) = item {
                                if !matches!(this.detail, DetailState::NewDraft { .. }) {
                                    this.start_load_note(item.guid, item.kind, window, cx);
                                }
                            } else {
                                this.select_first_visible(window, cx);
                            }
                        } else if !matches!(this.detail, DetailState::NewDraft { .. }) {
                            this.select_first_visible(window, cx);
                        }
                    }
                    Err(error) => this.finish_list_error(error, cx),
                }
            },
        );
    }

    fn finish_list_error(&mut self, error: NotesError, cx: &mut Context<Self>) {
        if self.show_auth_error_or(&error, cx) {
            return;
        }
        if self.notes.is_empty() {
            self.list_state = ListLoadState::Error(error.to_string());
        } else {
            self.list_state = ListLoadState::Ready;
            self.status = Some(Status::error(format!("刷新失败：{error}")));
        }
    }

    fn select_first_visible(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self
            .filtered_indices()
            .first()
            .copied()
            .and_then(|ix| self.notes.get(ix))
            .map(|item| (item.guid.clone(), item.kind.clone()));
        if let Some((guid, kind)) = target {
            self.start_load_note(guid, kind, window, cx);
        } else {
            self.clear_detail(window, cx);
        }
    }

    fn clear_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.detail_seq += 1;
        self.selected_guid = None;
        self.detail = DetailState::Empty;
        self.dirty = false;
        self.saving = false;
        self.deleting = false;
        self.status = None;
        self.title_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.body_input
            .update(cx, |state, cx| state.set_value("", window, cx));
    }

    fn start_load_note(
        &mut self,
        guid: String,
        kind: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.detail_seq += 1;
        let seq = self.detail_seq;
        self.selected_guid = Some(guid.clone());
        self.detail = DetailState::Loading;
        self.dirty = false;
        self.saving = false;
        self.deleting = false;
        self.status = None;
        cx.notify();

        let client = self.client.clone();
        let window_handle = self.window_handle;
        Self::spawn_task(
            client,
            window_handle,
            cx,
            move |client| client.query_note(&guid, &kind),
            move |this, result, window, cx| {
                if this.detail_seq != seq {
                    return;
                }
                match result {
                    Ok(detail) => {
                        this.ensure_category_visible_for(&detail.guid);
                        this.apply_detail(detail, window, cx);
                        this.status = None;
                    }
                    Err(error) => this.finish_detail_error(error, cx),
                }
            },
        );
    }

    fn finish_detail_error(&mut self, error: NotesError, cx: &mut Context<Self>) {
        if self.show_auth_error_or(&error, cx) {
            return;
        }
        self.detail = DetailState::Error {
            message: error.to_string(),
        };
        self.dirty = false;
        self.status = None;
    }

    fn apply_detail(&mut self, detail: NoteDetail, window: &mut Window, cx: &mut Context<Self>) {
        let title = detail.view.title.clone();
        let body = detail.view.body.clone();
        // set_value resets the caret/selection to 0..0 and clears undo history.
        // After a save the text coming back from the server already matches the
        // editors, so only overwrite an editor when its text really changed.
        let current_title = self.title_input.read(cx).value().to_string();
        if editor_text_changed(&current_title, &title) {
            self.title_input
                .update(cx, |state, cx| state.set_value(title, window, cx));
        }
        let current_body = self.body_input.read(cx).value().to_string();
        if editor_text_changed(&current_body, &body) {
            self.body_input
                .update(cx, |state, cx| state.set_value(body, window, cx));
        }
        self.selected_guid = Some(detail.guid.clone());
        self.detail = DetailState::Ready(detail);
        self.dirty = false;
        self.saving = false;
        self.deleting = false;
    }

    fn ensure_category_visible_for(&mut self, guid: &str) {
        if let Some(item) = self.notes.iter().find(|item| item.guid == guid) {
            if !self.selected_category.matches(&item.summary) {
                self.selected_category = CategoryFilter::All;
            }
        }
    }

    // ------------------------------------------------------------------
    // Selection
    // ------------------------------------------------------------------

    fn select_note(
        &mut self,
        guid: String,
        kind: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_guid.as_deref() == Some(guid.as_str())
            && matches!(self.detail, DetailState::Ready(_) | DetailState::Loading)
        {
            return;
        }
        if self.dirty {
            self.confirm_discard(PendingAction::SelectNote { guid, kind }, window, cx);
            return;
        }
        self.start_load_note(guid, kind, window, cx);
    }

    fn select_category(
        &mut self,
        filter: CategoryFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_category == filter {
            return;
        }
        let current_visible = self
            .selected_guid
            .as_ref()
            .and_then(|guid| self.notes.iter().find(|item| &item.guid == guid))
            .is_some_and(|item| filter.matches(&item.summary));
        if self.dirty && !current_visible {
            self.confirm_discard(PendingAction::ChangeCategory(filter), window, cx);
            return;
        }
        self.apply_category(filter, window, cx);
    }

    fn apply_category(
        &mut self,
        filter: CategoryFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_category = filter;
        let is_draft = matches!(self.detail, DetailState::NewDraft { .. });
        let selected_visible = self
            .selected_guid
            .as_ref()
            .and_then(|guid| self.notes.iter().find(|item| &item.guid == guid))
            .is_some_and(|item| self.selected_category.matches(&item.summary));
        if !selected_visible && !is_draft {
            match self.filtered_indices().first().copied() {
                Some(ix) => {
                    let (guid, kind) = {
                        let item = &self.notes[ix];
                        (item.guid.clone(), item.kind.clone())
                    };
                    self.start_load_note(guid, kind, window, cx);
                }
                None => self.clear_detail(window, cx),
            }
        }
        cx.notify();
    }

    fn retry_detail_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(guid) = self.selected_guid.clone() {
            if let Some(item) = self.notes.iter().find(|item| item.guid == guid).cloned() {
                self.start_load_note(item.guid, item.kind, window, cx);
                return;
            }
        }
        self.select_first_visible(window, cx);
    }

    // ------------------------------------------------------------------
    // New / save / delete
    // ------------------------------------------------------------------

    fn new_note_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty {
            self.confirm_discard(PendingAction::NewNote, window, cx);
            return;
        }
        self.start_new_note(window, cx);
    }

    fn start_new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.selected_category, CategoryFilter::Favorite) {
            self.selected_category = CategoryFilter::All;
        }
        if !self.search_text.trim().is_empty() {
            self.search_text.clear();
            self.search_input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        let tag_id = self.selected_category.new_note_tag_id().to_string();
        self.detail_seq += 1;
        self.selected_guid = None;
        self.detail = DetailState::NewDraft { tag_id };
        self.dirty = false;
        self.saving = false;
        self.deleting = false;
        self.status = None;
        self.title_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.body_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.title_input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    fn save_clicked(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.deleting || !self.is_editable() {
            return;
        }
        let title = self.title_input.read(cx).value().trim().to_string();
        let body = self.body_input.read(cx).value().to_string();
        let is_new = matches!(self.detail, DetailState::NewDraft { .. });
        if is_new && title.is_empty() && body.trim().is_empty() {
            self.status = Some(Status::error("请输入标题或正文"));
            cx.notify();
            return;
        }
        if !is_new && !self.dirty {
            return;
        }
        self.saving = true;
        self.status = None;
        cx.notify();

        let client = self.client.clone();
        let window_handle = self.window_handle;
        match self.detail.clone() {
            DetailState::NewDraft { tag_id } => {
                let body_for_task = body.clone();
                Self::spawn_task(
                    client,
                    window_handle,
                    cx,
                    move |client| -> Result<(NoteListPage, NoteDetail), NotesError> {
                        let info = client.create_note(&title, &body_for_task, &tag_id)?;
                        let page = client.query_all_notes()?;
                        let kind = if info.kind.is_empty() {
                            "note".to_string()
                        } else {
                            info.kind
                        };
                        let detail = client.query_note(&info.guid, &kind)?;
                        Ok((page, detail))
                    },
                    move |this, result, window, cx| match result {
                        Ok((page, detail)) => {
                            this.set_notes(page.notes);
                            this.list_state = ListLoadState::Ready;
                            this.ensure_category_visible_for(&detail.guid);
                            this.apply_detail(detail, window, cx);
                            this.status = Some(Status::saved());
                        }
                        Err(error) => this.finish_save_error(error, cx),
                    },
                );
            }
            DetailState::Ready(detail) => {
                let detail_for_task = detail.clone();
                let body_for_task = body.clone();
                Self::spawn_task(
                    client,
                    window_handle,
                    cx,
                    move |client| -> Result<(NoteListPage, NoteDetail), NotesError> {
                        client.update_note(&detail_for_task, &title, &body_for_task)?;
                        let page = client.query_all_notes()?;
                        let detail =
                            client.query_note(&detail_for_task.guid, &detail_for_task.kind)?;
                        Ok((page, detail))
                    },
                    move |this, result, window, cx| match result {
                        Ok((page, detail)) => {
                            this.set_notes(page.notes);
                            this.list_state = ListLoadState::Ready;
                            this.ensure_category_visible_for(&detail.guid);
                            this.apply_detail(detail, window, cx);
                            this.status = Some(Status::saved());
                        }
                        Err(error) => this.finish_save_error(error, cx),
                    },
                );
            }
            _ => {
                self.saving = false;
            }
        }
    }

    fn finish_save_error(&mut self, error: NotesError, cx: &mut Context<Self>) {
        self.saving = false;
        if self.show_auth_error_or(&error, cx) {
            return;
        }
        self.status = Some(Status::error(format!("保存失败：{error}")));
    }

    fn delete_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.deleting {
            return;
        }
        let DetailState::Ready(detail) = self.detail.clone() else {
            return;
        };
        let Some(item) = self
            .notes
            .iter()
            .find(|item| item.guid == detail.guid)
            .cloned()
        else {
            self.status = Some(Status::error("列表中没有这条笔记，请刷新后重试"));
            cx.notify();
            return;
        };
        let title = detail.display_title().to_string();
        let entity = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            let item = item.clone();
            alert
                .title(format!("删除“{title}”？"))
                .description("删除后无法恢复。")
                .confirm()
                .ok_text("删除")
                .cancel_text("取消")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _window, cx| {
                    let item = item.clone();
                    let _ = entity.update(cx, |this, cx| {
                        this.start_delete(item, cx);
                        cx.notify();
                    });
                    true
                })
        });
    }

    fn start_delete(&mut self, item: NoteListItem, cx: &mut Context<Self>) {
        self.deleting = true;
        self.status = None;
        cx.notify();

        let client = self.client.clone();
        let window_handle = self.window_handle;
        Self::spawn_task(
            client,
            window_handle,
            cx,
            move |client| -> Result<NoteListPage, NotesError> {
                client.delete_note_permanently(&item)?;
                client.query_all_notes()
            },
            move |this, result, window, cx| {
                this.deleting = false;
                match result {
                    Ok(page) => {
                        this.set_notes(page.notes);
                        this.list_state = ListLoadState::Ready;
                        this.selected_guid = None;
                        this.detail = DetailState::Empty;
                        this.dirty = false;
                        this.saving = false;
                        this.status = None;
                        this.title_input
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        this.body_input
                            .update(cx, |state, cx| state.set_value("", window, cx));
                        this.select_first_visible(window, cx);
                    }
                    Err(error) => {
                        if !this.show_auth_error_or(&error, cx) {
                            this.status = Some(Status::error(format!("删除失败：{error}")));
                        }
                    }
                }
            },
        );
    }

    fn on_new_note_action(&mut self, _: &NewNote, window: &mut Window, cx: &mut Context<Self>) {
        self.new_note_clicked(window, cx);
    }

    fn on_save_action(&mut self, _: &SaveNote, window: &mut Window, cx: &mut Context<Self>) {
        self.save_clicked(window, cx);
    }

    fn on_refresh_action(&mut self, _: &RefreshNotes, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_clicked(window, cx);
    }

    fn refresh_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.list_state, ListLoadState::Loading) {
            return;
        }
        if self.dirty {
            self.confirm_discard(PendingAction::Refresh, window, cx);
            return;
        }
        self.load_all(cx);
    }

    // ------------------------------------------------------------------
    // Discard confirmation
    // ------------------------------------------------------------------

    fn confirm_discard(
        &mut self,
        action: PendingAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self.current_display_title(cx);
        let entity = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            let action = action.clone();
            alert
                .title(format!("放弃对“{title}”的更改？"))
                .description("未保存的修改将丢失。")
                .confirm()
                .ok_text("放弃更改")
                .cancel_text("继续编辑")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let action = action.clone();
                    let _ = entity.update(cx, |this, cx| {
                        this.perform_pending(action, window, cx);
                        cx.notify();
                    });
                    true
                })
        });
    }

    fn perform_pending(
        &mut self,
        action: PendingAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PendingAction::SelectNote { guid, kind } => {
                self.start_load_note(guid, kind, window, cx);
            }
            PendingAction::NewNote => self.start_new_note(window, cx),
            PendingAction::ChangeCategory(filter) => self.apply_category(filter, window, cx),
            PendingAction::Refresh => {
                self.dirty = false;
                self.load_all(cx);
            }
        }
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected_category.clone();
        let rows = {
            let mut rows: Vec<AnyElement> = Vec::new();
            rows.push(
                self.sidebar_row(
                    "sidebar-all",
                    CategoryFilter::All,
                    CatalogIconName::List,
                    "全部笔记".to_string(),
                    self.notes.len(),
                    selected == CategoryFilter::All,
                    cx,
                )
                .into_any_element(),
            );
            let favorite = CategoryFilter::Favorite;
            rows.push(
                self.sidebar_row(
                    "sidebar-favorite",
                    favorite.clone(),
                    CatalogIconName::Star,
                    "我的收藏".to_string(),
                    self.count_matching(&favorite),
                    selected == favorite,
                    cx,
                )
                .into_any_element(),
            );
            rows.push(
                div()
                    .mt_3()
                    .mb_1()
                    .px_3()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("分类")
                    .into_any_element(),
            );

            let tag_rows: Vec<(String, String, String, usize)> = self
                .catalog
                .sidebar_tags()
                .into_iter()
                .map(|tag| {
                    let filter = CategoryFilter::Tag {
                        uuid: tag.uuid.clone(),
                        name: tag.display_name.clone(),
                    };
                    let count = self.count_matching(&filter);
                    (
                        tag.guid.clone(),
                        tag.display_name.clone(),
                        tag.uuid.clone(),
                        count,
                    )
                })
                .collect();
            for (guid, name, uuid, count) in tag_rows {
                let filter = CategoryFilter::Tag {
                    uuid: uuid.clone(),
                    name,
                };
                let is_selected = matches!(
                    &selected,
                    CategoryFilter::Tag { uuid: selected_uuid, .. } if selected_uuid == &uuid
                );
                let label = self.category_name_for_tag(&uuid);
                let icon = category_icon(&label);
                rows.push(
                    self.sidebar_row(
                        format!("sidebar-tag:{guid}"),
                        filter,
                        icon,
                        label,
                        count,
                        is_selected,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            let uncategorized = CategoryFilter::Uncategorized;
            rows.push(
                self.sidebar_row(
                    "sidebar-uncategorized",
                    uncategorized.clone(),
                    CatalogIconName::Inbox,
                    "未分类".to_string(),
                    self.count_matching(&uncategorized),
                    selected == uncategorized,
                    cx,
                )
                .into_any_element(),
            );
            rows
        };

        v_flex()
            .size_full()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .child(
                h_flex()
                    .flex_none()
                    .items_start()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .pt_5()
                    .pb_3()
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("云空间备忘录"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{} 条笔记", self.notes.len())),
                            ),
                    )
                    .child(
                        Button::new("collapse-sidebar")
                            .ghost()
                            .small()
                            .icon(IconName::PanelLeftClose)
                            .tooltip("收起侧栏")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.set_sidebar_collapsed(true, cx)),
                            ),
                    ),
            )
            .child(
                div().flex_1().min_h_0().w_full().child(
                    v_flex()
                        .id("sidebar-scroll")
                        .size_full()
                        .overflow_y_scrollbar()
                        .gap_1()
                        .px_2()
                        .pb_2()
                        .children(rows),
                ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .p_3()
                    .border_t_1()
                    .border_color(cx.theme().sidebar_border)
                    .child(theme_switcher(
                        "sidebar-theme",
                        &self.theme_settings,
                        Anchor::BottomLeft,
                        cx,
                    ))
                    .child(
                        Button::new("logout")
                            .ghost()
                            .small()
                            .label("退出登录")
                            .on_click(cx.listener(|_this, _, _, cx| cx.emit(NotesEvent::Logout))),
                    ),
            )
            .into_any_element()
    }

    fn set_sidebar_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.sidebar_collapsed == collapsed {
            return;
        }
        self.sidebar_collapsed = collapsed;
        if let Err(error) = settings::set_sidebar_collapsed(collapsed) {
            eprintln!("保存侧栏状态失败：{error}");
        }
        cx.notify();
    }

    fn rail_filter_button(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        filter: CategoryFilter,
        count: usize,
        icon: CatalogIconName,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let tooltip = format!("{}（{}）", filter.title(), count);
        let filter_for_click = filter;
        Button::new(id)
            .ghost()
            .large()
            .selected(selected)
            .when(selected, |this| {
                this.bg(cx.theme().list_active)
                    .text_color(cx.theme().foreground)
            })
            .icon(icon)
            .tooltip(tooltip.clone())
            .accessibility_label(tooltip)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_category(filter_for_click.clone(), window, cx);
            }))
    }

    fn rail_category_items(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let selected = &self.selected_category;
        let mut items: Vec<AnyElement> = Vec::new();

        let all = CategoryFilter::All;
        items.push(
            self.rail_filter_button(
                "rail-all",
                all.clone(),
                self.notes.len(),
                CatalogIconName::List,
                selected == &all,
                cx,
            )
            .into_any_element(),
        );
        let favorite = CategoryFilter::Favorite;
        items.push(
            self.rail_filter_button(
                "rail-favorite",
                favorite.clone(),
                self.count_matching(&favorite),
                CatalogIconName::Star,
                selected == &favorite,
                cx,
            )
            .into_any_element(),
        );
        items.push(
            div()
                .my_1()
                .w_6()
                .h(px(1.))
                .bg(cx.theme().sidebar_border)
                .into_any_element(),
        );

        let tag_rows: Vec<(String, CategoryFilter, usize, CatalogIconName)> = self
            .catalog
            .sidebar_tags()
            .into_iter()
            .map(|tag| {
                let filter = CategoryFilter::Tag {
                    uuid: tag.uuid.clone(),
                    name: tag.display_name.clone(),
                };
                let count = self.count_matching(&filter);
                let name = self.category_name_for_tag(&tag.uuid);
                (tag.guid.clone(), filter, count, category_icon(&name))
            })
            .collect();
        for (guid, filter, count, icon) in tag_rows {
            let is_selected = match (selected, &filter) {
                (
                    CategoryFilter::Tag {
                        uuid: selected_uuid,
                        ..
                    },
                    CategoryFilter::Tag { uuid, .. },
                ) => selected_uuid == uuid,
                _ => false,
            };
            items.push(
                self.rail_filter_button(
                    format!("rail-tag:{guid}"),
                    filter,
                    count,
                    icon,
                    is_selected,
                    cx,
                )
                .into_any_element(),
            );
        }

        let uncategorized = CategoryFilter::Uncategorized;
        items.push(
            self.rail_filter_button(
                "rail-uncategorized",
                uncategorized.clone(),
                self.count_matching(&uncategorized),
                CatalogIconName::Inbox,
                selected == &uncategorized,
                cx,
            )
            .into_any_element(),
        );
        items
    }

    /// Slim activity rail shown at the far left while the category sidebar is collapsed.
    fn render_sidebar_rail(&self, rem: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let current_theme = self.theme_settings.read(cx).preference();
        let theme_settings = self.theme_settings.clone();
        let category_items = self.rail_category_items(cx);
        v_flex()
            .flex_none()
            .w(rem * 3.0)
            .h_full()
            .items_center()
            .py_3()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .child(
                Button::new("expand-sidebar")
                    .ghost()
                    .large()
                    .icon(IconName::PanelLeft)
                    .tooltip("展开侧栏")
                    .on_click(cx.listener(|this, _, _, cx| this.set_sidebar_collapsed(false, cx))),
            )
            .child(
                v_flex()
                    .id("rail-categories")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .py_2()
                    .overflow_y_scrollbar()
                    .children(category_items),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("rail-theme")
                            .ghost()
                            .large()
                            .icon(current_theme.icon())
                            .tooltip("切换外观")
                            .dropdown_menu_with_anchor(
                                Anchor::BottomLeft,
                                move |menu, _window, cx| {
                                    let current = theme_settings.read(cx).preference();
                                    let mut menu = menu;
                                    for preference in ThemePreference::ALL {
                                        let settings = theme_settings.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(preference.label())
                                                .checked(preference == current)
                                                .on_click(move |_, window, cx| {
                                                    settings.update(cx, |settings, cx| {
                                                        settings.set(preference, window, cx)
                                                    });
                                                }),
                                        );
                                    }
                                    menu
                                },
                            ),
                    )
                    .child(
                        Button::new("rail-logout")
                            .ghost()
                            .large()
                            .icon(CatalogIconName::LogOut)
                            .tooltip("退出登录")
                            .on_click(cx.listener(|_this, _, _, cx| cx.emit(NotesEvent::Logout))),
                    ),
            )
            .into_any_element()
    }

    fn sidebar_row(
        &self,
        id: impl Into<gpui_kit::ElementId>,
        filter: CategoryFilter,
        icon: CatalogIconName,
        label: String,
        count: usize,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let text_color = if selected {
            cx.theme().foreground.opacity(0.7)
        } else {
            cx.theme().muted_foreground
        };
        let radius = cx.theme().radius;
        let filter_for_click = filter.clone();
        Button::new(id)
            .ghost()
            .selected(selected)
            .when(selected, |this| {
                this.bg(cx.theme().list_active)
                    .text_color(cx.theme().foreground)
            })
            .accessibility_label(format!("{label}，{count} 条笔记"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_category(filter_for_click.clone(), window, cx);
            }))
            .w_full()
            .h_auto()
            .px_3()
            .py_2()
            .justify_start()
            .items_center()
            .rounded(radius)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(icon).small().flex_none().text_color(text_color))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .child(label),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(text_color)
                            .child(count.to_string()),
                    ),
            )
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let filtered = self.filtered_indices();
        let title = self.selected_category.title();
        let search_active = !self.search_text.trim().is_empty();
        let loading = matches!(self.list_state, ListLoadState::Loading);

        let body: AnyElement = match &self.list_state {
            ListLoadState::Loading if self.notes.is_empty() => loading_state("正在同步笔记…", cx),
            ListLoadState::Error(message) => {
                let retry = Button::new("retry-list")
                    .outline()
                    .small()
                    .label("重试")
                    .on_click(cx.listener(|this, _, _window, cx| this.load_all(cx)));
                error_state("加载笔记失败", message.clone(), Some(retry), cx)
            }
            _ if filtered.is_empty() => {
                if search_active {
                    empty_state(
                        IconName::Search,
                        "没有匹配的笔记",
                        format!("未找到包含“{}”的笔记", self.search_text.trim()),
                        None,
                        cx,
                    )
                } else {
                    let new_button = Button::new("empty-new-note")
                        .outline()
                        .small()
                        .label("新建笔记")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.new_note_clicked(window, cx)),
                        );
                    empty_state(
                        IconName::FileText,
                        "这个分类还没有笔记",
                        "新建一条笔记，它会立即同步到云空间。",
                        Some(new_button),
                        cx,
                    )
                }
            }
            _ => {
                let rows: Vec<AnyElement> = filtered
                    .iter()
                    .filter_map(|ix| self.notes.get(*ix))
                    .map(|item| self.render_note_row(item, cx).into_any_element())
                    .collect();
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_flex()
                            .id("notes-scroll")
                            .size_full()
                            .overflow_y_scrollbar()
                            .gap_1()
                            .p_2()
                            .children(rows),
                    )
                    .into_any_element()
            }
        };

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                v_flex()
                    .flex_none()
                    .px_4()
                    .pt_4()
                    .pb_3()
                    .gap_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!("{} 条", filtered.len())),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_none()
                                    .gap_2()
                                    .child(
                                        Button::new("refresh")
                                            .ghost()
                                            .small()
                                            .icon(IconName::RefreshCw)
                                            .loading(loading)
                                            .tooltip("刷新笔记")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.refresh_clicked(window, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("new-note")
                                            .outline()
                                            .small()
                                            .icon(IconName::Plus)
                                            .label("新建")
                                            .disabled(loading)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.new_note_clicked(window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        Input::new(&self.search_input)
                            .small()
                            .cleanable(true)
                            .prefix(
                                Icon::new(IconName::Search)
                                    .small()
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    ),
            )
            .child(body)
            .into_any_element()
    }

    fn render_note_row(&self, item: &NoteListItem, cx: &mut Context<Self>) -> Button {
        let selected = self.selected_guid.as_deref() == Some(item.guid.as_str());
        let title = item.summary.display_title().to_string();
        let preview = item.summary.preview.clone();
        let modified = item.summary.modified_text();
        let favorite = item.summary.favorite;
        let guid = item.guid.clone();
        let kind = item.kind.clone();

        let secondary = if selected {
            cx.theme().foreground.opacity(0.65)
        } else {
            cx.theme().muted_foreground
        };
        let star_color = cx.theme().warning;
        let label = if preview.is_empty() {
            title.clone()
        } else {
            format!("{}，{}", title, preview)
        };
        let radius = cx.theme().radius;

        Button::new(format!("note-row:{}", item.guid))
            .ghost()
            .selected(selected)
            .when(selected, |this| {
                this.bg(cx.theme().list_active)
                    .text_color(cx.theme().foreground)
            })
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_note(guid.clone(), kind.clone(), window, cx);
            }))
            .w_full()
            .h_auto()
            .px_3()
            .py_2()
            .justify_start()
            .items_start()
            .rounded(radius)
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .when(favorite, |this| {
                                this.child(
                                    Icon::new(IconName::StarFill)
                                        .small()
                                        .flex_none()
                                        .text_color(star_color),
                                )
                            }),
                    )
                    .when(!preview.is_empty(), |this| {
                        this.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(secondary)
                                .child(preview),
                        )
                    })
                    .child(div().text_xs().text_color(secondary).child(modified)),
            )
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.detail {
            DetailState::Empty => {
                let new_button = Button::new("detail-empty-new")
                    .outline()
                    .label("新建笔记")
                    .icon(IconName::Plus)
                    .on_click(cx.listener(|this, _, window, cx| this.new_note_clicked(window, cx)));
                empty_state(
                    IconName::FileText,
                    "选择一条笔记",
                    "从左侧列表选择笔记，或新建一条笔记开始记录。",
                    Some(new_button),
                    cx,
                )
            }
            DetailState::Loading => loading_state("正在加载笔记…", cx),
            DetailState::Error { message } => {
                let retry = Button::new("retry-detail")
                    .outline()
                    .small()
                    .label("重试")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.retry_detail_clicked(window, cx)),
                    );
                error_state("无法打开这条笔记", message.clone(), Some(retry), cx)
            }
            DetailState::Ready(_) | DetailState::NewDraft { .. } => self.render_editor(cx),
        }
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let editable = self.is_editable();
        let is_new = matches!(self.detail, DetailState::NewDraft { .. });
        let is_ready = matches!(self.detail, DetailState::Ready(_));
        let busy = self.saving || self.deleting;

        let (meta_text, read_only_reason) = match &self.detail {
            DetailState::Ready(detail) => {
                let category = self.category_name_for_tag(&detail.view.tag_id);
                let modified = detail.view.modified_text();
                let meta = if modified.is_empty() {
                    category
                } else {
                    format!("{category} · 上次修改 {modified}")
                };
                (meta, detail.view.read_only_reason.clone())
            }
            DetailState::NewDraft { .. } => {
                let category = match &self.detail {
                    DetailState::NewDraft { tag_id } if !tag_id.is_empty() => {
                        self.category_name_for_tag(tag_id)
                    }
                    _ => "未分类".to_string(),
                };
                (format!("新建笔记 · {category}"), None)
            }
            _ => (String::new(), None),
        };

        let title_value = self.title_input.read(cx).value();
        let body_value = self.body_input.read(cx).value();
        let has_content = !title_value.trim().is_empty() || !body_value.trim().is_empty();
        let can_save = editable && !busy && (is_new || self.dirty) && (has_content || !is_new);

        // One status slot next to the action buttons: explicit status (saved,
        // errors) first, otherwise the unsaved hint when the editor is dirty.
        let status_view: Option<AnyElement> = if let Some(status) = &self.status {
            let color = match status.kind {
                StatusKind::Success => cx.theme().success,
                StatusKind::Error => cx.theme().danger,
            };
            Some(
                div()
                    .text_xs()
                    .text_color(color)
                    .child(status.text.clone())
                    .into_any_element(),
            )
        } else if self.dirty {
            Some(
                div()
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child("未保存的更改")
                    .into_any_element(),
            )
        } else {
            None
        };

        let header = h_flex()
            .flex_none()
            .px_6()
            .py_4()
            .gap_4()
            .justify_between()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(meta_text),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .items_center()
                    .when_some(status_view, |this, status| this.child(status))
                    .when(is_ready, |this| {
                        this.child(
                            Button::new("delete-note")
                                .ghost()
                                .small()
                                .icon(IconName::Delete)
                                .label("删除")
                                .disabled(self.saving || self.deleting)
                                .loading(self.deleting)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.delete_clicked(window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("save-note")
                            .primary()
                            .small()
                            .label("保存")
                            .disabled(!can_save)
                            .loading(self.saving)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_clicked(window, cx)),
                            ),
                    ),
            );

        let readonly = !editable || busy;
        let mut editor = v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(header);

        if let Some(reason) = read_only_reason {
            editor = editor.child(
                h_flex()
                    .flex_none()
                    .mx_6()
                    .mt_4()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().muted)
                    .text_color(cx.theme().muted_foreground)
                    .child(Icon::new(IconName::Info).small().flex_none())
                    .child(div().text_xs().child(format!("{reason}。"))),
            );
        }

        editor
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px_6()
                    .py_4()
                    .gap_2()
                    .child(
                        Input::new(&self.title_input)
                            .appearance(false)
                            .bordered(false)
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .readonly(readonly),
                    )
                    .child(
                        Textarea::new(&self.body_input)
                            .appearance(false)
                            .bordered(false)
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .readonly(readonly),
                    ),
            )
            .into_any_element()
    }
}

impl Render for NotesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rem = window.rem_size();
        let layout = self.initial_layout;
        let collapsed = self.sidebar_collapsed;
        let rail = if collapsed {
            Some(self.render_sidebar_rail(rem, cx))
        } else {
            None
        };
        div()
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context("CloudNotes")
            .on_action(cx.listener(Self::on_new_note_action))
            .on_action(cx.listener(Self::on_save_action))
            .on_action(cx.listener(Self::on_refresh_action))
            .child(
                h_flex()
                    .size_full()
                    .when_some(rail, |this, rail| this.child(rail))
                    .child(
                        div().flex_1().min_w_0().h_full().child(
                            h_resizable("notes-panes")
                                .with_state(&self.panes_state)
                                .child(
                                    resizable_panel()
                                        .visible(!collapsed)
                                        .size(rem * layout.sidebar_rem)
                                        .size_range(
                                            rem * settings::MIN_SIDEBAR_REM
                                                ..rem * settings::MAX_SIDEBAR_REM,
                                        )
                                        .fixed()
                                        .child(self.render_sidebar(cx)),
                                )
                                .child(
                                    resizable_panel()
                                        .size(rem * layout.list_rem)
                                        .size_range(
                                            rem * settings::MIN_LIST_REM
                                                ..rem * settings::MAX_LIST_REM,
                                        )
                                        .child(self.render_list(cx)),
                                )
                                .child(resizable_panel().child(self.render_detail(cx))),
                        ),
                    ),
            )
    }
}

/// `InputState::set_value` / `TextareaState::set_value` reset the caret to
/// `0..0` and clear undo history, so an editor should only be overwritten when
/// the incoming text differs from what it already shows.
fn editor_text_changed(current: &str, next: &str) -> bool {
    current != next
}

/// Pick a fitting rail icon for a category name, falling back to a folder.
fn category_icon(name: &str) -> CatalogIconName {
    let lower = name.to_lowercase();
    let has = |keys: &[&str]| {
        keys.iter()
            .any(|key| name.contains(key) || lower.contains(key))
    };
    if has(&["工作", "办公", "项目", "work", "job", "office", "project"]) {
        CatalogIconName::Briefcase
    } else if has(&["生活", "日常", "life"]) {
        CatalogIconName::Coffee
    } else if has(&["个人", "personal"]) {
        CatalogIconName::User
    } else if has(&["旅游", "旅行", "出行", "travel", "trip"]) {
        CatalogIconName::Plane
    } else if has(&["通话", "电话", "call", "phone"]) {
        CatalogIconName::Phone
    } else if has(&["购物", "shopping"]) {
        CatalogIconName::ShoppingCart
    } else if has(&["学习", "教育", "课程", "study", "school", "course"]) {
        CatalogIconName::GraduationCap
    } else if has(&["读书", "阅读", "book", "read"]) {
        CatalogIconName::BookOpen
    } else if has(&["健康", "运动", "健身", "health", "fitness", "sport"]) {
        CatalogIconName::HeartPulse
    } else if has(&["财务", "记账", "账单", "理财", "finance", "money", "bill"]) {
        CatalogIconName::Wallet
    } else if has(&["灵感", "创意", "想法", "idea"]) {
        CatalogIconName::Lightbulb
    } else if has(&["待办", "任务", "todo", "task"]) {
        CatalogIconName::ListChecks
    } else if has(&["会议", "meeting"]) {
        CatalogIconName::Users
    } else if has(&["家庭", "家人", "family", "home"]) {
        CatalogIconName::House
    } else if has(&["音乐", "music"]) {
        CatalogIconName::Music
    } else if has(&["电影", "影视", "movie", "film"]) {
        CatalogIconName::Film
    } else if has(&["美食", "餐饮", "food", "meal"]) {
        CatalogIconName::Utensils
    } else if has(&["日记", "日志", "diary", "journal"]) {
        CatalogIconName::NotebookPen
    } else if has(&["代码", "开发", "编程", "code", "dev"]) {
        CatalogIconName::Code
    } else if has(&["密码", "账号", "账户", "password", "account"]) {
        CatalogIconName::KeyRound
    } else {
        CatalogIconName::FolderClosed
    }
}

fn loading_state(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .child(Spinner::new())
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(text.into()),
        )
        .into_any_element()
}

fn empty_state(
    icon: IconName,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    action: Option<Button>,
    cx: &App,
) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .px_8()
        .child(
            Icon::new(icon)
                .size_10()
                .text_color(cx.theme().muted_foreground.opacity(0.6)),
        )
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(
            div()
                .max_w_72()
                .text_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(description.into()),
        )
        .when_some(action, |this, button| this.child(button))
        .into_any_element()
}

fn error_state(
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    action: Option<Button>,
    cx: &App,
) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .px_8()
        .child(
            Icon::new(IconName::CircleAlert)
                .size_8()
                .text_color(cx.theme().danger),
        )
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(
            div()
                .max_w_96()
                .text_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(message.into()),
        )
        .when_some(action, |this, button| this.child(button))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{category_icon, editor_text_changed};

    #[test]
    fn editor_text_changed_skips_identical_save_round_trip() {
        assert!(!editor_text_changed("标题\n正文", "标题\n正文"));
        assert!(editor_text_changed("标题\n正文", "标题\n正文（已修改）"));
    }

    #[test]
    fn category_icons_cover_common_categories() {
        let cases = [
            ("工作", "icons/briefcase.svg"),
            ("生活", "icons/coffee.svg"),
            ("个人", "icons/user.svg"),
            ("旅游", "icons/plane.svg"),
            ("通话摘要", "icons/phone.svg"),
            ("购物", "icons/shopping-cart.svg"),
            ("学习计划", "icons/graduation-cap.svg"),
            ("财务", "icons/wallet.svg"),
            ("自定义分类", "icons/folder-closed.svg"),
            ("Work", "icons/briefcase.svg"),
        ];
        for (name, expected) in cases {
            assert_eq!(category_icon(name).path().as_ref(), expected, "{name}");
        }
    }
}
