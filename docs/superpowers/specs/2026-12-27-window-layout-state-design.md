# 窗口状态与三栏布局记忆设计

日期：2026-12-27
状态：已确认，待实现

## 背景与目标

`cloudnotes` 每次启动都以固定的 1180×760 居中窗口打开，三栏（侧栏 / 列表 / 详情）也回到默认宽度。需要记住：

- 窗口位置、大小、最大化状态
- 内部三栏拖拽后的宽度

关闭后重新启动恢复到上次状态。

## 非目标

- 不实现多窗口各自独立的窗口状态（应用只有一个主窗口）
- 不记忆笔记列表滚动位置、选中笔记、搜索词等业务状态
- 不新增设置界面；沿用 `%APPDATA%\cloudnotes\settings.json`

## 存储设计

扩展 `%APPDATA%\cloudnotes\settings.json` 为统一设置文件，旧文件（只有 `theme`）自动兼容：

```json
{
  "theme": "system",
  "window": {
    "x": 1024.0,
    "y": 446.0,
    "width": 1180.0,
    "height": 760.0,
    "maximized": false
  },
  "layout": {
    "sidebar_rem": 13.0,
    "list_rem": 20.0
  }
}
```

- 三个字段均可选；`window` / `layout` 缺失、类型错误或数值非法时只回退对应默认值，不影响 `theme` 与其他字段
- 写入任一字段时保留其他字段（读取当前设置 → 修改 → 写回）
- 抽出 `crates/cloudnotes/src/settings.rs` 统管 `settings.json`：
  - `AppSettings { theme, window: Option<WindowState>, layout: Option<LayoutState> }`
  - `WindowState { x, y, width, height, maximized }`（逻辑像素；`f32`）
  - `LayoutState { sidebar_rem, list_rem }`（rem 倍数；`f32`）
  - `settings_path() -> Option<PathBuf>`、`load() -> AppSettings`、`load_from(path)`、`save_to(path, &AppSettings)`、`update(|settings| ...) -> io::Result<()>`
  - 读取失败/JSON 损坏回退 `AppSettings::default()`
- `theme.rs` 保留 `ThemePreference`、`ThemeSettings`、`theme_switcher`，改为通过 `settings` 模块读写主题；主题持久化测试迁移到 `settings.rs`，主题自身的序列化 / 映射测试保留

## 窗口状态

### 保存

- `WindowState::from_window_bounds(WindowBounds) -> WindowState`：
  - `Windowed(bounds)` → `maximized = false`，记录 `bounds.origin` 与 `bounds.size`
  - `Maximized(bounds)` / `Fullscreen(bounds)` → `maximized = true`，记录还原尺寸 `bounds`
- `AppView` 保存时机：
  - 注册 `cx.observe_window_bounds`：窗口移动 / 缩放 / 最大化变化时记录待写状态，400ms 防抖后写盘（每次新变化重置防抖）
  - 注册 `window.on_window_should_close`：关闭时同步写入窗口状态与当前三栏布局，返回 `true`
  - 最小化不覆盖已保存状态（由 GPUI 不触发 bounds 变化保证；回调中忽略不可用尺寸）
- 写入失败仅 `eprintln!`，不影响应用运行

### 启动恢复

`main.rs` 启动时调用 `settings::initial_window_state(saved, cx)` 计算 `(WindowBounds, Option<DisplayId>)`：

- 无保存状态 → 默认 `Bounds::centered(None, 1180×760, cx)`，`WindowBounds::Windowed`，`display_id = None`
- 宽高非有限数或 ≤ 0 → 回退默认 1180×760；小于最小窗口 960×640 时夹到 960×640
- 查找包含保存窗口中心点的显示器（`cx.displays()` 的 `bounds()`）：
  - 找到 → 使用保存的 `x/y/width/height`，`display_id = Some(display.id())`
  - 找不到（显示器已移除等）→ 用夹取后的宽高在主显示器居中（`Bounds::centered(None, size, cx)`），`display_id = None`
- `maximized == true` → `WindowBounds::Maximized(restore_bounds)`，否则 `WindowBounds::Windowed(bounds)`
- `WindowOptions.window_min_size` 仍为 960×640

## 三栏布局

### 共享状态

- `AppView` 创建 `panes_state: Entity<ResizableState>` 并传给 `NotesView::new`
- `NotesView` 渲染：`h_resizable("notes-panes").with_state(&self.panes_state)`；三个 panel 的 `size_range` 保持 11–16rem（侧栏，`fixed`）、15–27rem（列表）、详情自适应

### 恢复

- `NotesView::new` 读取 `settings::load().layout`（没有则用默认 `sidebar_rem = 13.0, list_rem = 20.0`）
- 首次渲染把 `sidebar_rem.clamp(11.0, 16.0) * rem`、`list_rem.clamp(15.0, 27.0) * rem` 作为前两栏的 `.size(...)` 初始宽度；`ResizableState` 首次测量后接管，后续渲染不再依赖初始值
- 若状态已有测量值（同一会话内重新进入笔记页），沿用 `ResizableState` 中的尺寸

### 保存

- `layout_from_sizes(sizes: &[Pixels], rem_size: Pixels) -> Option<LayoutState>`：
  - 取前两栏宽度（按 `rem_size` 换算为 rem 倍数）；尺寸不足 2 个、非有限数或 `rem_size <= 0` 返回 `None`
- 保存时机：
  - `AppView` 订阅 `panes_state` 的 `ResizablePanelEvent::Resized`（拖动结束 / 程序化调整）→ 立即保存当前布局
  - 窗口 bounds 防抖保存、窗口关闭同步保存时：若 `panes_state` 已有有效尺寸，同时写入当前布局（保证窗口缩放后的比例尺寸被记住）
- 写入失败仅 `eprintln!`

## 模块与文件变更

- 新增 `crates/cloudnotes/src/settings.rs`（统一设置模型、窗口状态、布局状态、读写、启动恢复计算）
- 修改 `crates/cloudnotes/src/theme.rs`（改用 `settings` 读写主题，移除旧 `SettingsFile` / 路径 / 读写函数）
- 修改 `crates/cloudnotes/src/main.rs`（`mod settings;`、按保存状态设置 `window_bounds` 与 `display_id`）
- 修改 `crates/cloudnotes/src/app.rs`（创建并共享 `panes_state`、bounds 观察与防抖、关闭时保存、布局 Resized 订阅）
- 修改 `crates/cloudnotes/src/notes_view.rs`（接收 `panes_state`、按保存的 rem 作为初始宽度、`.with_state(...)`）
- 修改 `README.md`（说明 `settings.json` 记住主题、窗口位置/大小/最大化与三栏宽度）
- 只需现有依赖（gpui-kit、serde、serde_json）

## 测试

单元测试（`settings.rs`）：

- 默认设置、序列化/反序列化往返
- 旧版仅 `theme` 文件可读取，`window`/`layout` 为 `None`
- 损坏 JSON、字段类型错误回退默认值
- `update` 写入主题/窗口/布局时互相保留其他字段
- `save_to` 失败场景（父路径是文件）返回 `Err`
- `WindowState::from_window_bounds`（Windowed / Maximized / Fullscreen）
- `sanitize_window_state`：非有限/非正宽高回退默认，小于最小尺寸夹到最小值
- 显示器匹配：中心在显示器内保留位置并返回 `Some(display)`；中心不在任何显示器内回退居中并返回 `None`
- `layout_from_sizes`：正常换算、尺寸不足/非法返回 `None`
- 布局 rem 夹取：保存值超范围时夹到 11–16 / 15–27

运行验证：

- `cargo test --workspace` 全部通过，`cargo check --workspace --all-targets` 无警告
- release 构建并复制到 `D:\app\cloudnotes.exe`
- 本机实测：
  - 调整窗口位置、大小后关闭重启：位置和大小恢复
  - 最大化后关闭重启：仍为最大化，还原后尺寸与最大化前一致
  - 拖动侧栏 / 列表分隔条后关闭重启：三栏宽度恢复
  - 调整窗口大小再关闭重启：布局与窗口一致
  - 切换主题后重启：主题保持，且不会冲掉窗口/布局；调整窗口后也不冲掉主题
  - 旧的仅含 `theme` 的 `settings.json` 可正常启动

## 已知限制

- 全屏状态按最大化保存（当前应用没有全屏入口）
- 多显示器拔插导致保存位置不可用时，仅在主显示器按保存尺寸居中
