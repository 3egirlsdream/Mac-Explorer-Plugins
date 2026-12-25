# Mac Explorer Plugins & Official Examples（API v4 · A2UI v2 · Wasm）

Mac Explorer 官方插件示例与实用插件合集，基于 [MacExplorer开放平台 · 开发文档](https://macexplorer.top/developers/docs) 与 `MacExplorer-PluginSDK-3.3.0`（Rust Guest SDK `macexplorer_plugin_sdk` v4.3.0，`apiVersion: 4` / `a2UiVersion: 2`，最低宿主 **Mac Explorer 2.0.46+**；无状态文件预览示例需 **2.0.48+**）构建。所有插件编译为平台无关的 `wasm32-wasip1` 字节码，免签名公证，一次打包全架构通用（macOS Apple Silicon & Intel、Windows `x64` & `arm64`）。

- 官网：https://macexplorer.top/
- 插件市场：https://macexplorer.top/developers/
- 开发文档：https://macexplorer.top/developers/docs
- SDK 下载：https://macexplorer.top/developers/sdk
- 开发者中心（上传发布）：https://macexplorer.top/developers/console
- 插件市场 API：`https://thankful.top/api/PluginMarket/`（网页端暂不可用时，可依次调用 `Login` → `UploadToken` → 直传七牛 `uploadUrl` → `Complete` 发布）

> 自 SDK v2.1.0 起，官方 SDK 压缩包不再内置 `examples/` 目录，全部官方入门、A2UI 声明式界面、受控命令行（`process:exec`）及社区实战插件均统一维护在本仓库。

## 快速开始

```bash
# 1. 下载官方 SDK v3.3.0（含 Rust Guest SDK v4.3.0 与 NativeAOT mexplug-pack 3.3.0）
./scripts/setup-sdk.sh
# 本地已有压缩包时也可：./scripts/setup-sdk.sh --local /path/to/MacExplorer-PluginSDK-3.3.0.zip

# 2. 运行全部纯 Rust 单元测试（含 validate_surface_v2 静态校验与 mock_host 离线测试）
cargo test --workspace

# 3. 编译并打包指定插件（不传参数则打包全部 22 款）
./scripts/build-plugin.sh image-compare svn-workspace wasm-simple-plugin
```

打包产物位于 `artifacts/<plugin-name>/<plugin-name>-<version>.mexplug`，在 Mac Explorer 中打开 **「设置 → 插件 → 导入插件 (.mexplug)…」** 即可安装使用。

## 官方入门、A2UI 与预览样板（4 款）

| 推荐场景 | 插件目录 | 名称 | 涵盖的核心能力 |
| :--- | :--- | :--- | :--- |
| 入门最小模板 | [`plugins/wasm-simple-plugin`](./plugins/wasm-simple-plugin) | Wasm 工具示例 | 声明式表单、文件读写、SHA-256 摘要、文件夹 ZIP 打包、剪贴板 |
| A2UI 交互弹窗 | [`plugins/image-compare`](./plugins/image-compare) | 图片重叠对比 | A2UI 弹窗 Surface、零延迟 `compare_canvas`（拉帘/叠图/并排/像素差值/闪烁）、缩放平移与导出 |
| A2UI 完整工作区 + CLI | [`plugins/svn-workspace`](./plugins/svn-workspace) | SVN 版本控制 | 侧栏扩展与角标、文件列表徽标、动态右键菜单、三栏工作区、`diff_viewer`、`process:exec` 受控命令行 |
| 无状态文件预览 | [`plugins/sample-preview-plugin`](./plugins/sample-preview-plugin) | 示例预览插件 (.mepvw) | `contributions.previews`、`preview_open` / `preview_render` / `preview_close`、无状态分页 PNG 渲染与单页失败隔离 |

> 目前仓库 `plugins/` 下的 **全部 22 款插件** 均已升级为 **API v4 / A2UI v2**（`apiVersion: 4`）。剩余 10 款插件的完整迁移记录与验证报告见 [docs/sdk-v4-remaining-10-migration.md](./docs/sdk-v4-remaining-10-migration.md)。

## 实用插件合集（18 款）

| 分类 | 插件目录 | 名称 | 核心功能 |
| :--- | :--- | :--- | :--- |
| 效率与开发 | [`dev-launcher`](./plugins/dev-launcher) | 开发项目启动器 | 轻量启动/重编译 C#/.NET、前端、Rust、Go、Java、Python、Swift、Flutter、C/C++ 与 Docker 项目，双层依赖体检即时报错 |
| 效率与开发 | [`todo-workspace`](./plugins/todo-workspace) | 待办清单 | 侧边栏直达三栏待办工作区、角标计数、双语自然语言速记、清单/看板/日程/统计四视图、Markdown/JSON 导入导出与文件关联 |
| 隐私与安全 | `privacy-sanitizer` | 隐私脱敏卫士 | 图片 EXIF 风险检测与清除；文本/日志前后 `diff_viewer` 打码对比、命中统计与自定义通配符规则 |
| 隐私与安全 | `local-vault-encrypt` | 密信胶囊 | 双页签加密/解密、口令强度条、实时伪装封面画布与封签 QR 预览，兼容解密旧版 `.mevault` |
| 效率与开发 | `repo-pack-for-ai` | AI 源码打包器 | 5 套忽略预设、可勾选文件清单、Token/体积预算与实时 Markdown/XML 预览 |
| 效率与开发 | `folder-diff-compare` | 文件与目录找不同 | 分类计数筛选、可排序对比表、`diff_viewer` 并排/统一差异与 Markdown 报告 |
| 视觉与画布 | `shot-beautifier` | 截图精装美化器 | 自动添加渐变背景、圆角阴影、macOS 窗口栏与水印 |
| 视觉与画布 | `photo-grid-contact` | 九宫格切图与胶片联系表 | 九宫格/3:4 切图 + 读取 EXIF 拼胶片联系表 |
| 视觉与画布 | `code-card-snap` | 代码与笔记颜值卡片 | 代码/Markdown 转带窗口样式与语法着色的分享长图 |
| 视觉与画布 | `icon-asset-slicer` | 全套图标与表情包切图机 | 主色自动推荐底色、圆角/留白/方形裁剪实时合成与多尺寸网格预览（macOS/iOS/Web/微信） |
| 文档与媒体 | [`office-preview`](./plugins/office-preview) | office预览拓展 | 超级预览与信息面板专用：Word 分页滚动（大图自动压缩）、传统 Excel 可选文字细网格、PPT 完整/简版工作台与 HiDPI `preview-v1` 兜底 |
| 文档与媒体 | `pdf-watermark-shield` | PDF 防泄密满屏水印 | PDF 拆页铺满斜向自定义防盗水印并合并回新 PDF |
| 文档与媒体 | `video-contact-sheet` | 视频剧情缩略图墙 | 实时画布预览、自由行列（2–6）、调色/水印/时间码与多视频抽帧合成 |
| 网络与 AI | `quick-upload-link` | 图床与文件快传 | 可选压 WebP + 自定义 HTTP 上传、可调色分享 QR、多格式一键复制与历史搜索 |
| 网络与 AI | `ai-pdf-assistant` | PDF 智能速读与翻译 | 本地先验 OCR 原文 + 提示词预设 + Markdown 摘要/合同体检/双语翻译 |
| 网络与 AI | `ai-media-transcribe` | 音视频转字幕与纪要 | 自动抽音 + Whisper 转写 + 纪要风格预设与 Markdown/SRT 双页签 |
| 网络与 AI | `ai-image-helper` | 图片 AI 抠图与智能命名 | 抠图前后拉帘对比检查透明边缘 + 视觉大模型预设提示词起名打标 |
| 交互式面板 | `cover-studio` | 封面排版工坊 | 双栏面板浏览封面模板、编辑标题并合成多比例封面 |
| 交互式面板 | `folder-asset-picker` | 文件夹免费素材与图标下载器 | 双栏面板直连 Iconify 搜索矢量图标并批量下载到当前目录 |

## 历史归档

- [`legacy-csharp/`](./legacy-csharp)：早期 API v2 (.NET / C#) 的 `SimplePlugin` 与 `AccountPlugin` 示例，仅作历史参考。

## SDK 实战反馈

开发与本机实机验证过程中发现的 SDK / 文档 / 宿主改进建议详见 [SDK_FEEDBACK.md](./SDK_FEEDBACK.md)。
