# Mac Explorer Plugins & Official Examples（API v3 · Wasm）

Mac Explorer 官方插件示例与实用插件合集，基于 [MacExplorer开放平台 · 开发文档](https://macexplorer.top/developers/docs) 与 `MacExplorer-PluginSDK-2.3.0`（Rust Guest SDK `macexplorer_plugin_sdk` v3.6.0）构建。所有插件编译为平台无关的 `wasm32-wasip1` 字节码，免签名公证，一次打包全架构通用（macOS Apple Silicon & Intel、Windows `x64` & `arm64`）。

- 官网：https://macexplorer.top/
- 插件市场：https://macexplorer.top/developers/
- 开发文档：https://macexplorer.top/developers/docs
- SDK 下载：https://macexplorer.top/developers/sdk
- 开发者中心（上传发布）：https://macexplorer.top/developers/console
- 插件市场 API：`https://thankful.top/api/PluginMarket/`（网页端暂不可用时，可依次调用 `Login` → `UploadToken` → 直传七牛 `uploadUrl` → `Complete` 发布）

> 自 SDK v2.1.0 起，官方 SDK 压缩包不再内置 `examples/` 目录，全部官方入门、A2UI 声明式界面、受控命令行（`process:exec`）及社区实战插件均统一维护在本仓库。

## 快速开始

```bash
# 1. 下载官方 SDK v2.3.0（含 Rust Guest SDK v3.6.0 与 NativeAOT mexplug-pack）
./scripts/setup-sdk.sh
# 本地已有压缩包时也可：./scripts/setup-sdk.sh --local /path/to/MacExplorer-PluginSDK-2.3.0.zip

# 2. 运行全部纯 Rust 单元测试（含 mock_host 离线测试）
cargo test --workspace

# 3. 编译并打包指定插件（不传参数则打包全部 20 款）
./scripts/build-plugin.sh image-compare svn-workspace wasm-simple-plugin
```

打包产物位于 `artifacts/<plugin-name>/<plugin-name>-<version>.mexplug`，在 Mac Explorer 中打开 **「设置 → 插件 → 导入插件 (.mexplug)…」** 即可安装使用。

## 官方入门与 A2UI 样板（3 款）

| 推荐场景 | 插件目录 | 名称 | 涵盖的核心能力 |
| :--- | :--- | :--- | :--- |
| 入门最小模板 | [`plugins/wasm-simple-plugin`](./plugins/wasm-simple-plugin) | Wasm 工具示例 | 声明式表单、文件读写、SHA-256 摘要、文件夹 ZIP 打包、剪贴板 |
| A2UI 交互弹窗 | [`plugins/image-compare`](./plugins/image-compare) | 图片重叠对比 | A2UI 弹窗 Surface、零延迟 `compare_canvas`（拉帘/叠图/并排/像素差值/闪烁）、缩放平移与导出 |
| A2UI 完整工作区 + CLI | [`plugins/svn-workspace`](./plugins/svn-workspace) | SVN 版本控制 | 侧栏扩展与角标、文件列表徽标、动态右键菜单、三栏工作区、`diff_viewer`、`process:exec` 受控命令行 |

## 实用插件合集（17 款）

| 分类 | 插件目录 | 名称 | 核心功能 |
| :--- | :--- | :--- | :--- |
| 效率与开发 | [`dev-launcher`](./plugins/dev-launcher) | 开发项目启动器 | 轻量启动/重编译 C#/.NET、前端、Rust、Go、Java、Python、Swift、Flutter、C/C++ 与 Docker 项目，双层依赖体检即时报错 |
| 隐私与安全 | `privacy-sanitizer` | 隐私脱敏卫士 | 图片清除 EXIF/GPS；日志/文档敏感信息自动打码 |
| 隐私与安全 | `local-vault-encrypt` | 密信胶囊 | 图种隐身（藏进普通 PNG 封面图）与浏览器零依赖 HTML 离线自解压，兼容解密旧版 `.mevault` |
| 效率与开发 | `repo-pack-for-ai` | AI 源码打包器 | 一键打包项目目录为带目录树与 Token 估算的 Markdown |
| 效率与开发 | `folder-diff-compare` | 文件与目录找不同 | 双文件/双文件夹哈希递归对比与 Markdown 报告 |
| 视觉与画布 | `shot-beautifier` | 截图精装美化器 | 自动添加渐变背景、圆角阴影、macOS 窗口栏与水印 |
| 视觉与画布 | `photo-grid-contact` | 九宫格切图与胶片联系表 | 九宫格/3:4 切图 + 读取 EXIF 拼胶片联系表 |
| 视觉与画布 | `code-card-snap` | 代码与笔记颜值卡片 | 代码/Markdown 转带窗口样式与语法着色的分享长图 |
| 视觉与画布 | `icon-asset-slicer` | 全套图标与表情包切图机 | 一键切出 macOS/iOS/Web Favicon/微信表情包全套尺寸 |
| 文档与媒体 | `pdf-watermark-shield` | PDF 防泄密满屏水印 | PDF 拆页铺满斜向自定义防盗水印并合并回新 PDF |
| 文档与媒体 | `video-contact-sheet` | 视频剧情缩略图墙 | 提取视频关键帧合成 3×3 / 4×4 预览墙 |
| 网络与 AI | `quick-upload-link` | 图床与文件快传 | 可选压 WebP + 自定义 HTTP 上传并自动复制链接 |
| 网络与 AI | `ai-pdf-assistant` | PDF 智能速读与翻译 | 提文字 + OpenAI 兼容接口摘要/合同体检/双语翻译 |
| 网络与 AI | `ai-media-transcribe` | 音视频转字幕与纪要 | 抽音频 + Whisper 兼容转 `.srt` 字幕与会议纪要 |
| 网络与 AI | `ai-image-helper` | 图片 AI 抠图与智能命名 | Remove.bg 兼容去背景 + 视觉大模型自动起名打标 |
| 交互式面板 | `cover-studio` | 封面排版工坊 | 双栏面板浏览封面模板、编辑标题并合成多比例封面 |
| 交互式面板 | `folder-asset-picker` | 文件夹免费素材与图标下载器 | 双栏面板直连 Iconify 搜索矢量图标并批量下载到当前目录 |

## 历史归档

- [`legacy-csharp/`](./legacy-csharp)：早期 API v2 (.NET / C#) 的 `SimplePlugin` 与 `AccountPlugin` 示例，仅作历史参考。

## SDK 实战反馈

开发与本机实机验证过程中发现的 SDK / 文档 / 宿主改进建议详见 [SDK_FEEDBACK.md](./SDK_FEEDBACK.md)。
