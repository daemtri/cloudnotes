# 华为云空间备忘录 API 分析

分析对象：`https://cloud.huawei.com/` → 备忘录（笔记 / 待办）
前端版本：`17.1.0.300`（`/home` → `#/notepad/...`）
分析方式：浏览器登录态抓包 + 前端 JS 静态分析 + 用提取出的 Cookie/请求头直接调用接口验证。

## 0. 结论摘要

- 所有接口都在 `https://cloud.huawei.com` 下，全部为 `POST` + `Content-Type: application/json;charset=UTF-8`。
- 鉴权依赖浏览器 Cookie；**读接口最少只需要 `loginID` + `token` 两个 Cookie**。
- 写接口需要带 `CSRFToken` 请求头（值为 `shareToken`/`CSRFToken` Cookie），且**每次写操作响应会下发新的 `csrftoken` 响应头**，必须更新后再发下一次请求。
- 笔记列表一次性返回全部笔记（当前账号 68 条、约 445 KB JSON），分类/收藏/回收站/搜索都是前端在本地过滤。
- 已实测通过：标签列表、笔记列表、笔记详情、**创建、更新、软删除、硬删除**。测试笔记已彻底清理，笔记数恢复为 68。
- 待办（task）接口和部分标签写接口只做了 JS 静态提取，未实际写入验证（账号当前没有待办）。

---

## 1. 会话与鉴权

### 1.1 Cookie

登录后浏览器访问 `cloud.huawei.com` 会带 20+ 个 Cookie，完整列表：

```
HW_id_hicloudportal_2_cloud_huawei_com, HW_idts_..., HW_idn_..., HW_idvc_..., HW_refts_..., HW_viewts_...,
HWWAFSESTIME, HWWAFSESID, needActive, cplang, isLogin, loginSecLevel, functionSupport,
webOfficeEditToken, CASLOGINSITE, LOGINACCSITE, HuaweiID_CAS_ISCASLOGIN, siteID,
loginID, token, userId, JSESSIONID, CSRFToken, shareToken
```

最小 Cookie 组合实测（读接口 `/notepad/notetag/query`）：

| 发送的 Cookie | 结果 |
| --- | --- |
| 全部 Cookie | 200，正常 JSON |
| `loginID` + `token` | 200，正常 JSON |
| `loginID` + `token` + `userId` + `JSESSIONID` | 200，正常 JSON |
| 仅 `loginID` / 仅 `token` / 仅 `userId` / 仅 `CSRFToken`+`shareToken` | 返回登录页 HTML，不是 JSON |
| 无 Cookie | 401，空响应体 |

注意：`loginID`、`token`、`userId`、`JSESSIONID` 是 HttpOnly，`document.cookie` 读不到；原生客户端可通过第 7 节的二维码登录接口直接获取完整会话 Cookie（本仓库的 `notes-core::QrLoginFlow` 已实现），也可以从浏览器复制完整 `Cookie` 头。

### 1.2 请求头（写接口推荐全带）

```
Content-Type: application/json;charset=UTF-8
Accept: application/json, text/plain, */*
Cache-Control: no-cache
Cookie: loginID=...; token=...; userId=...; JSESSIONID=...; CSRFToken=...; shareToken=...
CSRFToken: <shareToken Cookie 的值 / 最近一次响应头 csrftoken>
userId: <userId Cookie 的值>
x-hw-device-category: Web
x-hw-device-type: 7
x-hw-client-mode: frontend
x-hw-os-brand: Web
x-hw-app-brand-id: 1
x-hw-account-brand-id: 0
x-hw-device-brand: HUAWEI
x-hw-device-manufacturer: HUAWEI
x-hw-device-id: <任意/浏览器抓到的值>
DNT: 1
Origin: https://cloud.huawei.com
Referer: https://cloud.huawei.com/home
```

实测读接口只带 `Content-Type` + `Cookie` 即可；写接口按上表携带后全部成功。

### 1.3 CSRFToken 轮换

- 前端请求拦截器：`CSRFToken` 头 = 读 `shareToken` Cookie。
- 响应拦截器：如果响应头有 `csrftoken`，就更新本地 `shareToken` 和 `CSRFToken` Cookie。
- 实测：`note/create`、`note/update`、`note/delete`、`note/hardDeleteNote` 的响应头都带新的 `csrftoken`，并带 `Set-Cookie: CSRFToken=...`。
- 客户端必须：读响应头 `csrftoken`（大小写不敏感）→ 更新 CookieJar 中 `CSRFToken` 和 `shareToken` → 下一请求使用新值。
- 若写请求返回 **HTTP 200 且响应体为空、无 `csrftoken` 头**，说明当前 `CSRFToken` 已失效（例如重启后仍使用上次登录时的旧值）。`GET https://cloud.huawei.com/home`（带当前 Cookie）会返回新的 `csrftoken` 响应头和 `Set-Cookie: CSRFToken=...`，更新后重试原请求即可成功（`CloudNotesClient` 已自动处理一次刷新重试）。

### 1.4 traceId

每个请求体都带 `traceId`，格式：

```
{prefix}_02_{unix 秒}_{8 位随机数字}
# 例：03131_02_1798367235_27882571
```

JS 实现里的随机数字：`for (i=0;i<8;i++) t += 1 + Math.round(8*Math.random())`（得到 1~9 的数字串）。

| 操作 | traceId 前缀 |
| --- | --- |
| note/query、note/create、simplenote/query、sync、task/query、note/updateStickyStatus | `03131` |
| task/create | `03132` |
| note/update、note/resumeNote、task/update、task/resumeTask | `03133` |
| note/delete、note/hardDeleteNote、note/clearNote、task/delete、task/hardDeleteTask | `03134` |
| notetag/query | `03135` |
| notetag/create | `03136` |
| notetag/update | `03137` |
| notetag/delete | `03138` |
| note/etags、notetag/etags | `03139` |

服务端看起来不严格校验 traceId，但建议按上表生成。

### 1.5 响应结构与错误

成功：

```json
{ "Result": { "code": "0", "desc": "success" } }
```

常见业务字段：`Result.code`、`rspInfo`、`startCursor`、`needSync`、`discardList`。

需要处理的特殊情况：

- `HTTP 401` + 空 body：Cookie 失效/缺失，需要重新登录。
- `HTTP 200` + `{"Result":{"code":"0","desc":"Resource not found"}}`：查询已删除/不存在的笔记（注意 code 仍是 `"0"`）。
- `Result.code == "1001"`（或 `result.code`/`Result.code`）：账号在其他设备登录，被踢下线。
- `Result.code` 以 `4036` 结尾：配额/切换提示（前端 `cutOverTipsFromBackEnd`）。
- 每次响应如果带 `Set-Cookie`，应写回 CookieJar（常见是 `JSESSIONID`、写操作时的 `CSRFToken`）。

---

## 2. 数据模型

### 2.1 笔记列表项（`/notepad/simplenote/query`）

```json
{
  "guid": "Fgm1uRXST1e_X97AIaJlBY4vFHDi3k9bv",
  "uuid": "6fb3a9fd$c480$46de$b923$86c887916831",
  "luid": "",
  "kind": "note",
  "etag": "2",
  "status": 2,
  "modified": 0,
  "recycleTime": 0,
  "expireTime": 0,
  "data": "{\"created\":...,\"modified\":...,\"title\":\"标题\\n正文预览\",\"tag_id\":\"...\",\"favorite\":0,\"delete_flag\":0,\"has_todo\":0,\"has_attachment\":0,\"first_attach_name\":\"\",\"version\":\"69\",\"data5\":\"...\",\"data10\":\"...\",\"data6\":\"0\",\"data3\":\"\",\"data7\":\"\",\"data8\":\"\",\"data9\":\"\",\"fold_id\":0,\"is_lunar\":0,\"need_reminded\":0,\"uuid\":\"...\",\"guid\":\"...\"}"
}
```

- `data` 是 JSON **字符串**，需要二次 `JSON.parse`。
- `kind`：`note`（旧格式/接口创建的笔记）或 `newnote`（新版客户端创建的笔记，可能带音频/富文本）。查详情、更新、删除时原样传回该 `kind`。
- `title`：`标题\n正文预览`（列表显示用），真正标题在 `data5.data1`。
- `data5`：JSON 字符串，常见字段 `{data1: 标题, data2: "edit"|"auto", data3: 附件JSON, data4: 背景风格("1"默认), data5..data9: 预留, data8: ...}`。
- `data6`：`"1"` 表示置顶（草稿/置顶状态，`updateStickyStatus` 使用）。
- `favorite`：1 = 收藏。
- `delete_flag`：0 正常；删除后由前端展示在回收站（当前账号页面未开启回收站入口）。
- `tag_id`：所属分类的 `uuid`；空字符串 = 未分类。
- `etag`：版本号，更新/删除时必传。
- `guid`：服务端笔记主键（接口创建时请求里的 `newNote...` 是临时 guid，响应返回服务端 guid）。
- `uuid`：笔记内容 uuid，用于删除请求。
- `luid`：旧版/同步用，可能为空。
- `status`：列表中正常笔记为 2；创建/更新响应里常见 0。

### 2.2 笔记详情（`/notepad/note/query`）

顶层：

```json
{
  "needSync": 0,
  "rspInfo": {
    "attachments": [],
    "data": "<JSON 字符串>",
    "etag": "2",
    "expireTime": 0,
    "guid": "...",
    "kind": "note",
    "luid": "...",
    "noteEtag": "",
    "noteGuid": "",
    "recycleTime": 0,
    "simpleNote": "",
    "status": 2,
    "uuid": ""
  },
  "Result": { "code": "0", "desc": "success" }
}
```

`rspInfo.data` 解析后：

```json
{
  "guid": "newNote... 或服务端 guid",
  "simpleNote": "",
  "fileList": [],
  "content": {
    "filedir": "", "delete_flag": 0, "fold_id": 0, "is_lunar": 0, "need_reminded": 0,
    "prefix_uuid": "6fb3a9fd$c480$46de$b923$86c887916831",
    "unstruct_uuid": "C828ddece18914032b0b48f7d76014a21",
    "created": 1798367689938,
    "modified": 1798367690789,
    "tag_id": "",
    "favorite": 0,
    "has_todo": 0,
    "has_attachment": 0,
    "first_attach_name": "",
    "remind_id": "",
    "version": "12",
    "data3": "", "data6": "0", "data7": "", "data8": "", "data9": "",
    "unstructure": "[]",
    "data5": "{\"data1\":\"标题\",\"data2\":\"edit\",\"data4\":\"1\"}",
    "data10": "{\"contentJson\":\"...\", ...}",
    "content": "Text|正文第一行<>><><<<Text|正文第二行",
    "html_content": "<note><element type=\"Text\"><hw_font size =\"1.0\">标题</hw_font></element><element type=\"Text\">正文第一行</element></note>",
    "title": "标题\n正文第一行\n正文第二行",
    "mContentText": "", "mHtmlContent": "",
    "mContentData1": "", "mContentData2": "", "mContentData3": "", "mContentData4": "", "mContentData5": "",
    "mContentType": 0
  },
  "currentNotePadVersion": "334e-1798367690789-32037"
}
```

`currentNotePadVersion` 可能不存在（旧笔记），格式与创建新笔记时的版本号相同：

```
4位十六进制随机 + "-" + 毫秒时间戳 + "-" + 5位随机数字
例：334e-1798367690789-32037
```

### 2.3 正文的三种存储格式（读取时要兼容）

同一个 `content` 对象里，正文可能出现在 3 个位置，按优先级解析：

1. `content.content`（经典纯文本行格式）
   - 行分隔符：`<>><><<<`
   - 每行：`LineType|内容`
     - `Text|文本`
     - `Bullet|1文本` / `Bullet|0文本`（1 完成 / 0 未完成）
     - `Attachment|路径`、`Video|路径`、`Audio|路径`、`File|路径`
   - 例：`Text|第一行<>><><<<Text|第二行`
   - 注意：标题通常不在 `content` 中，而在 `data5.data1`；`html_content` 第一个元素是标题。

2. `content.html_content`（HTML 风格；有些旧笔记 `content` 为空，正文只在这里）
   - 结构：`<note><element type="Text"><hw_font size ="1.0">标题</hw_font></element><element type="Text">正文</element>...</note>`
   - 特殊字符用 `&nbsp;`、数字实体（如 `&#30465;`）编码。
   - 空笔记常是 `<note></note>` 或 `<note><element type="Text"><hw_font size ="1.0"></hw_font></element></note>`。

3. `content.data10` 里的 `contentJson`（新版富文本，`kind = newnote` 常见）
   - `data10` 是 JSON 字符串；解析后 `contentJson` 还是 JSON 字符串（数组）。
   - 数组元素类似：

     ```json
     {
       "_content": "文本内容",
       "_isBold": true, "_isItalics": false, "_isUnderLine": false, "_isDeleteLine": false,
       "_fontSize": "16", "_fontFamily": "", "_backgroundColor": "#00000000",
       "_paraTitleType": 1, "_alignStatus": "left", "_style": "...",
       "_level": 0, "_order": 0, "_isCheck": false, "_isLineThrough": false,
       "_id": "...", "_changeTimes": 1, "_type": "...", "_componentId": "...", "_scheduleInfo": "..."
     }
     ```

   - 纯文本客户端可拼接所有 `_content`；带 `_componentId`/`_scheduleInfo` 的可能是卡片/附件，需要忽略。

标题获取：优先 `JSON.parse(content.data5).data1`；如果为空，取 `content.title` 的第一行。

### 2.4 分类（notetag）

`/notepad/notetag/query` 返回：

```json
{
  "rspInfo": {
    "noteList": [ { "guid": "...", "etag": "...", "data": "{\"content\":{...}}" } ],
    "backLoglist": [ ... ]
  },
  "startCursor": "26372",
  "Result": { "code": "0", "desc": "success" }
}
```

- `noteList`：笔记分类
  - `type: 0` 系统未分类（`name: "sys-def-Untagged"`，界面显示“未分类”，`uuid` 如 `03141cec$...`）
  - `type: 1` 系统默认分类：`sys-def-work`(工作)、`sys-def-life`(生活)、`sys-def-personal`(个人)、`sys-def-travel`(旅游)
  - `type: 2` 自定义分类（如“通话摘要”）
- `backLoglist`：待办分类，`type: 3`（如 购物、个人、工作）
- 分类内部结构：`data` 是 JSON 字符串，解析后 `content`：`{name, type, uuid, color, user_order, delete_flag, version, create_time, last_update_time, sort_key, guid, data1, data2, data3...}`
- `data3` 里有 `{mFolderName, mFolderUuid, mLastModifiedTime, mTagName}`，如 `sys-def-My_notes` / `sys-def-My_todos`。
- 颜色：`#ffff5848`、`#ff8a2be2` 等（`#` + alpha + RGB 的 8 位形式）。

---

## 3. 核心接口（已实测）

统一前缀：`POST https://cloud.huawei.com`

### 3.1 分类列表 `/notepad/notetag/query`

请求：

```json
{ "index": 0, "traceId": "03135_02_1798367235_27937352" }
```

响应：见 2.4；`startCursor` 作为后续请求的游标初值。

### 3.2 笔记列表 `/notepad/simplenote/query`

首次全量：

```json
{ "index": 0, "status": 0, "guids": "", "traceId": "03131_02_1798367235_23432673" }
```

响应：

```json
{
  "startCursor": "26372",
  "rspInfo": {
    "taskList": [],
    "discardList": [],
    "noteList": [ /* 2.1 的列表项 */ ]
  },
  "Result": { "code": "0", "desc": "success" }
}
```

增量/指定 guid（同步流程里使用）：

```json
{
  "discardList": [],
  "noteGuids": "guid1,guid2",
  "newNoteGuids": "guid3",
  "taskGuids": "",
  "status": 0,
  "traceId": "03131_02_..."
}
```

说明：

- `index` 曾用于分页，但当前实现首次请求 `index:0` 一次返回全部（68 条 445 KB）。
- `status:0` 为正常状态。
- 返回的 `noteList` 顺序大致按置顶 + 修改时间排序，界面上的“全部笔记/收藏/回收站/分类/搜索”都是前端基于这份数据过滤。

### 3.3 笔记详情 `/notepad/note/query`

请求：

```json
{
  "ctagNoteInfo": "",
  "startCursor": "26372",
  "guid": "<列表项 guid>",
  "kind": "note",
  "traceId": "03131_02_..."
}
```

`kind` 用列表项的 `kind`（`note` / `newnote`）。响应见 2.2。

不存在的笔记：

```json
{ "Result": { "code": "0", "desc": "Resource not found" } }
```

### 3.4 创建笔记 `/notepad/note/create`

请求的关键格式（`reqInfo.data` 是**字符串**，`guid` 用临时 `newNote...`）：

```json
{
  "reqInfo": {
    "kind": "note",
    "data": "{\"guid\":\"newNote5f91-1798367689938-28631\",\"simpleNote\":\"\",\"fileList\":[],\"content\":{...}}",
    "simpleNote": ""
  },
  "ctagNoteInfo": "",
  "ctagNoteTag": "",
  "startCursor": "26372",
  "guid": "newNote5f91-1798367689938-28631",
  "traceId": "03131_02_..."
}
```

`reqInfo.data` 解析后的对象（已验证的原样结构）：

```json
{
  "guid": "newNote5f91-1798367689938-28631",
  "simpleNote": "",
  "fileList": [],
  "content": {
    "filedir": "", "delete_flag": 0, "fold_id": 0, "is_lunar": 0, "need_reminded": 0,
    "prefix_uuid": "", "unstruct_uuid": "",
    "created": 1798367689938,
    "data6": "0",
    "data5": "{\"data1\":\"标题\",\"data2\":\"edit\",\"data4\":\"1\"}",
    "content": "Text|正文第一行<>><><<<Text|正文第二行",
    "html_content": "<note><element type=\"Text\"><hw_font size =\"1.0\">标题</hw_font></element><element type=\"Text\">正文第一行</element></note>",
    "title": "标题\n正文第一行\n正文第二行",
    "favorite": 0, "has_todo": 0, "tag_id": "", "first_attach_name": "", "has_attachment": 0,
    "modified": 1798367689938,
    "unstructure": "[]",
    "version": "12",
    "data3": ""
  }
}
```

实测响应：

```json
{
  "needSync": 0,
  "startCursor": "26373",
  "rspInfo": {
    "attachments": [],
    "data": "",
    "etag": "0",
    "expireTime": 0,
    "guid": "Fgm1uRXST1e_X97AIaJlBY4vFHDi3k9bv",
    "kind": "note",
    "luid": "C828ddece18914032b0b48f7d76014a21",
    "noteEtag": "",
    "noteGuid": "",
    "recycleTime": 0,
    "simpleNote": "",
    "status": 0,
    "uuid": "6fb3a9fd$c480$46de$b923$86c887916831"
  },
  "Result": { "code": "0", "desc": "success" }
}
```

要点：

- 临时 guid 规则：`"newNote" + 4位hex + "-" + Date.now() + "-" + 5位随机数字`（与 `currentNotePadVersion` 同格式）。
- 服务端响应 `rspInfo.guid` 是最终 guid，`uuid`/`luid` 也是服务端生成的。
- 响应带新的 `csrftoken` 头，并推进 `startCursor`（26372 → 26373）。
- 创建后立刻 `simplenote/query` 能看到新笔记，`etag` 变为 `"1"`；详情里 `content.prefix_uuid` 会被服务端替换为笔记 uuid，`content.unstruct_uuid` 为 luid。
- 详情里 `data.guid` 仍是临时 `newNote...`，这是服务端保存的原值；不影响后续更新（更新时 `reqInfo.guid` 用服务端 guid）。

### 3.5 更新笔记 `/notepad/note/update`

请求：

```json
{
  "reqInfo": {
    "data": "<更新后的 rspInfo.data JSON 字符串>",
    "guid": "<服务端 guid>",
    "etag": "<最新 etag>",
    "simpleNote": "",
    "kind": "note"
  },
  "ctagNoteInfo": "",
  "ctagNoteTag": "",
  "startCursor": "26373",
  "traceId": "03133_02_..."
}
```

做法（已验证）：

1. 从 `note/query` 拿 `rspInfo.data`，解析为对象；
2. 修改 `content` 里的 `title` / `content` / `html_content` / `data5` / `modified` 等；
3. 生成新的 `currentNotePadVersion` 写到对象上；
4. `JSON.stringify` 后放进 `reqInfo.data`；
5. `reqInfo.etag` 用列表或详情中最新的 `etag`（更新前 etag 为 `"1"`，响应返回新 `etag: "2"`）。

实测响应：

```json
{
  "needSync": 0,
  "startCursor": "26374",
  "rspInfo": {
    "attachments": [], "data": "", "etag": "2", "expireTime": 0,
    "guid": "Fgm1uRXST1e_X97AIaJlBY4vFHDi3k9bv", "kind": "note",
    "luid": "", "noteEtag": "", "noteGuid": "", "recycleTime": 0,
    "simpleNote": "", "status": 0, "uuid": ""
  },
  "Result": { "code": "0", "desc": "success" }
}
```

- 更新后列表项标题立即变化，详情内容一致。
- 返回新的 `csrftoken`。
- 如果编辑旧笔记，不要丢掉 `content` 中不认识的字段（附件、data10、data3 等），整体保留再改文本字段最安全。

### 3.6 软删除 `/notepad/note/delete`

请求：

```json
{
  "ctagNoteInfo": "",
  "ctagNoteTag": "",
  "startCursor": "26373",
  "notepadInfoList": [
    {
      "simpleNote": "",
      "etag": "2",
      "uuid": "6fb3a9fd$c480$46de$b923$86c887916831",
      "guid": "Fgm1uRXST1e_X97AIaJlBY4vFHDi3k9bv",
      "kind": "note"
    }
  ],
  "traceId": "03134_02_..."
}
```

实测响应：

```json
{
  "guids": "Fgm1uRXST1e_X97AIaJlBY4vFHDi3k9bv",
  "needSync": 1,
  "startCursor": "26375",
  "discardList": [
    {
      "data": "", "guid": "Fgm1uRXST1e_X97AIaJlBY4vFHDi3k9bv", "kind": "note",
      "luid": "", "noteGuid": "", "props": null, "simpleData": "",
      "status": 0, "uuid": "6fb3a9fd$c480$46de$b923$86c887916831"
    }
  ],
  "Result": { "code": "0", "desc": "success" }
}
```

- 软删后立刻全量查询，笔记从列表消失（68 → 68，不含测试笔记）。
- 响应带新的 `csrftoken`。
- 前端在 `notepadRecycleBinOnSwitch` 开启时还会在 item 里带 `data: JSON.stringify(整个笔记对象)`。

### 3.7 硬删除 `/notepad/note/hardDeleteNote`

请求：

```json
{
  "ctagNoteInfo": "",
  "ctagNoteTag": "",
  "startCursor": "26373",
  "discardList": [],
  "notepadInfoList": [
    { "guid": "Fgm1uRXST1e_X97AIaJlBY4vFHDi3k9bv", "uuid": "6fb3a9fd$c480$46de$b923$86c887916831", "kind": "note" }
  ],
  "traceId": "03134_02_..."
}
```

实测响应：

```json
{
  "needSync": 1,
  "startCursor": "26375",
  "discardList": [
    {
      "data": "", "guid": "Fgm1uRXST1e_X97AIaJlBY4vFHDi3k9bv", "kind": "note",
      "luid": "", "noteGuid": "", "props": null, "simpleData": "",
      "status": 0, "uuid": "6fb3a9fd$c480$46de$b923$86c887916831"
    }
  ],
  "Result": { "code": "0", "desc": "success" }
}
```

- 删除后再次 `note/query` 返回 `{"Result":{"code":"0","desc":"Resource not found"}}`。
- `discardList` 可传之前 delete 响应里的 discardList，也可以传 `[]`（实测有效）。

### 3.8 已实测调用流程

```
notetag/query (startCursor=26372)
→ simplenote/query (68 条)
→ note/create (返回服务端 guid/uuid/luid, startCursor=26373)
→ simplenote/query (新笔记出现, etag=1)
→ note/query (详情)
→ note/update (etag=2, startCursor=26374)
→ simplenote/query + note/query (确认更新)
→ note/delete (startCursor=26375, 列表恢复 68 条)
→ note/hardDeleteNote
→ simplenote/query (68 条，无测试笔记)
→ note/query (Resource not found)
```

---

## 4. 其余接口（JS 静态分析 / 部分实测）

以下请求体结构来自前端 `5316.*.js` 中 `module 844745`（API 封装）和 `262104`（端点列表）。

### 4.1 同步

- `POST /notepad/sync`

  ```json
  { "ctagNoteInfo": "", "ctagTaskInfo": "", "ctagNoteTag": "", "startCursor": "26372", "traceId": "03131_02_..." }
  ```

  实测无变化时响应：

  ```json
  { "startCursor": "26372", "needSync": 0, "Result": { "code": "0", "desc": "success" } }
  ```

  前端把它当轮询/长轮询用；`needSync:1` 时可继续调 `etags` 接口获取变更 guid。

- `POST /notepad/note/etags`

  ```json
  {
    "discardList": [],
    "noteList": [{ "guid": "...", "uuid": "...", "etag": "...", "kind": "note", "modifiedTime": 0 }],
    "noteListForTask": [{ "guid": "...", "uuid": "...", "etag": "...", "kind": "note" }],
    "taskList": [{ "guid": "...", "uuid": "...", "etag": "...", "kind": "task", "modifiedTime": 0 }],
    "status": 0,
    "traceId": "03139_02_..."
  }
  ```

- `POST /notepad/notetag/etags`

  ```json
  { "noteTags": [ /* 分类对象列表 */ ], "traceId": "03139_02_..." }
  ```

### 4.2 置顶 / 回收站 / 恢复

- `POST /notepad/note/updateStickyStatus`（trace 前缀 03131）

  ```json
  { "ctagNoteInfo": "", "ctagNoteTag": "", "startCursor": "...", "guid": "...", "isSticky": 1, "kind": "note", "traceId": "03131_02_..." }
  ```

- `POST /notepad/note/resumeNote`（03133）

  ```json
  { "ctagNoteInfo": "", "ctagNoteTag": "", "startCursor": "...", "notepadInfoList": [ /* 带 data 的笔记项，data=JSON.stringify({content, simpleNote:""}) */ ], "traceId": "03133_02_..." }
  ```

- `POST /notepad/note/clearNote`（03134，清空回收站）

  ```json
  { "ctagNoteInfo": "", "ctagNoteTag": "", "startCursor": "...", "discardList": [], "clearType": 1, "ctagTaskInfo": "", "traceId": "03134_02_..." }
  ```

  `clearType`：1 清笔记，2 清待办（2 时额外带 `ctagTaskInfo`）。

### 4.3 分类 CRUD

- `POST /notepad/notetag/create`（03136）

  ```json
  {
    "ctagNoteInfo": "", "ctagNoteTag": "", "startCursor": "...",
    "reqInfo": {
      "data": "{\"content\":{\"color\":\"#fa2a2d\",\"create_time\":1798367689938,\"delete_flag\":0,\"name\":\"新分类\",\"type\":2,\"user_order\":72,\"guid\":\"\",\"sort_key\":\"\",\"uuid\":0,\"version\":\"8\",\"last_update_time\":1798367689938,\"currentNotePadVersion\":\"xxxx-...-12345\"}}"
    },
    "traceId": "03136_02_..."
  }
  ```

  前端响应后会用 `rspInfo.uuid` 回填分类 uuid。

- `POST /notepad/notetag/update`（03137）

  ```json
  {
    "ctagNoteInfo": "", "ctagNoteTag": "", "startCursor": "...",
    "reqInfo": { "data": "{\"content\":{...修改后的分类...}}", "etag": "...", "guid": "..." },
    "traceId": "03137_02_..."
  }
  ```

  改色、改名都走这里（`Object.assign(JSON.parse(tag.data), {color/name/...})` 后原样传回）。

- `POST /notepad/notetag/delete`（03138）

  ```json
  { "notepadInfoList": [{ "guid": "..." }], "ctagNoteInfo": "", "ctagNoteTag": "", "startCursor": "...", "traceId": "03138_02_..." }
  ```

### 4.4 待办（task）接口（未实测，账号当前 0 条待办）

| 端点 | trace 前缀 | 请求要点 |
| --- | --- | --- |
| `/notepad/task/query` | 03131 | `{ctagTaskInfo, ctagNoteTag, startCursor, guid, traceId}`；响应 `rspInfo.taskList` |
| `/notepad/task/create` | 03132 | `{reqInfo:{data:"任务对象JSON", simpleNote}, ctagNoteTag, startCursor, ctagNoteInfo, ctagTaskInfo, guid, traceId}` |
| `/notepad/task/update` | 03133 | `{ctagNoteInfo, ctagTaskInfo, ctagNoteTag, startCursor, reqInfo: 任务项(含 data 字符串), traceId}` |
| `/notepad/task/delete` | 03134 | `{ctagNoteInfo, ctagTaskInfo, ctagNoteTag, startCursor, notepadInfoList:[任务项], traceId}` |
| `/notepad/task/hardDeleteTask` | 03134 | `{...同上, discardList, notepadInfoList:[{guid, uuid, noteGuid}], traceId}` |
| `/notepad/task/resumeTask` | 03133 | `{ctagNoteInfo, ctagTaskInfo, ctagNoteTag, startCursor, notepadInfoList:[任务项], traceId}` |

任务对象里使用字段：`guid`、`uuid`、`noteGuid`、`noteEtag`、`mModifiedTime`、`currentNotePadVersion`、`data` 等（`data` 为 JSON 字符串）。待办列表通常也由 `simplenote/query` 的 `taskList` 一并返回（账号有数据时）。

### 4.5 辅助接口

- `POST /html/getAboutGet`，body `{"traceId":"...","moduleType":"notepad"}` → `{code:0,dataSwitch:1,dataVersion:"dataVersion=2.0",info:"success"}`（用于判断是否新版回收站模式）。
- `POST /html/getCommonParam`、`POST /html/getHomeData`、`POST /html/queryCookieValuesByNames`：门户公共信息。
- `POST /nsp/getInfos`、`POST /payment/getUserGradeInfo` 等：账号/空间容量信息，与备忘录无关。
- 附件下载：`/proxyserver/getGraffitiData`、`/nspservice/getAudioDownloadUrl`、`/nspservice/getDownLoadInfo`、`/proxy/v1/download/...`（MVP 可先不实现）。

---

## 5. 原生客户端实现建议（Rust + gpui-kit）

### 5.1 鉴权方案

1. **推荐（已实现）**：纯 HTTP 二维码登录，不需要 WebView。流程见第 7 节：`getPageInfo → getqrInfo → 本地渲染二维码 → 轮询 DimensionalCode/async → codeRemoteLogin → CAS 回调 → OAuth AJAX → /homeTransit 最终 Cookie`。本仓库 `crates/notes-core/src/login.rs` 的 `QrLoginFlow` 完整实现了该流程，登录成功后得到 `loginID`、`token`、`userId`、`isLogin`、`CSRFToken` 等 Cookie，存入 Windows 凭据管理器（DPAPI 保护）。
   - 登录态过期（401 / 被踢下线）时清除本地 Cookie，重新显示二维码登录页。
2. **备用**：让用户从浏览器 DevTools 复制完整 `Cookie` 头（需要包含 HttpOnly 的 `loginID`/`token`，`document.cookie` 不完整），粘贴进应用。
3. 密码登录可能触发验证码/二次验证，不建议。

### 5.2 HTTP 客户端封装

建议用 `reqwest::Client` + `cookie_store::CookieStore`（或 `reqwest_cookie_store`）：

- 每次响应：
  - 调用 cookie jar 处理 `Set-Cookie`；
  - 读取 `csrftoken` 响应头，若存在则更新 `CSRFToken`、`shareToken` 两个 Cookie，并保存到下次请求的 `CSRFToken` 头。
- 统一封装 `post_json(path, body_with_trace)`：
  - 自动补 `traceId`；
  - 自动带 `CSRFToken`、`userId`、`x-hw-*` 头；
  - 检查 HTTP 401 → 需重新登录；
  - 检查 `Result.code`（`1001` 被踢下线、`4036` 提示等）；
  - 检查 `desc == "Resource not found"`。
- `startCursor`、`ctagNoteInfo`、`ctagNoteTag`、`ctagTaskInfo`、`discardList` 作为会话状态保存，每次响应里有新值就更新。

### 5.3 启动与刷新

1. `POST /notepad/notetag/query {"index":0,"traceId":...}` → 分类列表 + `startCursor`。
2. `POST /notepad/simplenote/query {"index":0,"status":0,"guids":"","traceId":...}` → 全部笔记列表 + `discardList`。
3. 点击笔记时 `POST /notepad/note/query` 拉详情（按列表项的 `guid` + `kind`）。
4. 刷新策略：
   - 简单可靠：定时（如 10~30s）或用户操作后重新 `simplenote/query` 全量刷新；
   - 进阶：`/notepad/sync` 轮询 `needSync` → `/notepad/note/etags` 拿变更 → `simplenote/query` 按 `noteGuids`/`newNoteGuids` 局部刷新。

### 5.4 纯文本笔记的创建/更新（已验证的最小模板）

读取时记录原始 `data` 对象，更新时只改文本相关字段并保留其余字段。

**新建**：

- `newGuid = "newNote" + genVersion()`，`version = genVersion()`
- `data5 = JSON.stringify({data1: 标题, data2: "edit", data4: "1"})`
- `content = lines.map(l => "Text|" + l).join("<>><><<<")`
- `title = 标题 + "\n" + lines.join("\n")`（末尾按原有习惯可带 `\n`）
- `html_content = "<note><element type=\"Text\"><hw_font size =\"1.0\">" + 标题 + "</hw_font></element>" + lines.map(l => "<element type=\"Text\">" + l + "</element>").join("") + "</note>"`
- 其余字段照 3.4 模板，`prefix_uuid`/`unstruct_uuid` 传 `""`，`tag_id` 传分类 uuid（未分类传 `""`）。
- 请求 `reqInfo.guid = newGuid`，顶层也带 `guid = newGuid`。

**更新**：

- 用详情 `rspInfo.data` 解析出的对象，改 `content` 上述字段、`content.modified = now`、`currentNotePadVersion = genVersion()`；
- `reqInfo = { data: JSON.stringify(对象), guid: 服务端 guid, etag: 最新 etag, simpleNote: "", kind }`；
- 成功后用响应里的 `rspInfo.etag`、`startCursor` 更新本地状态并刷新列表。

**删除**：

- 列表项 `{guid, uuid, etag, kind}` 调 `note/delete`；
- 需要彻底删除时再调 `note/hardDeleteNote`（`{guid, uuid, kind}`，`discardList` 可传 delete 响应里的）。

### 5.5 读取兼容性

- 优先 `kind=note/newnote` 通用解析：`content.content` → `html_content` → `data10.contentJson`。
- 纯文本客户端对含音频/涂鸦/图片/富文本/待办的笔记建议**只读展示**，避免写回时破坏未识别字段。
- HTML 实体解码（`&#30465;`、`&nbsp;` 等）需要处理。

### 5.6 风险与注意

- `loginID`/`token` 等同于账号登录凭证，必须安全存储，不要提交到仓库或日志。
- 直接用 Cookie 调 Web API 可能受设备/风控策略变化影响；请求头尽量模拟浏览器。
- 接口为私有 Web API，随时可能变更；建议客户端做好错误码与降级处理。
- 仅建议个人自用；请遵守华为云空间用户协议。

---

## 6. 本次分析的验证结论

| 接口 | 验证状态 |
| --- | --- |
| `/notepad/notetag/query` | 已实测（真实登录态） |
| `/notepad/simplenote/query` 全量 | 已实测（68 条） |
| `/notepad/note/query` | 已实测（经典 `note` 与 `newnote` 两种） |
| `/notepad/note/create` | 已实测（创建测试笔记，随后清理） |
| `/notepad/note/update` | 已实测（修改测试笔记并确认列表/详情更新） |
| `/notepad/note/delete` | 已实测（软删除测试笔记） |
| `/notepad/note/hardDeleteNote` | 已实测（彻底删除测试笔记） |
| `/notepad/sync` | 已实测（无变更响应） |
| `/notepad/note/etags`、`notetag/*` 写、`task/*`、回收站/置顶 | 仅 JS 静态分析，未写入验证 |

敏感数据（Cookie、真实笔记内容）仅保存在临时分析目录，未写入本仓库。

---

## 7. 二维码登录 API（已实测，无需 WebView）

完整流程已通过真实扫码验证：二维码 → 手机确认 → 换取云空间会话 Cookie → `notetag/query` 返回 200。实现见 `crates/notes-core/src/login.rs`。

涉及域名：

- `id1.cloud.huawei.com`：CAS 登录页参数、二维码、CAS 回调、codeRemoteLogin
- `oauth-login.cloud.huawei.com` / `oauth-login1.cloud.huawei.com`：OAuth 授权 SPA 的 AJAX 接口
- `cloud.huawei.com`：最终会话 Cookie 与笔记接口

通用约定：`User-Agent` 用桌面 Chrome；`POST` 请求头 `Content-Type: application/x-www-form-urlencoded`；请求体是 URL 编码的表单；除最终跳转用 `GET` 外均为 `POST`。Cookie 按名字维护即可，但二维码阶段（`/DimensionalCode/*`）的 `JSESSIONID` 与 CAS 会话的 `JSESSIONID` 同名不同 Path，**需要分成两个 Cookie 容器**：一个给二维码/轮询用，一个给 CAS/回调/OAuth 用。

### 7.1 获取页面参数 `getPageInfo`

```
POST https://id1.cloud.huawei.com/CAS/IDM_W/ajaxHandler/login/getPageInfo?reflushCode=<random>&cVersion=UP_CAS_6.26.4.100_blue
```

表单字段：

```
reqClientType=1&loginChannel=1000002&clientID=4805300&lang=zh-cn&languageCode=zh-cn
&loginUrl=https%3A%2F%2Fcloud.huawei.com%3A443%2Fothers%2Flogin.action
&service=https%3A%2F%2Fcloud.huawei.com%3A443%2Fothers%2Flogin.action
&scenesType=0&scope=https%3A%2F%2Fwww.huawei.com%2Fauth%2Faccount%2Fpwdlowlogin
&pageName=login&interfaceName=login%2FgetPageInfo&supportHarmonyTheme=false&regionCode=cn
```

响应（截取关键字段）：

```json
{
  "isSuccess": 1,
  "pageToken": "<64位十六进制>",
  "pageTokenKey": "<64位十六进制>",
  "localInfo": {
    "getqrContent": "https://id1.cloud.huawei.com/DimensionalCode/getqrInfo?appID=com.huawei.hwidweb&loginChannel=7000700&reqClientType=700&confirmFlag=1&version=40200&appBrand=HUAWEI",
    "asyncURL": "https://id1.cloud.huawei.com/DimensionalCode/async?version=40200",
    "loginUrl": "https://cloud.huawei.com:443/others/login.action",
    "service": "https://cloud.huawei.com:443/others/login.action",
    "reqClientType": "1", "loginChannel": "1000002", "clientID": "4805300",
    "lang": "zh-cn", "regionCode": "cn"
  }
}
```

响应 `Set-Cookie`（存入 CAS Cookie 容器）：`CAS_THEME_NAME=red`、`JSESSIONID=...; Path=/CAS`、`VERSION_NO=UP_CAS_6.26.4.100_blue`。

### 7.2 获取二维码 `getqrInfo`

```
POST <localInfo.getqrContent>&reflushCode=<random>
```

表单字段：

```
appID=com.huawei.hwidweb&confirmFlag=1&version=40200&reqClientType=700
&loginChannel=7000700&appBrand=HUAWEI&deviceID=<64位随机hex>&deviceType=7
```

Cookie：CAS 容器 + `hwid_cas_sid=<deviceID>; sid=<deviceID>`。

响应：

```json
{
  "content": "https://id1.cloud.huawei.com/qrcode/login.jsp?loginChannel=7000700&reqClientType=700&qRCode=QrCode_xxx&qrSiteID=1&familySharing=0&appBrand=HUAWEI",
  "qrCode": "QrCode_xxx",
  "qrToken": "<32位>",
  "expiredTime": "1798370347574",
  "qrCodeCreateTime": "1798370166574",
  "sessionID": "...",
  "version": "40200"
}
```

- 把 `content` 作为二维码内容本地渲染即可，二维码有效期约 180 秒。
- 响应 `Set-Cookie`（存入二维码 Cookie 容器，**不要**混入 CAS 容器）：`JSESSIONID`、`qRCode`、`qrCodeCreateTime`、`expiredTime`、`cversion=40200`。

### 7.3 轮询扫码状态 `DimensionalCode/async`

```
POST <localInfo.asyncURL>&t=<random>
Cookie: <仅二维码 Cookie 容器>
Body: qrToken=<qrToken>
```

响应 `resultCode`：

| resultCode | 含义 | 处理 |
| --- | --- | --- |
| `103000200` | 尚未扫码（`errorDesc: "Please to login."` 属正常） | 约 1 秒后继续轮询 |
| `103000202` | 已扫码，等待手机确认 | 继续轮询（提示“请在手机上确认”） |
| `103000201` | 二维码过期 | 提示刷新，重新调用 `getqrInfo` |
| `0` | 已确认 | 进行下一步 |

`resultCode = 0` 时响应字段（实测）：

```json
{
  "resultCode": "0",
  "userID": "80086000134034883",
  "siteID": "1",
  "accountType": 2,
  "code": "<32位授权码>",
  "userAccount": "176******69"
}
```

`opType` 可能不返回（实测该账号未返回），缺省时 `codeRemoteLogin` 不传该字段。

### 7.4 确认登录 `codeRemoteLogin`

```
POST https://id1.cloud.huawei.com/CAS/IDM_W/ajaxHandler/codeRemoteLogin?reflushCode=<random>&cVersion=UP_CAS_6.26.4.100_blue
Cookie: <CAS 容器> + hwid_cas_sid=<deviceID>; sid=<deviceID>
```

表单：

```
loginUrl=<localInfo.loginUrl>&reqClientType=1&service=<localInfo.service>&loginChannel=1000002
&lang=zh-cn&appID=com.huawei.hwidweb&userID=<userID>&siteID=<siteID>&accountType=<accountType>
&code=<code>&qrCode=<content 中的 qRCode>&userAccount=<userAccount>&opType=<opType，如有>
&clientID=4805300&languageCode=zh-cn&regionCode=cn&hwid_cas_sid=<deviceID>
&pageToken=<pageToken>&pageTokenKey=<pageTokenKey>
```

成功响应：

```json
{
  "isSuccess": 1,
  "callbackURL": "https://cloud.huawei.com:443/others/login.action?ticket=1ST-...-cas&siteID=1&countryCode=CN"
}
```

失败时返回 `errorCode` / `errorDesc`（如 `10000001` 参数错误、`10000004` 非法操作）；`pageToken` 缺失时会报 `Illegal Operation`。响应 `Set-Cookie` 会写入 CAS SSO Cookie（`CASTGC`、`CASLOGINSITE`、`LOGINACCSITE`、`HuaweiID_CAS_ISCASLOGIN` 等）。

### 7.5 跟随 CAS 回调

```
GET <callbackURL>            （不自动跟随重定向）
```

- 响应 `302`，`Location: https://oauth-login.cloud.huawei.com/oauth2/v3/authorize?response_type=code&client_id=4805300&redirect_uri=https%3A%2F%2Fcloud.huawei.com%3A443%2FhomeTransit&access_type=offline&scope=...&lang=`
- `Set-Cookie`：`loginID`、`token`、`JSESSIONID`、`siteID`、`needActive`（`Domain=cloud.huawei.com`，会被子域 `oauth-login*.cloud.huawei.com` 收到）、`HWWAFSESTIME`、`HWWAFSESID`。

### 7.6 OAuth AJAX 换取授权码

1. `getLoginWay`（authorize 页面所在域）：

```
POST https://oauth-login.cloud.huawei.com/oauth2/ajax/getLoginWay?reflushCode=<random>
Headers: fromLoginAuth: false, interfaceVersion: v3, Content-Type: application/x-www-form-urlencoded
Cookie: <合并后的 Cookie>
Body: <authorize URL 的 query 字符串，去掉开头的 ?>
```

响应关键字段：

```json
{
  "isSuccess": "true",
  "loginInteractInfo": {
    "cas": {
      "casLoginRedirectUrl": "https://id1.cloud.huawei.com:443/CAS/remoteLogin?service=https%3A%2F%2Foauth-login1.cloud.huawei.com%2Foauth2%2Fv3%2FloginCallback%3F..."
    }
  }
}
```

2. 跟随 CAS remoteLogin：

```
GET <casLoginRedirectUrl>    （带 Cookie，不自动跟随）
→ 302 Location: https://oauth-login1.cloud.huawei.com/oauth2/v3/loginCallback?access_type=...&ticket=ST-...&siteID=1&countryCode=CN
GET <loginCallback URL>      → 200（OAuth SPA HTML，可忽略 body，保存 Cookie）
```

3. `login`（loginCallback 所在域）：

```
POST https://oauth-login1.cloud.huawei.com/oauth2/ajax/login?reflushCode=<random>
Headers: fromLoginAuth: false, interfaceVersion: v3
Cookie: <合并后的 Cookie>
Body: <loginCallback URL 的 query 字符串，去掉开头的 ?>
```

响应：

```json
{
  "isSuccess": "true",
  "code": "https://cloud.huawei.com:443/homeTransit?...&code=<...>",
  "confirmReturnType": "0"
}
```

`code` 本身就是下一步要跳转的完整 URL（不是裸授权码）。

4. 跟随 `code` URL：

```
GET <code URL>   → 302 Location: https://cloud.huawei.com/home
                   Set-Cookie: cplang、needActive、userId（Domain=cloud.huawei.com）
GET /home        → 200
                   Set-Cookie: isLogin、CSRFToken
```

最终会话 Cookie（`cloud.huawei.com`）：`loginID`、`token`、`userId`、`isLogin`、`JSESSIONID`、`siteID`、`needActive`、`cplang`、`CSRFToken`、`HWWAFSESTIME`、`HWWAFSESID` 等。保存会话时应剔除 CAS 专用 Cookie（`CAS_THEME_NAME`、`VERSION_NO`、`CASTGC`、`CASLOGINSITE`、`LOGINACCSITE`、`HuaweiID_CAS_ISCASLOGIN`）。

用上述最终 Cookie 调 `POST https://cloud.huawei.com/notepad/notetag/query` 实测返回 `HTTP 200`、`Result.code = "0"`。

> 说明：`confirmReturnType` 为 `"1"` 时浏览器会弹出二次确认对话框；当前账号实测为 `"0"`，直接返回 code。本仓库原生登录实现遇到其他确认类型/风控错误会以登录失败提示呈现。
