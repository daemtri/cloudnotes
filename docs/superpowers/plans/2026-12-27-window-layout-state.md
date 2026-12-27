# 窗口状态与三栏布局记忆 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 记住主窗口位置、大小、最大化状态以及三栏布局宽度，重启后恢复。

**Architecture:** 新增 `crates/cloudnotes/src/settings.rs` 统管 `%APPDATA%\cloudnotes\settings.json`（theme / window / layout，字段独立回退、更新保留其他字段）；`main.rs` 启动时据 `window` 计算 `WindowBounds + display_id`；`AppView` 监听 bounds 变化（400ms 防抖）与窗口关闭写盘，并持有共享 `Entity<ResizableState>`；`NotesView` 用保存的 rem 值作为前两栏初始宽度，布局拖动结束由 `AppView` 订阅 `ResizablePanelEvent::Resized` 保存。

**Tech Stack:** Rust edition 2024、gpui-kit 1.1（`ResizableState` / `ResizablePanelEvent` / `WindowBounds` / `observe_window_bounds` / `on_window_should_close`）、serde_json。

**Spec:** `docs/superpowers/specs/2026-12-27-window-layout-state-design.md`

## Global Constraints

- 配置文件固定为 `%APPDATA%\cloudnotes\settings.json`；字段：`theme`、`window`（`x/y/width/height/maximized`，逻辑像素）、`layout`（`sidebar_rem/list_rem`）。
- `window` / `layout` 缺失或损坏只回退自身默认值，不影响 `theme` 或其他字段；写任一字段保留其他字段。
- 最小窗口 960×640，默认 1180×760；侧栏范围 11–16rem（fixed），列表范围 15–27rem（默认 13 / 20）。
- 启动若保存位置中心落在某显示器内则用该位置并指定 `display_id`；否则按保存尺寸在主显示器居中。
- 窗口 bounds 变化 400ms 防抖保存；关闭时同步保存兜底；最小化不覆盖已保存状态。
- 不新增依赖、不新增设置界面、不记忆业务状态。

## Review Focus

- `settings.json` 中 `window`/`layout` 为错误类型（字符串、数组、缺字段）而 `theme` 合法：`theme` 必须保留，损坏字段回退默认。→ Task 1 单测。
- 窗口拖动/缩放过程中连续触发 bounds 变化：只在停止 400ms 后写一次；关闭时立即写入最后状态。→ Task 3 实现（防抖序列号），Task 4 实测。
- 窗口在副显示器上关闭后重启（含显示器中心匹配与离屏回退）：位置保留或安全回退到主屏居中，不出现不可见窗口。→ Task 1 单测 + Task 4 实测。
- 最大化窗口关闭后重启：仍为最大化，还原后回到最大化前的普通尺寸。→ Task 1 单测 + Task 4 实测。
- 主题、窗口、布局三类设置交替修改：任意一类写盘都不能冲掉另外两类。→ Task 1 单测 + Task 4 实测。

---

### Task 1: 统一设置模块与主题迁移

**Files:**
- Create: `crates/cloudnotes/src/settings.rs`
- Modify: `crates/cloudnotes/src/theme.rs`
- Modify: `crates/cloudnotes/src/main.rs`（仅加 `mod settings;`）

**Interfaces:**
- Produces（`settings.rs`）:
  - 常量：`DEFAULT_WINDOW_WIDTH=1180.0`、`DEFAULT_WINDOW_HEIGHT=760.0`、`MIN_WINDOW_WIDTH=960.0`、`MIN_WINDOW_HEIGHT=640.0`、`DEFAULT_SIDEBAR_REM=13.0`、`DEFAULT_LIST_REM=20.0`、`MIN_SIDEBAR_REM=11.0`、`MAX_SIDEBAR_REM=16.0`、`MIN_LIST_REM=15.0`、`MAX_LIST_REM=27.0`
  - `pub struct WindowState { pub x: f32, pub y: f32, pub width: f32, pub height: f32, pub maximized: bool }`（`Debug, Clone, PartialEq, Serialize, Deserialize`；`maximized` serde default）
    - `WindowState::from_window_bounds(bounds: WindowBounds) -> Option<Self>`（Windowed→maximized=false；Maximized/Fullscreen→maximized=true；非有限/非正尺寸返回 None）
  - `pub struct LayoutState { pub sidebar_rem: f32, pub list_rem: f32 }`（`Debug, Clone, Copy, PartialEq, Serialize, Deserialize`；`Default` 为 13.0 / 20.0）
    - `LayoutState::clamped(&self) -> Self`（非有限回退默认；超范围夹到 11–16 / 15–27）
  - `pub struct AppSettings { pub theme: ThemePreference, pub window: Option<WindowState>, pub layout: Option<LayoutState> }`（`Debug, Clone, Default`）
  - `pub fn settings_path() -> Option<PathBuf>`
  - `pub fn load() -> AppSettings`、`pub fn load_from(path: &Path) -> AppSettings`
  - `pub fn save_to(path: &Path, settings: &AppSettings) -> io::Result<()>`
  - `pub fn update_at(path: &Path, edit: impl FnOnce(&mut AppSettings)) -> io::Result<()>`
  - `pub fn update(edit: impl FnOnce(&mut AppSettings)) -> io::Result<()>`
  - `pub fn save_theme(theme: ThemePreference) -> io::Result<()>`
  - `pub fn save_layout(layout: LayoutState) -> io::Result<()>`
  - `pub fn save_window_and_layout(window: &WindowState, layout: Option<LayoutState>) -> io::Result<()>`
  - `pub fn normalized_window_size(width: f32, height: f32) -> (f32, f32)`
  - `pub fn center_in_display(state: &WindowState) -> Option<(f32, f32)>`（返回中心点，x/y 非有限返回 None）
  - `pub fn layout_from_sizes(sizes: &[Pixels], rem_size: Pixels) -> Option<LayoutState>`
  - `pub struct RestoredWindow { pub bounds: WindowBounds, pub display_id: Option<DisplayId> }`
  - `pub fn restore_window(saved: Option<&WindowState>, cx: &App) -> RestoredWindow`
- `theme.rs` 保留 `ThemePreference`、`ThemeSettings`、`theme_switcher`；`ThemeSettings::new/set` 改用 `settings::load().theme` 与 `settings::save_theme`。

- [ ] **Step 1: 写失败测试**

在 `settings.rs` 写类型骨架 + `todo!()` 函数，并加入测试模块覆盖：默认值与 `WindowState`/`LayoutState` 往返序列化；旧版仅 `{"theme":"dark"}`；损坏 JSON；`window` 为字符串/缺字段而 `theme` 合法时 `theme` 保留；`update_at` 交替写 theme/window/layout 后三者共存；`save_to` 父路径为文件返回 Err；`from_window_bounds` 三种状态；`normalized_window_size` 非法回退与下限夹取；`center_in_display` 非有限返回 None；`layout_from_sizes` 正常换算与尺寸不足/NaN/rem<=0 返回 None；`clamped` 越界与 NaN 回退。运行 `cargo test -p cloudnotes settings::tests` 确认失败（`todo!()` panic）。

- [ ] **Step 2: 实现 `settings.rs`**

要点：
- `load_from` 先 `serde_json::from_str::<serde_json::Value>`，顶层非对象返回默认；`theme`、`window`、`layout` 各自用 `serde_json::from_value::<_>(value.clone()).ok()` 独立解析，失败只回退该字段（theme 回退 `System`）。
- `save_to`：`path.parent()` 为 None 返回 `InvalidInput`；`create_dir_all`；`serde_json::to_string_pretty` 写文件并追加换行；`AppSettings` 的 `window/layout` 用 `skip_serializing_if = "Option::is_none"`。
- `update_at`：`load_from(path)` → `edit` → `save_to`；`update` 用 `settings_path()`，为 None 返回 `NotFound`。
- `save_window_and_layout` 一次 `update` 内同时写 `window` 与可选 `layout`。
- `normalized_window_size`：两值都有限且 > 0 才有效，否则返回默认 (1180, 760)；各自 `.max(最小尺寸)`。
- `center_in_display`：`(x + width/2, y + height/2)`，要求 x、y、width、height 均有限且 width/height > 0，否则 None。
- `restore_window`：
  - `None` → `WindowBounds::Windowed(Bounds::centered(None, size(px(1180.), px(760.)), cx))`，`display_id: None`
  - `Some(state)`：`(w, h) = normalized_window_size(...)`；`center_in_display(state)` 得到中心点；在 `cx.displays()` 中找 `display.bounds()` 包含中心点的显示器（用 `left()/right()/top()/bottom()` 比较 `Pixels`）；找到则 `Bounds::new(point(px(state.x), px(state.y)), size(px(w), px(h)))` 且 `display_id: Some(display.id())`；找不到则 `Bounds::centered(None, size(px(w), px(h)), cx)`、`display_id: None`；`maximized` 为 true 时返回 `WindowBounds::Maximized(bounds)` 否则 `Windowed(bounds)`。
- `layout_from_sizes(sizes, rem_size)`：`rem_size.as_f32()` 有限且 > 0；`sizes[0]`、`sizes[1]` 的 `as_f32()` 有限且 > 0；返回两值分别除以 rem。
- 导入：`gpui_kit::{App, Bounds, DisplayId, Pixels, WindowBounds, point, px, size}`、`gpui_kit::component::resizable::ResizableState`（供后续/测试）、`crate::theme::ThemePreference`。

- [ ] **Step 3: 迁移 `theme.rs`**

- 删除 `theme.rs` 中 `SettingsFile`、`settings_path`、`load_preference`、`load_from`、`save_preference`、`save_to` 及对应 3 个持久化测试（保留 `default_is_system_and_labels_match`、`preferences_serialize_as_lowercase_names`、`resolve_maps_preference_and_system_appearance`）。
- `ThemeSettings::new`：`let preference = settings::load().theme;`；`ThemeSettings::set`：`settings::save_theme(preference)`，失败 `eprintln!("保存主题设置失败：{error}")` 后继续 `apply_preference`。
- `main.rs` 模块声明加 `mod settings;`。

- [ ] **Step 4: 验证**

Run: `cargo fmt --all; cargo test -p cloudnotes; cargo check -p cloudnotes --all-targets`
Expected: 设置/主题测试全部通过，无 warning。

- [ ] **Step 5: 提交**

```powershell
git add crates/cloudnotes/src/settings.rs crates/cloudnotes/src/theme.rs crates/cloudnotes/src/main.rs
git commit -m "feat: add unified settings module for window, layout and theme"
```

---

### Task 2: 启动时恢复窗口状态

**Files:**
- Modify: `crates/cloudnotes/src/main.rs`

**Interfaces:**
- Consumes: `settings::load()`、`settings::restore_window`、`settings::MIN_WINDOW_WIDTH/MIN_WINDOW_HEIGHT`。
- Produces: 启动窗口的 `window_bounds` 与 `display_id` 来自设置。

- [ ] **Step 1: 修改 `main.rs`**

```rust
let saved_window = settings::load().window;
let restored = settings::restore_window(saved_window.as_ref(), cx);
let options = WindowOptions {
    window_bounds: Some(restored.bounds),
    display_id: restored.display_id,
    window_min_size: Some(size(
        px(settings::MIN_WINDOW_WIDTH),
        px(settings::MIN_WINDOW_HEIGHT),
    )),
    titlebar: Some(TitlebarOptions { /* 保持原样 */ }),
    app_id: Some("cloudnotes".to_string()),
    ..Default::default()
};
```
（`titlebar` 原字段保持不变。）

- [ ] **Step 2: 编译验证**

Run: `cargo fmt --all; cargo check -p cloudnotes --all-targets`
Expected: 无 error / warning。

- [ ] **Step 3: 提交**

```powershell
git add crates/cloudnotes/src/main.rs
git commit -m "feat: restore saved window bounds on startup"
```

---

### Task 3: AppView 持久化与 NotesView 共享布局状态

**Files:**
- Modify: `crates/cloudnotes/src/app.rs`
- Modify: `crates/cloudnotes/src/notes_view.rs`

**Interfaces:**
- Consumes: Task 1 的 `settings::{WindowState, LayoutState, layout_from_sizes, save_layout, save_window_and_layout}`；`ResizableState`、`ResizablePanelEvent` 来自 `gpui_kit::component::resizable`。
- Produces:
  - `NotesView::new(client: Arc<CloudNotesClient>, theme_settings: Entity<ThemeSettings>, panes_state: Entity<ResizableState>, window: &mut Window, cx: &mut Context<Self>) -> Self`
  - `AppView` 内部：`panes_state: Entity<ResizableState>`、`pending_window: Option<WindowState>`、`pending_layout: Option<LayoutState>`、`save_seq: u64`、`_bounds_subscription: Subscription`、`_panes_subscription: Subscription`

- [ ] **Step 1: 修改 `AppView`**

- `new` 中创建 `let panes_state = cx.new(|_| ResizableState::default());`，传入 `create_notes_screen` / `enter_notes` / `NotesView::new`。
- 注册 `cx.observe_window_bounds(window, |this, window, cx| this.on_window_bounds_changed(window, cx));`：
  - `let Some(window_state) = WindowState::from_window_bounds(window.window_bounds()) else { return; };`
  - `let layout = settings::layout_from_sizes(self.panes_state.read(cx).sizes(), window.rem_size());`
  - 存入 `pending_window` / `pending_layout`，`save_seq` 递增；`cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(400)).await; let _ = this.update(cx, |this, _| if this.save_seq == seq { this.flush_pending_state(); }); }).detach();`
  - `flush_pending_state` 取走 pending，调用 `settings::save_window_and_layout(&window, layout)`，失败 `eprintln!("保存窗口设置失败：{error}")`。
- 订阅共享布局状态：`cx.subscribe_in(&panes_state, window, |this, state, event: &ResizablePanelEvent, window, cx| if matches!(event, ResizablePanelEvent::Resized) { ... } )`，回调内 `settings::layout_from_sizes(state.read(cx).sizes(), window.rem_size())` 有值则 `settings::save_layout(layout)`，失败打印 `保存布局设置失败：{error}`。
- 注册关闭兜底：`let panes_for_close = panes_state.clone(); window.on_window_should_close(cx, move |window, cx| { ... true })`，回调内读 `WindowState::from_window_bounds(window.window_bounds())` 与 `layout_from_sizes(panes_for_close.read(cx).sizes(), window.rem_size())`，`save_window_and_layout`，失败打印，始终返回 `true`。
- 原 `_appearance_subscription` 与屏幕 `_subscriptions` 逻辑保持不变。

- [ ] **Step 2: 修改 `NotesView`**

- 新增字段 `panes_state: Entity<ResizableState>`、`initial_layout: LayoutState`（`NotesView::new` 中 `settings::load().layout.unwrap_or_default().clamped()`）。
- `render` 中：
  ```rust
  let rem = window.rem_size();
  let layout = self.initial_layout;
  let sidebar = rem * layout.sidebar_rem;
  let list = rem * layout.list_rem;
  ...
  h_resizable("notes-panes")
      .with_state(&self.panes_state)
      .child(
          resizable_panel()
              .size(sidebar)
              .size_range(rem * settings::MIN_SIDEBAR_REM..rem * settings::MAX_SIDEBAR_REM)
              .fixed()
              .child(self.render_sidebar(cx)),
      )
      .child(
          resizable_panel()
              .size(list)
              .size_range(rem * settings::MIN_LIST_REM..rem * settings::MAX_LIST_REM)
              .child(self.render_list(cx)),
      )
      .child(resizable_panel().child(self.render_detail(cx)))
  ```

- [ ] **Step 3: 验证**

Run: `cargo fmt --all; cargo test --workspace; cargo check --workspace --all-targets`
Expected: `cloudnotes` 与 `notes-core` 测试全部通过，`cargo check` 无 warning。

- [ ] **Step 4: 提交**

```powershell
git add crates/cloudnotes/src/app.rs crates/cloudnotes/src/notes_view.rs
git commit -m "feat: persist window bounds and notes pane widths"
```

---

### Task 4: README、发布构建与本机实测

**Files:**
- Modify: `README.md`
- 产物：`D:\app\cloudnotes.exe`（不提交）

- [ ] **Step 1: 更新 README**

在功能列表补充：记住窗口位置、大小、最大化状态与三栏宽度，保存在 `%APPDATA%\cloudnotes\settings.json`（与主题同一文件）。

- [ ] **Step 2: Release 构建并安装**

Run: `cargo build --release -p cloudnotes; Copy-Item target\release\cloudnotes.exe D:\app\cloudnotes.exe -Force`
Expected: 无 error / warning；`D:\app\cloudnotes.exe` 与构建产物哈希一致，PE subsystem=2。

- [ ] **Step 3: 实测（先备份现有 `%APPDATA%\cloudnotes\settings.json`，结束后恢复）**

1. 移动并缩放窗口到指定位置/大小，等待 ≥ 1s，确认 `window` 已写入 `settings.json`；关闭重启后窗口位置/大小恢复。
2. 最大化后关闭重启：仍最大化；还原后回到最大化前尺寸。
3. 拖动侧栏/列表分隔条改变宽度，等待/关闭重启后三栏宽度恢复（对比前后截图分隔线位置）。
4. 调整窗口大小后关闭重启：窗口与布局一致。
5. 仅含 `{"theme":"dark"}` 的旧配置可正常启动；之后调整窗口/布局仍保留 `theme`。
6. 主题、窗口、布局交替修改后三类字段共存。

- [ ] **Step 4: 清理与推送**

清理解除临时测试脚本/备份；`git push origin main`；确认 `git status` 干净。
