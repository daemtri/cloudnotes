# 主题模式（浅色 / 深色 / 跟随系统）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 为 `cloudnotes` 增加浅色、深色、跟随系统三种外观模式，可持久化、可实时跟随 Windows 主题变化，并在登录页与笔记页提供统一切换入口。

**Architecture:** 新增 `crates/cloudnotes/src/theme.rs`：`ThemePreference` + 配置文件读写（纯逻辑，可单测）；`ThemeSettings` 实体持有当前偏好并调用 gpui-kit 的 `Theme::change` / `Theme::sync_system_appearance` 应用主题，同时同步 Windows DWM 深色标题栏；`theme_switcher` 复用同一个下拉按钮。`AppView` 创建一次并传给登录页与笔记页，在 `AppView` 层监听窗口外观变化。

**Tech Stack:** Rust edition 2024、gpui-kit 1.1（gpui-component 1.1 的 `Theme` / `ThemeMode` / `Button` / `PopupMenu`）、serde_json、`raw-window-handle 0.6`、`windows-sys 0.61`（仅 Windows）。

**Spec:** `docs/superpowers/specs/2026-12-27-theme-mode-design.md`

## Global Constraints

- 平台：Windows 桌面客户端；当前工程目录 `D:\Workspace\rsbot`，工作区 `members = ["crates/notes-core", "crates/cloudnotes"]`。
- 用户可见文案使用中文；选项文案固定为「浅色」「深色」「跟随系统」。
- 默认偏好 `System`；配置文件路径 `%APPDATA%\cloudnotes\settings.json`；格式 `{ "theme": "system" }`（`light` / `dark` / `system`）。
- 除二维码矩阵保持固定黑白外，界面不新增任何原始颜色值；继续使用 `cx.theme()` 语义 token。
- 应用界面只依赖 `gpui-kit`；不新增 UI 框架。
- 依赖版本由 workspace 统一管理；Windows 专用依赖放在 `[target.'cfg(windows)'.dependencies]`。
- `raw-window-handle` 必须为 `0.6`（与 gpui 0.3.0 使用的 `raw-window-handle 0.6.2` 一致）；`windows-sys` 为 `0.61`（features：`Win32_Foundation`、`Win32_Graphics_Dwm`）。
- 发布产物路径：`D:\app\cloudnotes.exe`（release 构建）。

## Review Focus

- 配置文件无法写入（父路径是文件、只读或磁盘错误）：主题仍在本次会话内切换，不崩溃；写盘失败只打印到 stderr。→ Task 1 测 `save_to` 返回 `Err`，Task 2 的 `set` 忽略该错误并继续应用主题。
- 配置文件缺失、为空、损坏、类型错误或未知主题值：启动时回退「跟随系统」，不阻塞启动。→ Task 1 单测覆盖。
- 应用运行期间系统主题切换：偏好为「跟随系统」时立即重绘；偏好为浅色/深色时界面不变，且 Windows 标题栏在下一帧回到应用主题（GPUI 会把标题栏重置为系统外观）。→ Task 2 的 `sync_with_system` 在下一帧重新断言标题栏；Task 4 手工验证两种偏好。
- 登录页（含二维码展示/轮询过程中）切换主题：不重建 `LoginView` 与扫码流程、不发起新的二维码请求；二维码保持黑白高对比，布局不跳动。→ Task 4 手工验证。
- 登录页 ↔ 笔记页切换后：系统外观监听仍有效（外观订阅不能随屏幕切换被覆盖）。→ Task 3 中 `_appearance_subscription` 独立于 `_subscriptions`，Task 4 手工验证。

---

### Task 1: 主题偏好模型与配置持久化

**Files:**
- Create: `crates/cloudnotes/src/theme.rs`
- Modify: `crates/cloudnotes/src/main.rs`（顶部模块声明加 `mod theme;`）

**Interfaces:**
- Produces（`theme.rs`，后续任务直接使用）:
  - `pub enum ThemePreference { Light, Dark, System }`（`Debug + Clone + Copy + PartialEq + Eq + Default + Serialize + Deserialize`，`#[serde(rename_all = "snake_case")]`，`#[default] System`）
  - `ThemePreference::ALL: [ThemePreference; 3]`（顺序：Light、Dark、System）
  - `ThemePreference::label(self) -> &'static str`
  - `ThemePreference::icon(self) -> gpui_kit::component::IconName`（Light → `Sun`，Dark → `Moon`，System → `Monitor`）
  - `ThemePreference::resolve(self, system: gpui_kit::WindowAppearance) -> gpui_kit::component::ThemeMode`
  - `pub fn settings_path() -> Option<std::path::PathBuf>`（`APPDATA` → `APPDATA\cloudnotes\settings.json`；否则 `XDG_CONFIG_HOME` 或 `HOME/.config` 下 `cloudnotes/settings.json`）
  - `pub fn load_preference() -> ThemePreference`
  - `pub fn load_from(path: &std::path::Path) -> ThemePreference`
  - `pub fn save_preference(preference: ThemePreference) -> std::io::Result<()>`
  - `pub fn save_to(path: &std::path::Path, preference: ThemePreference) -> std::io::Result<()>`

- [ ] **Step 1: 写失败测试**

在 `crates/cloudnotes/src/theme.rs` 中先写类型骨架（`ThemePreference` 带 `ALL`、`label`、`icon`、`resolve`，以及 `load_from`/`save_to`/`load_preference`/`save_preference`/`settings_path` 的空实现或 `todo!()`），并加入以下测试模块：

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};
    use gpui_kit::WindowAppearance;

    fn temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "cloudnotes-theme-{}-{nanos}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn default_is_system_and_labels_match() {
        assert_eq!(ThemePreference::default(), ThemePreference::System);
        assert_eq!(ThemePreference::ALL.len(), 3);
        assert_eq!(ThemePreference::Light.label(), "浅色");
        assert_eq!(ThemePreference::Dark.label(), "深色");
        assert_eq!(ThemePreference::System.label(), "跟随系统");
    }

    #[test]
    fn preferences_serialize_as_lowercase_names() {
        for (preference, text) in [
            (ThemePreference::Light, "\"light\""),
            (ThemePreference::Dark, "\"dark\""),
            (ThemePreference::System, "\"system\""),
        ] {
            assert_eq!(serde_json::to_string(&preference).unwrap(), text);
            assert_eq!(
                serde_json::from_str::<ThemePreference>(text).unwrap(),
                preference
            );
        }
    }

    #[test]
    fn invalid_or_missing_settings_fall_back_to_system() {
        let missing = temp_path("missing.json");
        assert_eq!(load_from(&missing), ThemePreference::System);

        let dir = temp_path("invalid-dir");
        std::fs::create_dir_all(&dir).unwrap();
        for (name, content) in [
            ("bad.json", "not json"),
            ("unknown.json", "{\"theme\":\"purple\"}"),
            ("wrong-type.json", "{\"theme\": 3}"),
            ("empty.json", ""),
            ("no-theme.json", "{}"),
        ] {
            let file = dir.join(name);
            std::fs::write(&file, content).unwrap();
            assert_eq!(load_from(&file), ThemePreference::System, "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = temp_path("roundtrip");
        let path = dir.join("nested").join("settings.json");
        for preference in ThemePreference::ALL {
            save_to(&path, preference).unwrap();
            assert_eq!(load_from(&path), preference);
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("\"theme\""));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_to_a_path_under_a_file_fails() {
        let blocker = temp_path("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let target = blocker.join("settings.json");
        assert!(save_to(&target, ThemePreference::Dark).is_err());
        std::fs::remove_file(&blocker).unwrap();
    }

    #[test]
    fn resolve_maps_preference_and_system_appearance() {
        use WindowAppearance::*;
        assert_eq!(ThemePreference::Light.resolve(Dark), ThemeMode::Light);
        assert_eq!(ThemePreference::Dark.resolve(Light), ThemeMode::Dark);
        assert_eq!(ThemePreference::System.resolve(Light), ThemeMode::Light);
        assert_eq!(ThemePreference::System.resolve(VibrantLight), ThemeMode::Light);
        assert_eq!(ThemePreference::System.resolve(Dark), ThemeMode::Dark);
        assert_eq!(ThemePreference::System.resolve(VibrantDark), ThemeMode::Dark);
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p cloudnotes theme::tests`
Expected: 编译失败（`load_from` 等未实现）或断言失败（`todo!()` 触发 panic）。

- [ ] **Step 3: 实现偏好与持久化**

要点：
- `ThemePreference::resolve`：`System` 时 `ThemeMode::from(system)`（gpui-component 已实现 `From<WindowAppearance> for ThemeMode`）。
- 配置文件结构体：`#[derive(Default, Serialize, Deserialize)] struct SettingsFile { #[serde(default)] theme: ThemePreference }`。
- `load_from`：读取失败或 `serde_json::from_str` 失败一律返回 `ThemePreference::System`。
- `save_to`：先 `create_dir_all(parent)`（若存在父目录），再 `serde_json::to_string_pretty(&SettingsFile { theme: preference })` 写文件（末尾加换行）；`serde_json` 错误用 `std::io::Error::other` 转成 `io::Error`。
- `save_preference`：`settings_path()` 为 `None` 时返回 `io::Error::new(ErrorKind::NotFound, ...)`，否则调用 `save_to`。
- `settings_path`：优先 `APPDATA`（Windows），回退 `XDG_CONFIG_HOME`，再回退 `HOME/.config`；拼接 `cloudnotes/settings.json`。
- 导入路径：`gpui_kit::component::{IconName, ThemeMode}`、`gpui_kit::WindowAppearance`、`serde::{Deserialize, Serialize}`。

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test -p cloudnotes theme::tests`
Expected: 6 个测试全部通过，0 failed。

- [ ] **Step 5: 提交**

```powershell
cargo fmt --all
git add crates/cloudnotes/src/theme.rs crates/cloudnotes/src/main.rs
git commit -m "feat: add theme preference persistence"
```

---

### Task 2: ThemeSettings 实体、标题栏同步与外观按钮

**Files:**
- Modify: `Cargo.toml`（`[workspace.dependencies]` 增加 `raw-window-handle`、`windows-sys`）
- Modify: `crates/cloudnotes/Cargo.toml`（增加 `[target.'cfg(windows)'.dependencies]`）
- Modify: `crates/cloudnotes/src/theme.rs`

**Interfaces:**
- Consumes: Task 1 的 `ThemePreference`、`load_preference`、`save_preference`、`label`、`icon`。
- Produces:
  - `pub struct ThemeSettings`
  - `ThemeSettings::new(window: &mut Window, cx: &mut Context<Self>) -> Self`
  - `ThemeSettings::preference(&self) -> ThemePreference`
  - `ThemeSettings::set(&mut self, preference: ThemePreference, window: &mut Window, cx: &mut Context<Self>)`
  - `ThemeSettings::sync_with_system(&mut self, window: &mut Window, cx: &mut Context<Self>)`
  - `pub fn theme_switcher(id: impl Into<ElementId>, settings: &Entity<ThemeSettings>, anchor: gpui_kit::Anchor, cx: &gpui_kit::App) -> gpui_kit::AnyElement`

- [ ] **Step 1: 添加依赖**

根 `Cargo.toml` 的 `[workspace.dependencies]` 增加：

```toml
raw-window-handle = "0.6"
windows-sys = { version = "0.61", features = ["Win32_Foundation", "Win32_Graphics_Dwm"] }
```

`crates/cloudnotes/Cargo.toml` 增加：

```toml
[target.'cfg(windows)'.dependencies]
raw-window-handle.workspace = true
windows-sys.workspace = true
```

- [ ] **Step 2: 实现 `ThemeSettings` 与 `apply_preference`**

在 `theme.rs` 中实现，要点：
- `apply_preference(preference, window, cx)`：
  - `Light` → `Theme::change(ThemeMode::Light, Some(window), cx)`
  - `Dark` → `Theme::change(ThemeMode::Dark, Some(window), cx)`
  - `System` → `Theme::sync_system_appearance(Some(window), cx)`
  - 随后 `sync_titlebar(window, Theme::global(cx).is_dark())`
  - 导入：`gpui_kit::component::Theme`（从 `gpui_kit::component::{Theme, ThemeMode}`）
- `ThemeSettings::new`：`let preference = load_preference(); apply_preference(preference, window, cx); Self { preference }`
- `ThemeSettings::set`：更新 `self.preference`；`save_preference(preference)` 失败时 `eprintln!("保存主题设置失败：{error}")` 并继续；然后 `apply_preference`。
- `ThemeSettings::sync_with_system`：
  - `System` → `apply_preference(System, window, cx)`。
  - 固定模式 → 不调用 `Theme::change`；用 `let dark = self.preference == ThemePreference::Dark; window.on_next_frame(move |window, _| sync_titlebar(window, dark));` 在下一帧重新断言标题栏。
- `sync_titlebar(window: &Window, dark: bool)`：
  - Windows 实现：`use raw_window_handle::{HasWindowHandle, RawWindowHandle};` 取 `<Window as HasWindowHandle>::window_handle(window)`（必须用全限定调用，`Window` 自身有同名固有方法）；匹配 `RawWindowHandle::Win32(win32)`，`hwnd = win32.hwnd.get() as *mut core::ffi::c_void`；调用 `windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&enabled as *const i32).cast(), std::mem::size_of::<i32>() as u32)`（`enabled: i32 = if dark { 1 } else { 0 }`），忽略返回值。
  - 非 Windows：空实现，参数加下划线。
  - 用 `#[cfg(target_os = "windows")]` / `#[cfg(not(target_os = "windows"))]` 条件编译。

- [ ] **Step 3: 实现 `theme_switcher`**

签名 `pub fn theme_switcher(id: impl Into<ElementId>, settings: &Entity<ThemeSettings>, anchor: Anchor, cx: &App) -> AnyElement`，要点：
- 读取 `current = settings.read(cx).preference()`。
- 返回 `Button::new(id).ghost().small().icon(current.icon()).label(current.label()).tooltip("切换外观").dropdown_menu_with_anchor(anchor, move |mut menu, _window, cx| { ... }).into_any_element()`。
- 菜单回调中从捕获的 `Entity<ThemeSettings>` 重新读取当前偏好（`settings.read(cx).preference()`，回调的 `cx: &mut Context<PopupMenu>` 可解引用为 `App`），遍历 `ThemePreference::ALL`，每项：
  ```rust
  menu = menu.item(
      PopupMenuItem::new(preference.label())
          .checked(preference == current)
          .on_click(move |_, window, cx| {
              settings.update(cx, |settings, cx| {
                  settings.set(preference, window, cx)
              });
          }),
  );
  ```
- 需要导入 trait：`gpui_kit::component::{Sizable, button::ButtonVariants, menu::DropdownMenu, menu::PopupMenuItem}`；`Anchor`、`AnyElement`、`App`、`ElementId`、`Entity`、`IntoElement` 来自 `gpui_kit`。

- [ ] **Step 4: 编译并运行测试**

Run: `cargo fmt --all; cargo check -p cloudnotes --all-targets; cargo test -p cloudnotes`
Expected: `cargo check` 无 error / warning；主题测试 6 个通过，凭据测试 1 个通过。

- [ ] **Step 5: 提交**

```powershell
git add Cargo.toml Cargo.lock crates/cloudnotes/Cargo.toml crates/cloudnotes/src/theme.rs
git commit -m "feat: add ThemeSettings entity and theme switcher"
```

---

### Task 3: 接入 AppView、登录页、笔记页并更新 README

**Files:**
- Modify: `crates/cloudnotes/src/app.rs`
- Modify: `crates/cloudnotes/src/login_view.rs`
- Modify: `crates/cloudnotes/src/notes_view.rs`
- Modify: `README.md`

**Interfaces:**
- Consumes: Task 2 的 `ThemeSettings`、`theme_switcher`。
- Produces（新构造函数签名）:
  - `AppView::new(window: &mut Window, cx: &mut Context<Self>) -> Self`（签名不变）
  - `LoginView::new(window: &mut Window, cx: &mut Context<Self>, theme_settings: Entity<ThemeSettings>, message: Option<String>) -> Self`
  - `NotesView::new(client: Arc<CloudNotesClient>, theme_settings: Entity<ThemeSettings>, window: &mut Window, cx: &mut Context<Self>) -> Self`

- [ ] **Step 1: 修改 `AppView`**

- 字段：新增 `theme_settings: Entity<ThemeSettings>` 与 `_appearance_subscription: Subscription`；保留 `_subscriptions: Vec<Subscription>` 仅存屏幕订阅（`enter_notes` / `show_login` 仍只替换它）。
- `AppView::new`：
  ```rust
  let theme_settings = cx.new(|cx| ThemeSettings::new(window, cx));
  ```
  把它克隆传入 `create_login_screen` / `create_notes_screen`；创建 `let appearance_subscription = cx.observe_window_appearance(window, |this, window, cx| { this.theme_settings.update(cx, |settings, cx| settings.sync_with_system(window, cx)); });`，存入 `_appearance_subscription`。
- `create_login_screen` 增加 `theme_settings: Entity<ThemeSettings>` 参数并传给 `LoginView::new(window, cx, theme_settings, message)`。
- `create_notes_screen` 与 `enter_notes` 增加 `theme_settings` 参数并传给 `NotesView::new(client, theme_settings, window, cx)`；`enter_notes` 用 `self.theme_settings.clone()`。
- `show_login` 用 `self.theme_settings.clone()`。

- [ ] **Step 2: 修改 `LoginView`**

- 新增字段 `theme_settings: Entity<ThemeSettings>`，`new` 按上面的签名保存。
- 根元素 `v_flex()` 增加 `.relative()`，并在末尾（消息/面板之后均可）追加：
  ```rust
  .child(
      div()
          .absolute()
          .top_4()
          .right_4()
          .child(theme_switcher(
              "login-theme",
              &self.theme_settings,
              gpui_kit::Anchor::TopRight,
              cx,
          )),
  )
  ```
- 导入 `crate::theme::{ThemeSettings, theme_switcher}`。

- [ ] **Step 3: 修改 `NotesView`**

- 新增字段 `theme_settings: Entity<ThemeSettings>`，`new` 按上面的签名保存。
- `render_sidebar` 底部（原「退出登录」所在容器）改为一行：
  ```rust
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
              gpui_kit::Anchor::BottomLeft,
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
  ```
- 导入 `crate::theme::{ThemeSettings, theme_switcher}`。

- [ ] **Step 4: 更新 README**

在「功能」列表新增一条：外观支持浅色、深色、跟随系统（默认跟随系统），可在登录页右上角或笔记页左侧栏底部切换，选择保存在 `%APPDATA%\cloudnotes\settings.json`。

- [ ] **Step 5: 全量检查**

Run: `cargo fmt --all; cargo test --workspace; cargo check --workspace --all-targets`
Expected: `notes-core` 22 个测试通过、`cloudnotes` 7 个测试通过（6 主题 + 1 凭据），`cargo check` 无 warning。

- [ ] **Step 6: 提交**

```powershell
git add crates/cloudnotes/src/app.rs crates/cloudnotes/src/login_view.rs crates/cloudnotes/src/notes_view.rs README.md
git commit -m "feat: wire theme switching into login and notes views"
```

---

### Task 4: 发布构建与本机实测

**Files:**
- 构建产物：`D:\app\cloudnotes.exe`（不提交）
- 可能修复：按实测结果回改 Task 2/3 涉及的源码（如菜单锚点方向、侧栏按钮宽度导致换行）

- [ ] **Step 1: Release 构建并安装**

Run: `cargo build --release -p cloudnotes; Copy-Item target\release\cloudnotes.exe D:\app\cloudnotes.exe -Force`
Expected: 构建无 error / warning；`D:\app\cloudnotes.exe` 哈希与 `target\release\cloudnotes.exe` 一致且 PE subsystem 为 2（GUI）。

- [ ] **Step 2: 实测登录页**

启动 `D:\app\cloudnotes.exe`（未登录状态），检查：
- 右上角显示外观按钮（默认「跟随系统」），窗口居中布局未偏移；
- 依次切换 浅色 / 深色 / 跟随系统：背景、文字、边框、提示色随之变化；菜单当前项有勾选；Windows 标题栏深浅色与选择一致；
- 二维码保持黑白两色，仍可正常显示；
- `%APPDATA%\cloudnotes\settings.json` 内容为 `{ "theme": "<选择>" }`；
- 关闭并重新启动，恢复上次选择。
Expected: 全部符合；有偏差则调整锚点/样式后重新构建。

- [ ] **Step 3: 实测笔记页与跟随系统**

登录后（或使用有效会话）检查：
- 左侧栏底部一行同时容纳外观按钮与「退出登录」，不换行不溢出；
- 三种模式下列表、搜索框、编辑器、只读提示、侧栏等对比度正常；
- 在「跟随系统」下切换 Windows 系统深浅色：界面实时变化，标题栏同步；
- 在「浅色」或「深色」下切换 Windows 系统主题：界面保持用户选择，标题栏在下一帧回到应用主题；
- 在二维码展示期间切换主题：二维码不重新获取、轮询不中断；
- 登录页 ↔ 笔记页切换后，跟随系统仍然生效。
Expected: 全部符合。

- [ ] **Step 4: 清理本机测试痕迹（保留用户主动保存的主题选择）**

不提交任何会话/Cookie 文件；如创建了临时会话或配置备份，验证后删除。

- [ ] **Step 5: 推送**

Run: `git push origin main; git status --short; git log --oneline -5`
Expected: 推送成功，工作区干净。
