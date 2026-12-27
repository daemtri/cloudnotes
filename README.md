# 云空间备忘录（cloudnotes）

基于华为云空间 Web API 的原生 Windows 桌面备忘录客户端，使用 Rust + gpui-kit 1.1 + gpui-webview 1.1 实现。

接口分析见 [docs/huawei-cloud-notes-api.md](docs/huawei-cloud-notes-api.md)。

## 功能

- 内嵌 WebView 打开华为云空间登录页，扫码登录后自动读取 Cookie 并进入笔记列表
- 会话保存在 Windows 凭据管理器（由 DPAPI 保护）；登录过期（401 / 被踢下线）自动回到登录页
- 三栏布局：左侧分类（全部笔记、我的收藏、各分类、未分类 + 数量），中间笔记列表（搜索、新建、收藏标记），右侧标题/正文编辑
- 读取全部笔记，支持本地搜索与分类筛选；按置顶、修改时间排序
- 纯文本笔记的新建、编辑、保存、删除（软删 + 彻底删除，带确认）
- 兼容旧笔记的三种正文存储：`content.content`、`html_content`、`data10.contentJson`
- 含语音、附件、网页卡片、待办或富文本的笔记以只读方式展示，避免破坏未识别字段
- 空状态、加载、错误、只读、未保存、已保存、只读提示等状态

## 快捷键

| 快捷键 | 动作 |
| --- | --- |
| `Ctrl+N` | 新建笔记 |
| `Ctrl+S` | 保存当前笔记 |
| `Ctrl+R` | 刷新列表 |

## 构建与运行

需要 Rust（edition 2024）与 Windows WebView2 Runtime（Windows 11 自带）。

```powershell
cargo run -p cloudnotes
```

首次启动显示登录页，在登录页切换到「扫码登录」后用华为手机扫码即可；之后启动会直接进入备忘录。仓库根目录：

```
crates/
  notes-core/    API 客户端、Cookie/CSRF 状态、笔记模型、正文解析与构造（可单测）
  cloudnotes/    gpui-kit 界面：登录 WebView、三栏备忘录界面、凭据存储
docs/            华为云空间备忘录 API 分析
```

## 测试

```powershell
cargo test -p cloudnotes-core   # 19 个单元测试：正文格式、Cookie/CSRF、响应映射、排序/筛选模型
cargo test -p cloudnotes        # 含 Windows 凭据管理器存取往返测试
```

### 开发调试会话

设置 `CLOUDNOTES_SESSION_FILE` 指向包含 `Session` JSON 的文件可跳过登录页（仅用于本地测试，不要提交会话文件）：

```json
{ "cookies": { "loginID": "...", "token": "...", "userId": "...", "JSESSIONID": "...", "CSRFToken": "...", "shareToken": "..." } }
```

## 已知限制

- 仅支持笔记（备忘录），不支持待办（task）、分类增删改、回收站/恢复、置顶、附件上传/下载
- 不修改富文本/语音/附件/待办笔记；它们只读展示
- 新建笔记会落到当前选中的分类（全部笔记/未分类时归入未分类）
- 私有 Web API 可能随华为前端更新而变化；建议仅个人自用
