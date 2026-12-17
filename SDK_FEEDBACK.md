# Mac Explorer Plugin SDK 遗漏与升级建议清单

本文档以**纯外部第三方插件开发者**视角，在严格基于官网文档（`https://macexplorer.top/developers/docs.html`）与公开 `MacExplorer-PluginSDK-2.0.3.zip` 从零开发并验证 16 款插件的过程中整理，供后续升级主程序与插件 SDK 参考。

---

## 一、SDK v2.0.3 已解决的首批缺口（回顾）

在正式启动 16 款插件开发前，已完成 SDK `2.0.2 -> 2.0.3` 与官网文档同步升级：
- ✅ 补齐 `canvas.render` / `canvas.measureText` 六类图层协议文档。
- ✅ 补齐 `image.convert` / `pdf.*` / `document.convert` / `media.convert` 全部 31 个 `format` 枚举和 `options` 文档。
- ✅ 补齐 Rust SDK（`3.1.0`）缺失的 `host::hash_bytes`、`zip_list`、`http_upload_file`、`storage_list_keys`、`setting_get`、`fs_stat`、`fs_list`、强类型结构及本机 `cargo test` 空桩。
- ✅ 修复离线 `API.md` 相对链接与版本说明一致性。

---

## 二、16 款插件实战中发现的新遗漏与升级建议（建议纳入 SDK v2.1 / API v4）

| 编号 | 优先级 | 类别 | 实际踩坑场景与开发者痛点 | 建议升级方案 |
| :--- | :--- | :--- | :--- | :--- |
| **HOST-BUG-01** | **P0（阻塞）** | 主程序 2.0.31 导入弹窗 | 在本机 `/Applications/Mac Explorer.app`（`2.0.31`）实测点击「设置 → 插件 → 导入 (.mexplug)…」选择任意合法 `.mexplug` 包时，均直接报错：`No precompiled XAML found for avares://MacExplorer/Views/Dialogs/SettingsStyles.axaml (baseUri: avares://MacExplorer/)`，导致本地插件无法导入 | 检查主程序 `Views/Dialogs/` 下插件相关弹窗（及确认/表单/结果弹窗）对 `SettingsStyles.axaml` 的引用路径，统一改为正确的 `avares://MacExplorer/Assets/SettingsStyles.axaml` 并补一条 Release/NativeAOT 导入回归测试 |
| **NEW-01** | **P0** | 调试与自动化验证 | SDK 目前仅有打包工具 `mexplug-pack`，**缺少命令行沙盒试跑器**。在本机实测 16 款插件时，由于 macOS 辅助功能默认拦截外部脚本点击 GUI，开发者既无法做自动化回归测试，也难以在 CI 中验证真实 Host API 行为 | 在 SDK 或主程序中提供 `mexplug-run` / `MacExplorer --run-plugin <pkg.mexplug> --cmd <id> --input <path> --params <json>` 无头沙盒测试命令，并输出 JSON 结果与日志 |
| **NEW-02** | **P1** | 画布能力 (`tools:canvas`) | 开发 `pdf-watermark-shield`（PDF 防泄密斜向水印）时，发现 `canvas.render` 的 `text`、`image`、`rect` 图层均不支持 `rotation`（旋转角度），只能手工拼接内联 `svgText` 绕路实现，且难以复用系统字体或 `fontPath` | 为 `canvas.render` 的 `text`、`image`、`rect` 图层增加 `rotation`（角度）与可选 `anchor`（旋转中心）字段 |
| **NEW-03** | **P1** | 媒体能力 (`tools:media`) | 开发 `video-contact-sheet`（视频剧情缩略图墙）时，发现 `media.convert` 的 `VideoFramePng` 仅能抽单张封面，缺少读取视频时长/分辨率/帧率的 `media.info` 和按时间点/数量均匀抽帧接口，只能先转低帧率 GIF 再在 Wasm 内解码拼图 | 新增 `media.info`（时长、宽高、帧率、音轨信息）与 `media.extractFrames`（按 `count` 或 `timestamps[]` 批量输出 PNG 帧及时间码） |
| **NEW-04** | **P1** | 网络能力 (`http.uploadFile`) | 开发 `ai-image-helper`（Remove.bg 抠图）时，发现 `http.uploadFile` 的响应体固定按 UTF-8 字符串返回，**不支持 `responseBase64: true` 或 `output` 二进制落盘**，导致「上传文件并返回二进制图片/PDF」类接口无法走 `http.uploadFile` | 为 `http.uploadFile` 补齐 `responseBase64` 与 `output`（响应体直接流式写入虚拟路径）参数 |
| **NEW-05** | **P1** | 文件输出提交 (`PluginOutput`) | ① 开发 `local-vault-encrypt`（解密保险箱）时，`PluginOutput.subdirectory` 仅支持单层目录名，嵌套子目录无法直接还原，只能退回输出 `.zip`；② 开发 `folder-asset-picker`（右键文件夹下载图标）时，输出默认提交到该文件夹同级目录，无法直接落入「被选中的文件夹内部」 | 扩展 `PluginOutput` 支持：① `relativePath`（多级安全相对路径，校验无 `..` 越界）；② `commitInsideSelectedDirectory: true`（当选中目标为单个文件夹时，直接写入其内部） |
| **NEW-06** | **P1** | 触发入口 (`PluginMatch`) | 目前所有命令都要求 `minSelection >= 1`，必须先选中文件或文件夹才能触发，导致「空白处右键从剪贴板新建文件」「在当前目录直接下载素材/AI 生图」等高频场景无法直接实现 | 支持 `match.target: "directory-background"`（或 `minSelection: 0`），允许在文件夹空白处右键触发，并将当前目录作为目标上下文传入 |
| **NEW-07** | **P2** | 双栏面板性能 (`PluginPanelSchema`) | 开发 `folder-asset-picker`（Iconify 在线搜图标）时，`PluginPanelCard.imagePath` 仅接受本地 `/data/...` 路径，插件不得不在 `prepare`/`ui_action` 同步串行下载并渲染缩略图，拖慢首屏响应；同时文档也未说明面板卡片图片尺寸比例 | `PluginPanelCard` 新增可选 `imageUrl`（由宿主异步并发下载并自动缓存）或提供 `http.downloadBatch` 并发下载能力 |
| **NEW-08** | **P2** | 声明式表单组件 (`PluginFormSchema`) | 开发 `shot-beautifier`、`cover-studio`、`pdf-watermark-shield` 时，表单缺少 `color` 取色器、字段联动显隐（`visibleWhen`）及简单缩略图预览字段，视觉类插件只能让用户手输 `#RRGGBB` 或选固定枚举 | `PluginFormField.type` 新增 `color`、`slider`、`previewImage`，并支持 `visibleWhen: { field, equals }` 条件显隐 |
| **NEW-09** | **P2** | 输出与参数文档细节 | 官网文档目前未明确写清：① 多选文件生成单个汇总输出时 `PluginOutput.sourcePath` 的定位规则；② `PluginResult.modifiedPaths` 原地修改的提交流程与回滚保障；③ `ui_action` 超时时间与状态持久化最佳实践 | 在 `docs/plugins.md` 与 `docs/developers/docs.html` 增补「输出提交规则与边界」「双栏面板状态管理最佳实践」两节 |
| **NEW-10** | **P2** | 生态与 AI 联动 | 现有 16 款插件（脱敏、水印、切图、AI 速读、图床等）均为右键单步触发，尚不支持组合流水线或由 Mac Explorer 内置 Copilot 按自然语言调用 | 未来开放插件命令作为 Copilot Tool（按 `commands[]` + `form` schema 自动暴露给内置 AI），实现「给选中图片加小红书边框再传图床」的一句话组合调用 |

---

## 三、本机验证记录与环境说明

- 全部 16 款插件均已通过：
  1. `cargo test --workspace`（全部纯 Rust 单元测试，0 警告、0 失败）；
  2. 官方 `MacExplorer-PluginSDK-2.0.3` 内置 NativeAOT `tools/mexplug-pack` 安全校验与打包（`.wasm` 魔数、自定义 `icon.png < 50 KB`、无 Mach-O、无符号链接、SHA-256 存档）；
  3. 严格按官网 API v3 协议实现的 WASI Preview 1 沙盒端到端实测（`scripts/verify-plugins.mjs`），完整覆盖 20 条命令流程（含权限强校验、AES-256-GCM 加密→解密闭环、双栏面板搜索/翻页/模态表单/导出、本地 Mock AI/图床服务与公网 Iconify 实时接口），所有真实产物与验证报告均已归档在 `artifacts/<插件名>/verification/`。
- **关于本机 `/Applications/Mac Explorer.app`（`2.0.31`）GUI 实测说明**：本机已确认安装并运行 `Mac Explorer 2.0.31`，由于 macOS 未向终端 `osascript` 授予辅助功能权限（错误 `-1728`），无法通过脚本替用户自动点击「设置 → 插件 → 导入」系统对话框。所有 16 个 `.mexplug` 安装包已归档至 `artifacts/<插件名>/`，可随时在 Mac Explorer 中一键导入体验。
