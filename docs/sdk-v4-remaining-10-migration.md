# 剩余 10 款 API v3 插件迁移至 API v4 / A2UI v2 报告

> 迁移日期：2026-12-22
> 开发者视角：第三方插件开发者（**全程未读取宿主源码**，仅依据 `vendor/sdk/` 官方 SDK 3.2.0 / Rust Guest SDK 4.2.0 与仓库内已有 v4 插件）
> 最低宿主要求：**Mac Explorer 2.0.46+**（`apiVersion: 4`、`a2UiVersion: 2`、`mexplug-pack 3.2.0`）
> 当前状态：仓库 `plugins/` 全部 **20 / 20 款** 插件均为 `apiVersion: 4`；未推送、未覆盖安装本机应用；`marketing/` 未改动。

---

## 1. 10 款迁移插件总览

| 插件 (`slug`) | 插件 ID | 版本变化 | 核心重设计亮点 | 使用的 API v4 / SDK 3.2.0 特性 | 产物路径（大小） | SHA-256 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `ai-image-helper` | `com.macexplorer.plugin.ai-image` | `1.0.0` → `2.0.0` | 双命令合并为双页签工作台：抠图前后拉帘检查透明边缘，识别页支持场景提示词预设与 Markdown 报告 | `tabs`、`workspace_split`、`zoom_viewport`、`compare_slider`、`host::image_palette`、`markdown`、`local_button`、`open_plugin_settings`、`copy_text`、`localOn`、`sendDataKeys` | `artifacts/ai-image-helper/ai-image-helper-2.0.0.mexplug` (118,886 B) | `d0b901e748ef2088bb4801b6b0825e7e4c675108299525536d08855825abc347` |
| `ai-media-transcribe` | `com.macexplorer.plugin.ai-transcribe` | `1.0.0` → `2.0.0` | 左右分栏转写工作台：语言切换、4 套纪要预设、进度条（按需显隐）与 Markdown 纪要 / SRT 字幕双页签 | `workspace_split`、`tabs`、`markdown`、`code_block`、`segmented_stretch`、`local_button`、`multiline_input`、`progress_bar`、`open_plugin_settings`、`copy_text`、`localOn` | `artifacts/ai-media-transcribe/ai-media-transcribe-2.0.0.mexplug` (102,486 B) | `72b8715cddaba1480261c185f530c225ed214eff0e5ddfdd2793faa60cab681f` |
| `ai-pdf-assistant` | `com.macexplorer.plugin.ai-pdf` | `1.0.0` → `2.0.0` | 新增「仅提取文字预览」（零 API 消耗验 OCR）+ 4 套提示词预设 + Markdown 报告 / PDF 原文双页签（0% 自动隐藏进度条、紧凑左对齐徽标） | `workspace_split`、`tabs`、`markdown`、`code_block`、`segmented_stretch`、`local_button`、`multiline_input`、`progress_bar`、`open_plugin_settings`、`copy_text`、`localOn` | `artifacts/ai-pdf-assistant/ai-pdf-assistant-2.0.0.mexplug` (98,461 B) | `efbf8a681a45cf4c9b86b1ecdb324278a46ba09b79045f49e0cfae5368f40ccc` |
| `folder-diff-compare` | `com.macexplorer.plugin.folder-diff` | `1.0.0` → `2.0.0` | 双文件与双目录均升级为交互工作区：分类计数徽标、筛选/搜索、可排序表格、并排/统一差异详情与报告预览 | `workspace_split`、`tabs`、`table`、`diff_viewer`、`markdown`、`segmented_stretch`、`search_input`、`badge`、`copy_text`、`shortcuts` (`D1`/`D2`)、`localOn` | `artifacts/folder-diff-compare/folder-diff-compare-2.0.0.mexplug` (126,564 B) | `bc9643fa6e33e5f1cb7fefa217137b6faacf295615803eecbfd10971aad2c577` |
| `icon-asset-slicer` | `com.macexplorer.plugin.icon-slicer` | `1.0.0` → `2.0.0` | 自动提取主色推荐底色（直接展示十六进制色值）+ 实时圆角/留白/方形裁剪合成主预览 + 居中方形多尺寸网格预览墙 | `host::image_palette`、实时 `canvas` + **`srcRect`**、`responsive_grid` + `repeat` (`$item`)、`color_picker`、`slider`、`checkerboard`、`local_button`、`workspace_split`、`localOn` | `artifacts/icon-asset-slicer/icon-asset-slicer-2.0.0.mexplug` (97,319 B) | `bc06f7ac0e40fc1d3a85dd86aec55cfef2140beff857eba0d159507f07c159d9` |
| `local-vault-encrypt` | `com.macexplorer.plugin.local-vault` | `2.0.0` → `3.0.0` | 整合加密打包 / 解密还原双页签：口令强度条、自选封面、公开封签 QR 预览（双行占位无裁切、默认不印上封面），修正 `gradient.angle` → `direction` 与空封签占位 | `tabs`、`workspace_split`、实时 `canvas` + **`qr`**、`file_picker`（读取授权）、`progress_bar`、`password_input`、`segmented_stretch`、`banner`、`shortcuts`、`localOn` | `artifacts/local-vault-encrypt/local-vault-encrypt-3.0.0.mexplug` (144,288 B) | `3162ea0059b25c5a9d6f5231885116dab2c34d19c48d1ed88975c2aeb06a845e` |
| `privacy-sanitizer` | `com.macexplorer.plugin.privacy-sanitizer` | `1.0.0` → `2.0.0` | 文本脱敏升级为前后 diff 对比 + 规则实时命中计数 + IPv4 + 自定义关键词/通配符 `*`；图片 EXIF 展示风险检测表格 | `workspace_split`、`diff_viewer`、`code_block`、`table`、`segmented`、`toggle`、`multiline_input`、`number_input`、`image_path`、`expr`、`copy_text`、`localOn` | `artifacts/privacy-sanitizer/privacy-sanitizer-2.0.0.mexplug` (115,977 B) | `727cb4ab5186c772b0d2573f34288e8f3951de1f53e9daee6d490aa392c90665` |
| `quick-upload-link` | `com.macexplorer.plugin.quick-upload` | `1.0.0` → `2.0.0` | 上传与历史双页签工作台：WebP 质量滑控、结果列表、可调色分享二维码（≤62 字节、双行占位无裁切）、0% 自动隐藏进度条与一键复制多格式链接 | `tabs`、`workspace_split`、实时 `canvas` + **`qr`**、`color_picker`、`image_url`、`code_block`、`list`、`banner`、`progress_bar`、`number_input`、`open_plugin_settings`、`copy_text` | `artifacts/quick-upload-link/quick-upload-link-2.0.0.mexplug` (104,613 B) | `ae3576dc2532c8d05ad403fa68176edceaa5a6e6bed1a8ab9ebc55e603fa2078` |
| `repo-pack-for-ai` | `com.macexplorer.plugin.repo-pack-ai` | `1.0.0` → `2.0.0` | 左右分栏源码打包台：5 套技术栈忽略预设、搜索与可勾选文件清单、Token/体积预算进度条、目录树与实时 Markdown/XML 预览 | `workspace_split`、`tabs`、`list` (`checkable`)、`expander`、`progress_bar`、`markdown`、`code_block`、`number_input`、`segmented_stretch`、`search_input`、`copy_text`、`localOn` | `artifacts/repo-pack-for-ai/repo-pack-for-ai-2.0.0.mexplug` (121,704 B) | `f8bda4614a04cff35e7c1cc53ea02913bf957c165a4f6431c9deeaee84be77a7` |
| `video-contact-sheet` | `com.macexplorer.plugin.video-sheet` | `1.0.0` → `2.0.0` | 实时剧情墙画布工坊：自由行列（2–6）与快捷预设、多视频切换、重采、斜向水印、时间码/圆角、电影调色与特效 | `workspace_split`、实时 `canvas` + `canvas_tile` + **`tone`** + **`flipX`** + **`blurMask`**、`number_input`、`slider`、`toggle`、`segmented_stretch`、`replace_node`、`localOn` | `artifacts/video-contact-sheet/video-contact-sheet-2.0.0.mexplug` (137,238 B) | `ac18af3dd171fe9fe4e6253501210267329fcd1890fab7bb95cf303f4f736cbd` |

> 说明：
> - 所有 10 款插件均保留了原有的 `execute` 无头动作以保持兼容。
> - 涉及的权限增量均按最小必要原则声明：
>   - `privacy-sanitizer` 新增 `clipboard`（用于界面一键复制脱敏文本）。
>   - `icon-asset-slicer` 新增 `tools:canvas`（用于圆角/底色/方形裁剪合成导出）。
>   - `quick-upload-link` 新增 `tools:canvas`（用于 QR 分享二维码画布预览）。
> - `local-vault-encrypt` 加密格式（`MEVT\x02` / `MEB1` / `meVt` 块 / 离线 HTML）保持完全向后兼容，原有加密/篡改校验单测继续通过。
> - `privacy-sanitizer` 自定义规则采用安全字面量 + 通配符 `*` 匹配，避免引入正则依赖增大 Wasm 体积及 ReDoS 风险。

---

## 2. 验证结果

### 2.1 `cargo test --workspace`
- 结果：**通过（Exit Code 0）**
- 统计：**64 passed / 0 failed / 1 ignored / 0 warnings**（`ignored` 为 `dev-launcher` 既有真机测试 `real_machine_e2e_verify_all_mock_projects`）。
- 10 款迁移插件均已包含 `validate_surface_v2` 静态校验、`prepare` 与核心 `surface_event` + `mock_host` 单元测试。

### 2.2 `./scripts/build-plugin.sh`（`wasm32-wasip1 --release` + `mexplug-pack 3.2.0`）
- 结果：10 款插件全部编译与打包校验通过（Exit Code 0），各 `artifacts/<slug>/SHA256SUMS.txt` 已同步刷新。
- 全仓 20 款 `plugins/*/plugin.json` 检查：**`Non-v4 count: 0`**（全部为 `apiVersion: 4`）。

### 2.3 WASI Preview 1 批量实跑校验（真实 `.mexplug` + 本地 Mock 服务）
- 使用 Node WASI Preview 1 批量脚本对全部 10 个打包后 `.mexplug` 内的真实 `.wasm` 模块进行联调（配合 `test-fixtures/` 与 `scripts/mock-server.py` `http://127.0.0.1:18923`）：**`10/10 passed`**（含 `folder-diff` 改 2 导出报告、`repo-pack` Rust 预设 4 文件、`privacy-sanitizer` 脱敏命中 9 处、`local-vault` 图种往返与 QR `patchNodes=2`、`icon-slicer` iOS 导出 8 文件含 `Contents.json`、`video-sheet` 抽帧调色画布、`quick-upload` 实时 HTTP 上传与 QR 更新、`ai-image` 抠图对比与视觉命名、`ai-media-transcribe` 视频抽音转写与纪要、`ai-pdf` 本地提取与合同体检）。

### 2.4 Mac Explorer 2.0.46 隔离环境真机 GUI 验证与界面精修
- 在独立 `MACEXPLORER_TEST_ROOT` 隔离实例（不触碰本机正在运行的主程序）中通过真实「设置 → 插件 → 导入 (.mexplug)…」弹窗成功安装全部 **10 款** 插件，并逐一打开 A2UI v2 弹窗截图核验。
- 真机截图发现并已修复的问题（5 款插件已重打包并通过二次真机截图复核）：
  1. `canvas` `text` 图层将 `\n` 折为单行导致窄画布裁切 → `local-vault-encrypt` 与 `quick-upload-link` 改为拆成两条居中 `text` 层并加 `maxWidth`；
  2. `progress_bar` 在 `0%` 时露出浅灰底轨 → `quick-upload-link`、`ai-media-transcribe`、`ai-pdf-assistant` 增加 `.visible(gt("progressPct", 0.0))`（保留 `local-vault-encrypt` 口令强度条与 `repo-pack-for-ai` 预算条常显）；
  3. `icon-asset-slicer` 规格卡片缩略图横条留灰、「透明底」按钮风格不齐、主色未直观展示色值 → 缩略图容器改为居中 `76×76` 正方形、`透明底` 改为 `secondary`、按钮直接显示 `#RRGGBB`；
  4. `local-vault-encrypt` 二维码卡片开关与说明略紧、文件选择按钮文字过长、解密页空封签未显示占位 → 间距 `4 → 6`、文案精简为「自选封面…」「选择密信…」、空值显式回退「（无）」；
  5. `ai-pdf-assistant` 顶部数量徽标拉满整宽 → 设为 `.align_h("left")` 紧凑左对齐；
  6. `repo-pack-for-ai` 已在真实 `sample_project` 目录复测（`3/3` 文件勾选、逐文件 Token 徽标、`≈ 37 tokens`、目录树与高亮 Markdown 预览正常）。

### 2.5 跨平台兼容性（macOS + Windows）
- 10 款插件均为纯 `wasm32-wasip1` 实现，无硬编码 `/usr/`、`/opt/`、`/tmp/` 或 Shell / macOS 专属命令调用；虚拟目录均统一使用 POSIX `/`。
- 单测临时目录统一使用 `std::env::temp_dir()`。
- 快捷键仅使用跨平台无修饰键（`D1` / `D2`）。

---

## 3. 开发与真机测试中发现的 SDK 3.2.0 / 文档不足与建议

完整结构化清单（含优先级与建议方案）已同步沉淀至仓库 [`SDK_FEEDBACK.md`](../SDK_FEEDBACK.md) 第四节，[`README.md`](../README.md) 也已升级至 SDK 3.2.0 / API v4 / 20 款插件全量说明。关键条目摘要：
1. **`vendor/sdk/API.md` 快速开始示例签名过时（P0）**：第 173–207 行 Rust 示例直接复制无法编译（参数顺序与方法名均与 SDK 4.2.0 不一致）。
2. **`file_picker` 返回路径语义（P1）**：未明确标注绑定值为虚拟路径（实测为 `/in/...`）还是宿主真实路径。
3. **`qr` 图层字节上限（P1）**：未直接写明 Byte 模式上限为 **62 UTF-8 字节**。
4. **`list` `checkable(true)` 数据结构缺表（P1）**：未列出 `id`/`title`/`detail`/`badge`/`badgeTone`/`checked` 与 `on("check")` payload。
5. **`canvas` `text` 忽略 `\n` 换行（P1）**：窄画布多行提示会折成一行裁切。
6. **其他体验与校验项（P2）**：安装确认弹窗不支持回车默认确认、`blurMask` 单位说明、`progress_bar` 0% 外观、`number_input` 后缀间距、`diff_viewer` 双栏重复 hunk 头、`validate_surface_v2` 图层 schema 覆盖、`ui_v2` `&str` vs `Into<String>`、`path_or` 空字符串不回退。
7. **上游完善与发布进度**：以上 SDK / 文档缺口已同步修复并发布 **SDK `3.2.1`（`sdk-v3.2.1`，Rust SDK `4.2.1`）**，官网 `/developers/docs` 与 `/developers/sdk` 源码已同步更新；宿主两处修复（`canvas` `text` 多行换行、`PluginFormDialog` 回车确认与 `Escape` 取消）已合入 `FKFinder` `main` 随下一版应用发布生效。
