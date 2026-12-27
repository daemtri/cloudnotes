# 主题模式（浅色 / 深色 / 跟随系统）设计

日期：2026-12-27
状态：已确认，待实现

## 背景与目标

`cloudnotes` 目前固定使用 gpui-kit 默认浅色主题。需要支持浅色、深色、跟随系统三种模式，用户可手动切换，选择在本机持久化，跟随系统时随 Windows 主题变化实时生效。

## 非目标

- 不改动笔记业务布局与交互
- 不实现自定义标题栏
- 不新增其他设置项

## 用户体验

- 外观入口是同一个紧凑下拉按钮，显示当前模式图标与文字：
  - 浅色：`Sun` 图标 +「浅色」
  - 深色：`Moon` 图标 +「深色」
  - 跟随系统：`Monitor` 图标 +「跟随系统」
- 按钮为 ghost 小号按钮，带 tooltip「切换外观」；点击展开菜单，三项（浅色 / 深色 / 跟随系统）中当前项带勾选。
- 入口位置：
  - 登录页右上角（绝对定位，不影响居中布局），未登录时也可切换
  - 笔记页左侧栏底部，与「退出登录」同一行
- 默认模式为「跟随系统」。切换后立即生效并写盘，重启后恢复。
- 二维码保持固定黑白（属于数据内容），其余界面颜色全部来自 `cx.theme()` 语义 token，自动适配深浅色。
- 系统主题变化时：模式为「跟随系统」则立即跟随；为浅色/深色则保持用户选择不变。
- Windows 原生标题栏与内容主题保持一致：切换主题时通过 DWM 设置深色标题栏。

## 架构

新增模块 `crates/cloudnotes/src/theme.rs`，包含三部分。

### 1. 偏好与持久化

```rust
pub enum ThemePreference {
    Light,
    Dark,
    System, // 默认
}
```

- 序列化为小写字符串：`"light"` / `"dark"` / `"system"`。
- 配置文件：`%APPDATA%\cloudnotes\settings.json`，格式 `{ "theme": "system" }`。
- 读取时文件缺失、JSON 无效或字段值未知一律回退 `System`。
- 写入时自动创建父目录；写入失败不影响本次会话内切换（仅记录到 stderr）。
- 提供纯函数 `load_from(path)` / `save_to(path, preference)`，便于单测。

### 2. ThemeSettings 实体

`ThemeSettings` 是 GPUI `Entity`，由 `AppView` 在启动时创建一次，并克隆传给 `LoginView` 与 `NotesView`。

- `new(window, cx)`：读取持久化偏好并应用主题。
- `set(preference, window, cx)`：更新偏好、写盘、应用主题并同步标题栏；写盘失败不阻止切换。
- `sync_with_system(window, cx)`：仅当偏好为 `System` 时重新按系统外观应用主题。
- 应用逻辑：
  - `Light` / `Dark` → `Theme::change(ThemeMode::Light / Dark, Some(window), cx)`
  - `System` → `Theme::sync_system_appearance(Some(window), cx)`
- Windows 标题栏：在 `#[cfg(target_os = "windows")]` 下用 `raw-window-handle` 取 `HWND`，调用 `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)`，值取当前生效主题是否深色；非 Windows 为空实现。系统外观变化导致固定模式被系统覆盖标题栏时，在下一帧重新断言当前主题。

### 3. 外观按钮 `theme_switcher`

- 输入：`ElementId`、`&Entity<ThemeSettings>`、`&App`。
- 读取当前偏好生成图标、文字与菜单勾选状态。
- 菜单项点击时调用 `ThemeSettings::set(preference, window, cx)`。

## 接线

- `AppView`：
  - `new` 中创建 `ThemeSettings`，保存为字段并传入 `LoginView::new`、`NotesView::new`。
  - 用 `cx.observe_window_appearance` 监听外观变化：调用 `ThemeSettings::sync_with_system`；固定模式时重新同步标题栏。
  - 外观订阅保存在独立字段，不随屏幕切换（登录页 ↔ 笔记页）被覆盖。
- `LoginView`：保存 `Entity<ThemeSettings>`，根容器 `relative()`，右上角放置 `theme_switcher("login-theme", ...)`。
- `NotesView`：保存 `Entity<ThemeSettings>`，侧栏底部改为一行 `h_flex`，放 `theme_switcher("sidebar-theme", ...)` 与「退出登录」按钮。

## 文件变更

- 新增 `crates/cloudnotes/src/theme.rs`
- 修改 `crates/cloudnotes/src/main.rs`（`mod theme;`）
- 修改 `crates/cloudnotes/src/app.rs`、`login_view.rs`、`notes_view.rs`
- 修改 `crates/cloudnotes/Cargo.toml`、`Cargo.toml`（新增 `raw-window-handle = "0.6"`、`windows-sys` 仅 Windows 需要的 features：`Win32_Foundation`、`Win32_Graphics_Dwm`）
- 修改 `README.md`（外观说明与配置文件路径）

## 测试与验证

单元测试（`theme.rs`）：

- 默认偏好为 `System`
- 三种偏好的 serde 序列化/反序列化
- 未知字段值、无效 JSON、缺失文件回退 `System`
- 临时目录 `save_to` / `load_from` 往返
- 偏好 + 系统外观 → 目标主题模式映射（浅色、深色、跟随系统亮/暗）

运行验证：

- `cargo test --workspace` 全部通过，`cargo check --workspace --all-targets` 无警告
- release 构建并复制到 `D:\app\cloudnotes.exe`
- 本机实测：
  - 三种模式切换后界面与标题栏同步变化
  - 重启后保持上次选择
  - 系统在浅色/深色间切换时，「跟随系统」实时变化，「浅色」「深色」保持不变
  - 登录页与笔记页的外观入口均可用

## 已知限制

- 原生菜单等系统级控件跟随 Windows 系统主题，不受应用内手动选择影响。
