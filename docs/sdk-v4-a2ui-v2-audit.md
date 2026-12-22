# Mac Explorer Plugin SDK v4 / A2UI v2 第三方开发者视角迁移与审计报告

> 审计日期：2026-12-22
> 第一阶段审计视角：第三方插件开发者（严格仅阅读 `vendor/sdk/` 与 `plugins/`，未查阅宿主源码）
> 第四阶段（本文更新）：已完成全部 6 款插件的隔离环境真机 GUI 核验（含浅/深色主题共 4 轮验证，`plugin-v4-smoke-v4` 19/19 通过、0 错误、18 张截图）；已修复并实测确认 6 处宿主渲染/数据绑定/样式缺陷与 5 款插件的界面细节打磨（升至 `3.0.2` / `2.0.2`）。
> 配套仓库：`Mac-Explorer-Plugins`

---

## 1. 全量插件盘点与已重构清单

仓库 `plugins/` 共 **20 款** 插件。本次已将 **9 款** 旧版 API v3 插件完整重构为 **API v4 / A2UI v2**（`dev-launcher` 已为既有 API v4 / 2.0.1，未重写，仅作 v4 参照，合计 **10 款** API v4 插件）。

### 1.1 已重构为 API v4 / A2UI v2 的 9 款插件（SDK v3.1.0 / Rust SDK v4.1.0）

| 插件 (`slug`) | 版本演进 | 最新产物路径 | SHA-256 | 原 UI 形态 → 新 UI 形态 | 核心验证的 API v4 / A2UI v2 特性（含二轮修复） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `wasm-simple-plugin` | `2.0.0` → `3.0.0` → `3.0.1` → `3.0.2` | `artifacts/wasm-simple-plugin/wasm-simple-plugin-3.0.2.mexplug` | `9c54cb0ea1c0f0b5668b66267133dfa8559370159139abeeff39160be9c41045` | `form` → `SurfaceV2`（`copy-text`） | `sizeToContent: "height"`、`host::capabilities()`、`progress_bar`/`progress_ring`、`markdown`（`3.0.2` 移除 `max_height` 消除多余滚动条）、`code_block`、`checkbox`、`file_picker`（`.accept_extensions` / 文案缩短为「选择…」）、`localOn`、`PluginSurfaceV2Schema`/`PluginSurfaceShortcut` 构建器、`validate_surface_v2`、`default_capabilities_json()` |
| `image-compare` | `1.0.0` → `2.0.0` → `2.0.1` → `2.0.2` | `artifacts/image-compare/image-compare-2.0.2.mexplug` | `f5e4605b814cdc181c72d7cb124e21839a1b0e1bc039c4fdf04a06a1d729c568` | `surface_v1` → `SurfaceV2` | `flex`（`2.0.2` 为 `side_stage` 增加 `align_items("stretch")` 修复并排模式高度塌缩）、`ui_v2::zoom_viewport`、`ui_v2::compare_slider`、`ui_v2::local_button`（`2.0.2` 去重标题栏与工具栏重复按钮）、`expr`、`shortcuts`（`D1`–`D5` / `r` / `s`）、`PluginUiAction::*`、`canvas_render_typed`、`validate_surface_v2` |
| `cover-studio` | `1.0.0` → `2.0.0` → `2.0.1` → `2.0.2` | `artifacts/cover-studio/cover-studio-2.0.2.mexplug` | `3c0dd277ca6d436db0c32f7db6920b3c70b3e19197fb7d879f0cb62e95f8adb9` | `panel` + `form` → `SurfaceV2` | 实时 `canvas` + `canvas_render_typed`、`{ "$bind" }` / `{ "$expr" }`、`tile` JSON 对象（`canvas_tile` + `opacity` 表达式显隐）、完整 8 种 `blendMode`、`pointerDrag`、`bind_x`/`bind_y`、`checkerboard`、`replace_node`、`2.0.2` 拓宽左栏并固定右侧底部「导出高清封面」操作栏、`validate_surface_v2` |
| `photo-grid-contact` | `1.0.0` → `2.0.0` → `2.0.1` → `2.0.2` | `artifacts/photo-grid-contact/photo-grid-contact-2.0.2.mexplug` | `b42448926f8dd4bda4f6a37412040ba06711c2f03834dfbbbf64188cd27299e2` | `form` → `SurfaceV2` | 实时 `canvas` 切分辅助线、`responsive_grid` + `repeat`（`$item`/`$index`/`$count`/`$parent.showExif`；`2.0.2` 徽标改为 1-based `#1/3`）、`drop_zone` 解析 `payload.files` 并追加预览墙、链式样式修饰器、`canvas_render_typed`、`validate_surface_v2` |
| `folder-asset-picker` | `1.0.0` → `2.0.0` → `2.0.1` → `2.0.2` | `artifacts/folder-asset-picker/folder-asset-picker-2.0.2.mexplug` | `7a8d2db04ba92b27aac8b9a6eab87fe3efc5af4f909d1969f28010a59942da05` | `panel` + `form` → `SurfaceV2` | `responsive_grid` + `repeat`（`$item`/`$index`/`$count`/`$parent.exportFormat`；`2.0.2` 徽标改为 1-based `#1/24`）、`ui_v2::image_url`（`2.0.2` 追加 `&color=%2364748B` 适配浅深主题）+ `fallbackPath` + `adaptive_thumbnail`、`drop_zone` 本地 SVG 着色导出 PNG、`gt("queueCount", 0.0)`、`http_download_with_timeout`、`canvas_render_typed`、`validate_surface_v2` |
| `svn-workspace` | `1.0.2` → `2.0.0` → `2.0.1` → `2.0.2` | `artifacts/svn-workspace/svn-workspace-2.0.2.mexplug` | `912ac58806dd898035cf425c3c9c4959cf9c3be9a75d0fe18df7f261d4ebeeb5` | `surface_v1` → 全量 `SurfaceV2`（**完整保留 1.0.2 未提交的 `changes_list` 紧凑间距改动**） | `workspace_split`、`tabs`、`list`、`table`、`expander`、`ui_v2::diff_viewer`、`ui_v2::commit_input`（`2.0.2` Windows 下显示 `Ctrl+Enter`）、`PluginUiAction::ghost`、`PluginConfirmModal::new`、`req.data_strings`、快捷键 `D1`/`D2`、`invoke_menu` 切至 `open_surface_v2`、`2.0.2` `svn log -r HEAD:1` 立即显示新提交 |
| `code-card-snap` | `1.0.2` → `2.0.0` | `artifacts/code-card-snap/code-card-snap-2.0.0.mexplug` | `3d693f87948ea7b723b527a31714199004b13b7b2350416a0d777528ec0266d9` | `form` → `SurfaceV2` 实时画布工坊 | `workspace_split`、实时 `canvas`、`replace_node`、多文件切换（`上一份`/`下一份`）、`segmented_stretch`、`number_input`（`px`/`行`）、`toggle`、`canvas_render_typed`、`localOn` 防重复点击、按平台选 `Consolas`/`Menlo`、`validate_surface_v2` |
| `shot-beautifier` | `1.0.0` → `2.0.0` | `artifacts/shot-beautifier/shot-beautifier-2.0.0.mexplug` | `5b8786a7e1c8b28b12a4cfac9b21c91b91b926f285233fe92d3b712a90a45a8e` | `form` → `SurfaceV2` 实时画布工坊 | `workspace_split`、实时 `canvas` + 零 IPC `{ "$bind": "watermark" }` / `{ "$bind": "cornerRadius" }` / `{ "$expr" }`、6 套渐变主题 `select`、多图切换（`上一张`/`下一张`）、`canvas_render_typed`、`localOn` 防重复点击、`validate_surface_v2` |
| `pdf-watermark-shield` | `1.0.1` → `2.0.0` | `artifacts/pdf-watermark-shield/pdf-watermark-shield-2.0.0.mexplug` | `89a115492448ade627b71042ef817b099e347dcac5cc1758901f5457967a0259` | `form` → `SurfaceV2` 实时 PDF 水印工坊 | `workspace_split`、首页 PDF 栅格化底图 + 纸张细边、原生 `canvas_tile` 平铺层 + 零 IPC `text`/`color`/`opacity`/`rotation` 绑定、`color_picker` + `secondary` 快捷预设、`pdf.toImages`/`pdf.fromImages`、`canvas_render_typed`、`validate_surface_v2` |

> 注：第一阶段因 SDK 缺少 `open_surface_v2` 而暂留 v1 的 `svn-diff` / `svn-history` 右键弹窗已在 `2.0.1` 中全部升级为 `PluginSurfaceV2Schema`；第一阶段在宿主源码排查中发现的 `cover-studio` `tile` 布尔值缺陷及 `image-compare`/`svn-workspace` 顶排数字键命名问题（`"1"`→`"D1"`）也已全部修复。

### 1.2 其余 11 款插件现状与迁移动机评估

| 插件 (`slug`) | 当前版本 / API | UI 形态 | 状态与说明 |
| :--- | :--- | :--- | :--- |
| `dev-launcher` | `2.0.1` / API v4 | `surface_v2` + `form` + `result_view` | 既有 v4 参照实现，本次未修改 |
| `video-contact-sheet` | `1.0.0` / API v3 | `form`（`tools:media` + `tools:canvas`） | 表单参数简洁，可按需保留 v3 或后续升级 |
| `local-vault-encrypt` | `2.0.0` / API v3 | `form` + `result_view` | 涉及大文件加密/隐写与 1360 行逻辑，表单交互已满足，迁 v4 收益有限 |
| `privacy-sanitizer` | `1.0.0` / API v3 | `form` + `result_view` | 简洁表单 + 摘要，向下兼容运行稳定 |
| `repo-pack-for-ai` | `1.0.0` / API v3 | `form` + `result_view` | 简洁表单 + 摘要，向下兼容运行稳定 |
| `folder-diff-compare` | `1.0.0` / API v3 | `result_view` | 纯执行 + 结果摘要，无需常驻 `SurfaceV2` |
| `icon-asset-slicer` | `1.0.0` / API v3 | `form` | 简洁表单，向下兼容运行稳定 |
| `quick-upload-link` | `1.0.0` / API v3 | `form` + `result_view` | 简洁表单 + 结果摘要 |
| `ai-image-helper` | `1.0.0` / API v3 | `form` + `result_view` | 简洁表单 + 结果摘要；后续若做流式对话可迁 `markdown` + `SurfaceV2` |
| `ai-media-transcribe` | `1.0.0` / API v3 | `form` + `result_view` | 同上 |
| `ai-pdf-assistant` | `1.0.0` / API v3 | `form` + `result_view` | 同上 |

### 1.3 API v4 / A2UI v2 特性覆盖矩阵（已迁移 6 款插件）

| 特性维度 | `wasm-simple-plugin` | `image-compare` | `cover-studio` | `photo-grid-contact` | `folder-asset-picker` | `svn-workspace` |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `apiVersion: 4` / `SurfaceV2` | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| `host::capabilities()` | ✅ | — | — | — | — | — |
| `sizeToContent` | ✅ (`height`) | — | — | — | — | — |
| `flex` / `workspace_split` | ✅ (`flex`) | ✅ (`flex`) | ✅ (`workspace_split` + `flex`) | ✅ (`flex`) | ✅ (`flex`) | ✅ (`workspace_split`) |
| `tabs` / `table` / `expander` | — | — | — | — | — | ✅ |
| `responsive_grid` / `repeat` | — | — | ✅ (`repeat`) | ✅ | ✅ | — |
| `$item` / `$index` / `$count` / `$parent` | — | — | ✅ (`$item`) | ✅ (全 4 项) | ✅ (全 4 项) | — |
| `drop_zone` | — | — | — | ✅ | ✅ | — |
| `imageUrl` / `fallbackPath` / `adaptiveThumbnail` | — | — | — | — | ✅ | — |
| `zoom_viewport` / `compare_slider` | — | ✅ | — | — | — | — |
| `diff_viewer` | — | — | — | — | — | ✅ |
| `canvas` 实时 `{ "$bind" }` / `{ "$expr" }` | — | — | ✅ | ✅ | — | — |
| `canvas` `rotation`/`anchor`/`blendMode`/`tile`/`bindX`/`bindY` | — | — | ✅ | — | — | — |
| `color_picker` / `number_input` / `checkbox` / `file_picker` | ✅ (`checkbox`/`file_picker`) | — | ✅ (`color_picker`/`number_input`) | ✅ (`number_input`) | ✅ (`color_picker`/`number_input`) | — |
| `progress` / `markdown` / `code_block` | ✅ | — | — | — | — | — |
| `localOn` 防重复点击 + `Err` 复位 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| `shortcuts` | ✅ | ✅ | — | — | — | ✅ |
| `patchNodes` | — | — | ✅ | — | — | — |
| `sendDataKeys` | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| `child_surface_v2` | — | — | — | — | — | ✅ |

---

## 2. 验证结果汇总（SDK v3.1.0 / Rust SDK v4.1.0）

### 2.1 SDK 与宿主侧验证
- `FKFinder/Plugins/SdkRust`：`cargo test` → **5 passed / 0 failed / 0 ignored**（0 警告）
- `FKFinder/Tools/PluginSdk/test_sdk_release.py` → **12 tests OK**
- `FKFinder` 宿主测试（`dotnet test Tests/MacExplorer.Tests/MacExplorer.Tests.csproj`，注意 MTP 忽略 `--filter` 执行了全量测试）：`1521 passed / 3 failed / 1077 skipped`；**插件相关测试 0 失败**（3 项失败为既有的无关用例：`HomeGlassAppearanceTests`、`FeatureUpgradeTests` Unix Socket 路径超长、`ViewTransitionMotionTests`）
- `MacExplorer-PluginSDK-3.1.0.zip` 构建（含 `arm64` + `x86_64` Universal NativeAOT `mexplug-pack`）与 `verify_sdk.py` 独立无 .NET 验包：**通过**（0 警告 / 0 错误），并已通过 `./scripts/setup-sdk.sh --local` 安装至 `vendor/sdk/`
- `FileConversionWasm`：补齐 `PluginPreparation.surface_v2: None` 后已重新编译通过

### 2.2 `cargo test --workspace`（`Mac-Explorer-Plugins`）

- 结果：**通过**（Exit Code 0，总计 **59 passed / 0 failed / 1 ignored**，0 警告）
- 被忽略用例：`dev_launcher_plugin::tests::real_machine_e2e_verify_all_mock_projects`（原仓库自带真机测试，未改动）
- 编译警告：**0 warnings**

### 2.3 `./scripts/build-plugin.sh`（Wasm 编译 + `mexplug-pack` 打包）

6 款插件全部完成 `wasm32-wasip1 --release` 编译与 `vendor/sdk/tools/mexplug-pack`（3.1.0）打包校验，均 Exit Code 0：

- `wasm-simple-plugin-3.0.2.mexplug` → `9c54cb0ea1c0f0b5668b66267133dfa8559370159139abeeff39160be9c41045`
- `image-compare-2.0.2.mexplug` → `f5e4605b814cdc181c72d7cb124e21839a1b0e1bc039c4fdf04a06a1d729c568`
- `cover-studio-2.0.2.mexplug` → `3c0dd277ca6d436db0c32f7db6920b3c70b3e19197fb7d879f0cb62e95f8adb9`
- `photo-grid-contact-2.0.2.mexplug` → `b42448926f8dd4bda4f6a37412040ba06711c2f03834dfbbbf64188cd27299e2`
- `folder-asset-picker-2.0.2.mexplug` → `7a8d2db04ba92b27aac8b9a6eab87fe3efc5af4f909d1969f28010a59942da05`
- `svn-workspace-2.0.2.mexplug` → `912ac58806dd898035cf425c3c9c4959cf9c3be9a75d0fe18df7f261d4ebeeb5`
- `code-card-snap-2.0.0.mexplug` → `3d693f87948ea7b723b527a31714199004b13b7b2350416a0d777528ec0266d9`
- `shot-beautifier-2.0.0.mexplug` → `5b8786a7e1c8b28b12a4cfac9b21c91b91b926f285233fe92d3b712a90a45a8e`
- `pdf-watermark-shield-2.0.0.mexplug` → `89a115492448ade627b71042ef817b099e347dcac5cc1758901f5457967a0259`

### 2.4 `mexplug-pack` 新版命令与负向校验实测

| 用例 | 输入 | 实际输出 | Exit Code |
| :--- | :--- | :--- | :---: |
| 1 | `--version` | `mexplug-pack (MacExplorer.PluginSdk 3.1.0, API v1–v4, Wasm API v3–v4, A2UI v2)` | 0 |
| 2 | `--help` | 完整中文用法（含 `--check` / `--version` / `--help`） | 0 |
| 3 | `--check`（`apiVersion: 99`） | `清单字段 apiVersion 无效（当前值：99），支持范围：1–4（Wasm 插件推荐 3 或 4）。` | 1 |
| 4 | `--check`（`unknown:perm`） | `清单 permissions 包含未识别的权限声明：unknown:perm。合法权限：clipboard, files:modify-in-place, ...` | 1 |
| 5 | `--check`（`maxMemoryMb: 9999`） | `limits.maxMemoryMb 超出允许范围（当前值：9999），允许范围：16–512。` | 1 |
| 6 | `--check`（空 `commands` 且无 `contributions`） | `commands 为空时，必须在 contributions 中声明至少一个 sidebarItems 或 contextMenus 扩展点入口。` | 1 |
| 7 | `verify_sdk.py`（路径越界/符号链接/Mach-O/坏 wasm/超 50 KB 图标/非 PNG） | 全部精确拦截 | 1 |

### 2.5 隔离环境真机 GUI 核验与宿主修复（Pass 1 → 修复 → Pass 4）

使用独立 `MACEXPLORER_TEST_ROOT` + 真实 macOS Avalonia 宿主运行时 + `MacExplorer.PluginWorker` 导入全部 6 款插件并逐一截图核验（未修改正在运行的 `/Applications/Mac Explorer.app` 与用户真实已安装插件目录）。

#### Pass 1–2 检出的 6 类问题与根因
1. **`canvas` 逻辑尺寸误当成控件布局尺寸**（`cover-studio` 1920×1080 预览被裁切、`photo-grid-contact` `slice-grid` 顶部工具栏被挤没）：`PluginSurfaceRenderer.cs` 的 `ApplyStyleAndLayout` 对 `canvas` 错误应用了 `props["width"]` / `props["height"]`。
2. **`line` 图层忽略 `opacity`**（`slice-grid` 同时画出 3×3 与 2×2 的全部 6 条参考线）：`PluginCanvasRenderer.cs` 的 `DrawLineLayer` 未读取并应用 `opacity`。
3. **远程 SVG 图标无法解码**（`folder-asset-picker` 24 张 Iconify `.svg` 卡片空白）：`PluginRemoteImageLoader.cs` 仅调用位图解码器，未走 `SafeSvgLoader` SVG 光栅化。
4. **顶层 `repeat` 内 `$parent.<key>` 无法解析与响应式订阅**（`photo-grid-contact` 缺失 `960×640` EXIF 行、`folder-asset-picker` 缺失 `svg` 格式角标）：`PluginDataModel.cs` 在 `scope.Parent == null` 时直接返回 `null`，且 `CollectDependencies` 跳过了 `$` 前缀路径。
5. **`repeat` 缓存未追踪 `Index`/`Count`**（`photo-grid-contact` 拖入第 4 张图后，前三张旧卡仍显示 `#1/3`、`#2/3`、`#3/3` 而新卡为 `#4/4`）：`BuildRepeat` 复用缓存节点时仅比较 `key` 和 `Item` JSON。
6. **文件列表紧凑行 `CheckBox` 底部被裁切且偏下 4px**（`svn-workspace` `changes_list` 中 `README.md` 与 `notes.txt` 复选框底边平切、仅 12px 高、对勾贴底）：`PluginSurfaceRenderer.Data.cs` 将 `CheckBox` 强制设为 `20px` 高，但 Avalonia Fluent 默认 `CheckBox` 模板内部包含固定 `Height="32"` 的占位容器。
7. **插件排版细节**：`wasm-simple-plugin` markdown 多余滚动条、`image-compare` 并排对比高度塌缩与按钮重复、`cover-studio` 左栏偏窄与导出按钮未吸底、两款网格插件徽标为 0-based、Iconify SVG `currentColor` 在深色下对比度偏弱。

#### 已落地并实测通过的宿主修复（`FKFinder`）
- `Controls/PluginUi/PluginSurfaceRenderer.cs`：`canvas` 节点跳过 `props["width"]`/`props["height"]`，仅保留 `style?.Width`/`style?.Height`。
- `Services/Plugins/Capabilities/PluginCanvasRenderer.cs`：`DrawLineLayer` 读取并钳制 `opacity`（`0..1`，`<= 0.001f` 直接跳过绘制）。
- `Controls/PluginUi/PluginRemoteImageLoader.cs`：新增 `LooksLikeSvg` 与 `DecodeSvgBitmap`（复用 `SafeSvgLoader.Load` → `SKSurface` → `WriteableBitmap`）。
- `Controls/PluginUi/PluginDataModel.cs`：顶层 `scope.Parent == null` 时 `$parent.<key>` 回退到根 `DataModel`，并在 `CollectDependencies` 中去掉 `$parent.` 前缀建立响应式订阅。
- `Controls/PluginUi/PluginSurfaceRenderer.Data.cs`：`BuildRepeat` 缓存元组补入 `Index`/`Count`，数组数量或顺序变化时正确重建并刷新 `$index`/`$count`；文件列表行复选框改用全局 `CheckBox.compact`。
- `Assets/ComponentStyles.axaml`：新增全局 `CompactCheckBoxTemplate` / `CompactCheckBoxTheme` / `CheckBox.compact`（居中 `16×16`、无 Fluent 内部 `Height="32"` 占位行，复用主题色与独立 `CompactCheckMark` 矢量路径）。

#### Pass 3–4 实测结果（`plugin-v4-smoke-v3` / `plugin-v4-smoke-v4`）
- `report.json`：`success: true`、**19/19 checks 通过、0 errors、18 张截图**（浅/深色全覆盖，插件日志为空）。
- 视觉目检全部确认通过：
  - `wasm-simple-plugin`：无多余滚动条，高度自适应 `592px`；
  - `image-compare`：标题栏/工具栏按钮去重，`D3` 并排双图满高、`D4` 像素差值清晰；
  - `cover-studio`：1920×1080 封面完整呈现、平铺水印与 `multiply` 混合模式正常、底部导出按钮固定可见；
  - `photo-grid-contact`：`slice-grid` 顶部工具栏恢复且仅显示 3×3 辅助线；`contact-sheet` 浅/深色与 `$parent.showExif`（`960×640`）正常，拖入第 4 张后四张卡徽标全部刷新为 `#1/4`–`#4/4` 且 `dropped-extra.png` 缩略图完整显示；
  - `folder-asset-picker`：浅/深色下全部 24 个 Iconify SVG 图标与 `svg` 格式角标清晰完整；
  - `svn-workspace`：浅/深色 `changes_list` 复选框实测 `16px` 高、在 `24px` 行内上下各留 `4px` 精确居中、无裁切且对勾清晰，与 `M`/`?` 角标和箭头左缘对齐，右键 `diff`/`history` 真实 `openSurfaceV2` 弹窗渲染正常。
- 仅余 2 处极轻微文案省略（不影响功能）：`wasm-simple-plugin`「选择…」尾部省略号略紧、`cover-studio` 下拉「B 站 / YouTube 冲击封…」末字略省略。

### 2.6 端到端真实功能验证与 Windows 通用性审计

#### 真实宿主 + `MacExplorer.PluginWorker` 端到端功能实测（`PluginV4FuncRunner`）
- 结果：**`success: true`，31 / 31 全部通过，0 失败**（校验真实磁盘文件、图像解码宽高、ZIP 条目、SHA-256、远程 Iconify HTTP 下载与真实 `svn` CLI 操作）：
  - `wasm-simple-plugin 3.0.2`：`preview_names`、`copy-text`（转大写 + `_v4` 写出 2 份真实文件）、`sha256`（与 .NET `SHA256.HashData` 完全一致）、`pack-folder`（真实 `.zip` 含 `alpha.txt`/`beta.txt`）。
  - `image-compare 2.0.2`：`swap`、`reset_view`、`export` 三模式（`curtain` `960×640`、`overlay` `960×640`、`side_by_side` `1932×640`）。（注：`diff`/`flicker` 模式目前导出回退到 `curtain`，不报错，可作后续功能增强。）
  - `cover-studio 2.0.2`：`search_templates("小红书")`、`select_template`（返回 `replace_node`）、`update_badge_pos(0.72, 0.28)`、开启平铺水印导出 `png`/`jpg`/`webp`（均 `1200×1600`）。
  - `photo-grid-contact 2.0.2`：`slice-grid` 3×3 JPG（9 张真实分片，`320×213`–`320×214`）、`drop_photos` 追加第 4 张后 `contact-sheet` 合成（`1180×976`）。
  - `folder-asset-picker 2.0.2`：`search("star")`（真实 Iconify 返回 24 条）、`load_more`（24→48）、`quick_download("both")`（真实 `.svg` + 着色 `128×128` `.png`）、`toggle_queue` ×2 + `download_queue`（2 张 `64×64` `.png` 且队列清零）、`drop_local_svg`（本地 SVG 着色导出 `128×128` `.png`）。
  - `svn-workspace 2.0.2`：初始 2 项变更 → 真实 `svn add notes.txt` → `ctx_copy_path` 发射 `copy_text` → 真实 `svn commit`（工作副本变干净）→ 切「历史」立即查到 `r2` 与 2 个变更文件 → `search_history` 精确命中 1 条 → `revert` 确认弹窗与真实 `svn revert` → 右键 `diff`/`history` 返回真实 `openSurfaceV2`。
- **实测捕获并修复的真 BUG**：`svn-workspace` 此前 `svn log` 未加 `-r HEAD:1`，导致提交后工作副本根目录停留在旧 `BASE` 版本，用户刚提交完切到「历史」看不到最新提交；已在 `2.0.2`（`src/svn.rs`）补齐 `-r HEAD:1` 并复测通过。

#### Windows 通用性静态审计（未在 Windows 真机运行）
- **插件侧**：6 款插件均为 `wasm32-wasip1`，零硬编码 `/usr/`、`/opt/`、`/tmp/`、`sips`、`osascript`、`pbcopy`、`open`、`zsh` 等 macOS 专属路径/命令；文件系统均走 `/work/*`、`/data/*`、`/in/*` 虚拟路径；`shortcuts` 均仅使用跨平台无修饰键（`Enter`、`D1`–`D5`、`r`、`s`）。`svn-workspace` 已封装 `host::path_info`/`path_join`/`path_equals`/`path_relative` 并含 Windows 盘符与 UNC 路径单测；本次额外修复其提交框占位符在 Windows 下显示 `Ctrl+Enter`（`2.0.2`）。
- **宿主侧**：`PluginProcessCapability.cs` 在 Windows 下自动探测 `.exe`/`.cmd`/`.bat` 及 `TortoiseSVN\bin`、`SlikSvn\bin`、`VisualSVN\bin`、`scoop\shims`、`PATH`；`PluginCanvasRenderer.cs` 在 Windows 下回退 `Microsoft YaHei UI` → `Segoe UI`；`PluginSurfaceRenderer.*.cs` 等宽字体含 `Consolas`；`PluginSurfaceRenderer.Controls.cs` 的 `commit_input` 同时接受 `Meta+Enter` 与 `Ctrl+Enter`；`PluginRemoteImageLoader.cs` SVG 解码与 `ComponentStyles.axaml` 的 `CheckBox.compact` 均为纯跨平台 Skia / Avalonia 实现。
- **后续可选改进**：`Views/PluginSurfaceView.cs` 快捷键解析可增加 `"Primary"` 修饰键别名（macOS 映射 `Meta`、Windows 映射 `Control`），方便未来使用组合键的插件一套声明两端通用。

### 2.7 新增 3 款画布插件（`code-card-snap` / `shot-beautifier` / `pdf-watermark-shield`）真机 UI 与导出验证（`Canvas3Verify`）
- 结果：**`success: true`，6 / 6 通过，0 失败，6 张浅/深色截图（2 轮打磨后复验）**
  - `code-card-snap 2.0.0`：浅色 `暗夜终端`（20px）与深色 `北欧深蓝`（24px）中英文代码高亮对齐清晰；「最多行数」补齐 `行` 后缀使三枚输入框对齐；批量导出 2 张有效 PNG（`797×441`、`784×367`）。
  - `shot-beautifier 2.0.0`：切换第 `2/2` 张截图与 `极光深海` 主题、圆角 `24px`、零 IPC 底部水印 `Captured with Mac Explorer` 实时生效；导出 2 张有效精装图（`1128×842`）。
  - `pdf-watermark-shield 2.0.0`：真实 2 页 PDF 第 1 页栅格化为底图（加 `#CBD5E1` 纸张细边避免浅色背景融边），`color_picker` + `secondary` 预设按钮 + 原生 `canvas_tile` 平铺层实时切换 `科技蓝 #2563EB` / `-25°` / `30%` / `密集` 效果正常；导出真实水印 PDF（`691,368 B`，`%PDF-1.3`）。
- 跨平台说明：3 款插件均无 macOS 专属路径或命令，全部走虚拟路径与跨平台 `canvas_render_typed`；`code-card-snap` 继续按宿主平台切换 `Consolas`/`Menlo`；`pdf-watermark-shield` 导出改为与预览一致的原生 `tile` 文字层，直接复用宿主跨平台中文字体回退（Windows `Microsoft YaHei UI` / macOS `PingFang SC`）。

---

## 3. SDK 与文档不足清单（按 P0 / P1 / P2 分级）

### P0（阻塞迁移或极易导致运行时契约错误）

#### P0-1 · `canvas` 新增能力缺乏取值、枚举、单位与事件载荷说明
- **类别**：文档缺失
- **具体位置与复现说明**：`vendor/sdk/API.md:326-330`（对比 `plugins/cover-studio/src/lib.rs` 实时画布实现）。文中只列了属性名 `rotation`、`anchor`、`blendMode`、`tile`（`tileSpacingX`/`tileSpacingY`）、`bindX`/`bindY`、`pointerDown`/`pointerDrag`、`{ "$bind" }`、`{ "$expr" }`，但未说明：
  1. `rotation` 单位是角度（deg）还是弧度（rad），顺时针还是逆时针；
  2. `anchor` 是字符串枚举（如 `"center"`/`"topLeft"`）还是对象（如 `{ "x": 0.5, "y": 0.5 }`）；
  3. `blendMode` 支持哪些精确枚举值（如 `"normal"`/`"multiply"`/`"screen"`/`"overlay"` 还是 Skia `SKBlendMode` 名称）；
  4. `tile` 是布尔值还是对象；`tileSpacingX`/`tileSpacingY` 是中心间距还是额外缝隙；
  5. `{ "$bind" }` / `{ "$expr" }` 是否支持嵌套对象（如 `shadow.color`、`clipRect.width`），以及离线 `canvas.render` 是否会忽略它们；
  6. `pointerDown` / `pointerDrag` 触发的 `on.*` 事件 payload 字段名（如 `x`/`y` 还是 `nx`/`ny`），以及是 `0..1` 归一化坐标还是像素坐标。
- **影响**：第三方开发者无法仅凭文档写出保证正确渲染的实时画布插件（如 `cover-studio` 只能按常见惯例填写并加注警告）。
- **建议优化方案**：在 `API.md` 6.5 节补充一张完整的 `canvas` v2 属性与图层表、全部合法枚举值、示例 JSON 及 `pointerDown`/`pointerDrag` payload 样例。

#### P0-2 · `API.md` 与 `sdk.json` 多处版本声明滞后且自相矛盾，缺少 v4 完整示例
- **类别**：文档缺失 / 命名或契约不一致
- **具体位置与复现说明**：
  - `vendor/sdk/API.md:14` 仍写下载 `MacExplorer-PluginSDK-2.3.0.zip`（`sdk.json:2` 为 `3.0.0`）；
  - `API.md:27` 与 `API.md:257` 仍写 `macexplorer_plugin_sdk v3.6.0`（实际 `vendor/sdk/sdk/rust/Cargo.toml:3` 为 `4.0.0`）；
  - `API.md:55`、`62`、`111` 仍写 **`apiVersion` 固定为 `3`**，与 `API.md:295` 的 `"apiVersion": 4` 冲突；
  - `sdk.json:6` 写 `"minimumHostVersion": "2.0.35"`，而 `API.md:3` 写 API v4 需要 `Mac Explorer 2.0.44+`；
  - `API.md:285` 引用了 `sdk-v32-findings.md`，但 `vendor/sdk/` 中不存在该文件（断链）；
  - 全文没有一个完整的 `apiVersion: 4` `plugin.json` 示例，也没有完整的 Rust `SurfaceV2` 最小可运行示例。
- **影响**：新手开发者照着 `API.md` 第 3 节复制配置会直接建成 v3 插件；自动化工具读取 `sdk.json` 的 `minimumHostVersion` 会误判宿主兼容性。
- **建议优化方案**：将 `sdk.json` 的 `minimumHostVersion` 与 `API.md` 统一（明确区分 API v3 最低 `2.0.35` 与 API v4 最低 `2.0.44`），同步所有版本号与下载包名，修复或移除断链，并补充最小可运行 v4 清单 + Rust `SurfaceV2` 示例。

#### P0-3 · `PluginMenuInvokeResult` 缺少 `open_surface_v2` 字段
- **类别**：SDK 缺失 / 命名或契约不一致
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/surface.rs:556-571`。重构 `svn-workspace` 时，`invoke_menu`（右键菜单动作 `"diff"`、`"history"`）返回的是 `PluginMenuInvokeResult`，该结构体只有 `pub open_surface: Option<PluginSurfaceSchema>`（v1），没有 `open_surface_v2: Option<PluginSurfaceV2Schema>`。
- **影响**：任何依赖动态右键菜单弹窗的插件都无法完全摆脱旧版 `PluginSurfaceSchema`（`svn-workspace` 仍被迫维护两套构造代码：`SurfaceV2` 用于工作区/扫描弹窗，v1 `Surface` 用于 Diff/History 右键弹窗）。
- **建议优化方案**：在 `PluginMenuInvokeResult` 新增 `pub open_surface_v2: Option<PluginSurfaceV2Schema>`（`#[serde(skip_serializing_if = "Option::is_none")]`），并在 `API.md` 写明与 `open_surface` 共存时的优先级。

#### P0-4 · 多个核心 A2UI v2 组件的 `props` 枚举、权限要求与事件载荷缺失文档
- **类别**：文档缺失
- **具体位置与复现说明**：`vendor/sdk/API.md:303-325`。迁移 6 款插件时，以下关键契约在文档中完全找不到答案：
  1. `drop_zone` 的 `on.drop` 事件 payload 字段（是 `paths` / `files` / `virtualPaths`？拖入文件是否自动挂载 `/in/*`？是否需要 `files:read` 或 `workspace:pick` 权限？）；
  2. `file_picker` 的 `mode` 精确枚举（`API.md:310` 只写了中文“目录/单文件/多文件/保存”，未写英文键名如 `"directory"` vs `"folder"`、`"file"` vs `"open_file"`），以及是否需要 `workspace:pick` 权限；
  3. `table` 的 `columns[]` 元素结构（`key` / `title` / `width` / `sortable` / `align` 还是 `header` / `field`？点击行与排序事件名和 payload 是什么？）；
  4. `color_picker` 的输出值格式（`#RRGGBB` 还是 `#AARRGGBB`？`allowAlpha: true` 时 alpha 在前还是在后？）；
  5. `shortcuts` 的 `modifiers` 枚举（`"Cmd"` / `"Meta"` / `"Primary"` / `"Ctrl"` / `"Shift"` / `"Alt"`？）及 `key` 大小写规则；
  6. `progress` 的 `value` 值域（`0..1` 还是 `0..100`？）；
  7. `tabs` 子节点需要 `tabId` / `tabTitle` 仅在 `API.md:335` 提到 `.tab()`，未在组件表说明选中值如何双向同步及 `on.change` payload；
  8. `PluginUiStyle` 可用的动态浅深色主题画刷键完整清单（`API.md:315` 只举了一个 `SurfaceMutedBrush` 例子，而 `dev-launcher` 中用到了 `InteractionSelectedBrush`）；
  9. `PluginHostAction` 的全部 `action_type` 与 `toast` 的合法 `severity` 枚举（`"info"` / `"success"` / `"warning"` / `"error"`？）。
- **影响**：第三方开发者只能盲猜键名，联调阶段很容易出现组件渲染空白、事件取不到值或权限被拒。
- **建议优化方案**：为 47 个组件补充逐项速查表（`props` / `bindings` / `on` payload / 权限依赖 / 默认值），并单列“主题画刷令牌清单”与“`PluginHostAction` 枚举表”。

---

### P1（显著缺失 SDK 辅助 API、类型安全或测试/工具链能力）

#### P1-1 · `ui_v2::builders` 缺少 3 个组件构造器和 `commit_input` 便捷变体
- **类别**：SDK 缺失
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/ui_v2.rs:293-315` 对比 `vendor/sdk/sdk/rust/src/ui.rs:187-219`。`API.md` 声明的 47 项组件中，`ui_v2::builders` 只覆盖 44 项，缺失：
  - `zoom_viewport`（`image-compare` 被迫退回 `PluginUiV2Node::new("zoom_viewport")`）
  - `compare_slider`（`image-compare` 被迫退回 `PluginUiV2Node::new("compare_slider")`）
  - `diff_viewer`（`svn-workspace` 被迫退回 `PluginUiV2Node::new("diff_viewer")`）
  - `commit_input` 变体 helper（`svn-workspace` 被迫写 `multiline_input(...).variant("commit")`）
- **影响**：`README.md` 与 `API.md` 宣称“全部 47 项组件的强类型构造器”，实际迁旧插件时反而丢失了 v3 `ui::*` 已有的 4 个构造器。
- **建议优化方案**：在 `ui_v2::builders` 补齐 `zoom_viewport`、`compare_slider`、`diff_viewer` 与 `commit_input`，并在 SDK 单测中加一条断言，确保与 47 项目录列表 100% 对齐。

#### P1-2 · `PluginUiV2Binding` 缺少部分运算符构造器与 `.fallback()` 链式方法
- **类别**：SDK 缺失
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/surface_v2.rs:34-101`。结构体有 16 个字段，但 `impl PluginUiV2Binding` 缺失 `not_equals`、`gt`、`gte`、`lt`、`lte` 构造器及 `.fallback(value)` 链式方法。
- **影响**：开发者不得不手动拼结构体字段或退回写 `expr("queueCount > 0")`，丧失编译期检查优势。
- **建议优化方案**：补齐 `not_equals`、`gt`、`gte`、`lt`、`lte`、`fallback` 及 `PluginUiV2Binding::path_or(path, fallback)`。

#### P1-3 · `PluginLocalAction` 缺少 `append` / `remove` / `reset` 构造器
- **类别**：SDK 缺失
- **具体位置与复现说明**：`API.md:322` 列出了 7 个 `localOn` 操作（`set`、`toggle`、`clear`、`append`、`remove`、`increment`、`reset`），但 `vendor/sdk/sdk/rust/src/surface_v2.rs:191-207` 仅提供了 `set`、`set_from`、`toggle`、`clear`、`increment` 5 个构造器。
- **影响**：用 `append` / `remove` / `reset` 必须手写 `PluginLocalAction { op: "append".into(), ... }` 字符串，容易拼错。
- **建议优化方案**：补齐 `append(key, value)`、`append_from(key, from)`、`remove(key, value)`、`remove_from(key, from)` 与 `reset(key)`。

#### P1-4 · `SurfaceV2Patch` 缺少多个更新字段的链式方法与节点补丁快捷方法；`PluginNodePatch` 语义未文档化
- **类别**：SDK 缺失 / 文档缺失
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/surface_v2.rs:360-388, 434-536`。
  - `PluginSurfaceV2Update` 定义了 `title`、`header_actions`、`replace_root`、`validation_errors`、`form_modal`、`form_modal_submit_action_id`，但 `SurfaceV2Patch` 没有对应 builder 方法；
  - `patch_node` 只能传完整 `PluginNodePatch`，没有 `.replace_node()` / `.update_node()` / `.remove_node()` / `.append_child()` / `.insert_child()` / `.clear_children()` 快捷方法；
  - `API.md:323` 未说明 `PluginNodePatch::update` 是浅合并 `props`/`style`/`bindings` 还是整体覆盖，`insertChild` 的 `index` 是否从 0 开始及越界处理方式，以及 `target_id` 不存在时是静默忽略还是报错。
- **影响**：构造表单弹窗、校验错误或增量节点更新时样板代码冗长，且开发者不确定 `update` 是否会清掉原有属性。
- **建议优化方案**：补齐 `SurfaceV2Patch` 缺失方法与 `*_node` 快捷方法，并在 `API.md` 补齐 `patchNodes` 6 种操作的具体语义。

#### P1-5 · `PluginUiV2Node` 样式链式方法不全，且 `style.gap` / `props.gap` / `props.spacing` 关系未说明
- **类别**：SDK 缺失 / 命名或契约不一致
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/ui_v2.rs:319-361`、`surface_v2.rs:123-127`、`API.md:315`。
  - `PluginUiStyle` 包含 `min_height`、`max_width`、`cursor`、`font_size`、`font_weight`、`font_family`、`text_align`、`color`、`dock`、`z_index`，但 `PluginUiV2Node` 都没有对应的链式方法（本次迁移中被迫多次写 `.style_mut(|s| s.max_width = Some(260.0))` 等）；
  - `PluginUiStyle` 中的 `gap` / `column_gap` / `row_gap` 未出现在 `API.md:315` 的字段列表里；
  - `ui_v2::flex_row` / `flex_col` / `wrap` / `responsive_grid` 写入 `props["gap"]`，`row`/`column` 写入 `props["spacing"]`，但 `.gap()` / `.col_spacing()` / `.row_spacing()` 写入 `style.gap` / `style.column_gap` / `style.row_gap`。未说明冲突时以哪边为准。
- **影响**：易出现写了 `.gap(12.0)` 却和构造器里 `props.gap` 冲突的不确定行为。
- **建议优化方案**：补齐全部 `PluginUiStyle` 字段的链式方法；统一构造器与修饰方法写入位置，并在 `API.md` 明确 `style` 与 `props` 同名键的覆盖优先级。

#### P1-6 · `PluginSurfaceV2EventRequest` 缺少常用类型读取辅助方法
- **类别**：SDK 缺失
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/surface_v2.rs:411-430`。仅提供了 `payload_str`、`payload_bool`、`data_str`、`data_f64`、`data_bool`、`form_str`，缺少 `payload_i64`、`payload_f64`、`data_i64`、`data_strings`、`data_array`、`form_bool`、`form_i64`、`form_f64`。
- **影响**：`svn-workspace`、`folder-asset-picker` 等插件不得不手写重复的 `req.data_model.as_ref().and_then(|m| m.get(key))...` 解析代码。
- **建议优化方案**：补齐上述常用类型读取方法，降低 JSON 解包样板代码。

#### P1-7 · `expr` 安全表达式引擎缺少语法、运算符与作用域文档
- **类别**：文档缺失
- **具体位置与复现说明**：`vendor/sdk/API.md:321`。只列了 14 个白名单函数与长度/深度/步数上限，未说明：
  - 支持的运算符与优先级（`==`/`!=`/`<`/`<=`/`>`/`>=`/`&&`/`||`/`!`/`? :`/`+`/`-`/`*`/`/`/`%`）；
  - 字符串引号支持范围（单引号 vs 双引号、转义）；
  - 是否支持在 `expr` 内引用 `$item.foo`、`$parent.bar`、`$index`、`items[0].x`（虽从 `dev-launcher` 示例中能看到 `$item.id` 可用，但未在文档明说）；
  - 变量未定义或类型不匹配时的求值结果（`null`、`false` 还是报错）。
- **影响**：开发者在没有宿主源码时只能保守使用最简单的三元表达式，不敢写复杂表达式。
- **建议优化方案**：在 `API.md` 补充完整的 `expr` 语法速查、运算符优先级表与 5–8 个典型示例。

#### P1-8 · `image` 高级属性、`localOn` 执行顺序与 `button` 无 IPC 触发规则未文档化
- **类别**：文档缺失
- **具体位置与复现说明**：`vendor/sdk/API.md:311, 322`。
  - `image-compare` 使用的 `clipLeft`、`clipRight`、`percent`、`checkerboard`、`blendDifferencePath`、`flicker`、`flickerMs` 等视觉对比属性均未在 `API.md` 6.5 节列出；
  - `localOn` 与 `on` 同时绑定到同一事件（如 `"click"`）时，未明确承诺执行顺序（是否 100% 同步先于 IPC）、`localOn` 失败或 `enabled` 变为 `false` 时是否会阻止同次点击触发 `on`；
  - `ui_v2::button(label, style, on_click)` 强制要求传入 `on_click`，做纯本地动作按钮（如 `image-compare` 的本地复位按钮）只能填占位字符串 `"noop_reset"`，文档未说明空字符串 `""` 是否会跳过 IPC。
- **影响**：容易产生多余的无意义 Wasm IPC 往返或竞态误解。
- **建议优化方案**：补齐 `image` 全量属性说明与 `localOn` 执行语义，并新增 `ui_v2::local_button(label, style, local_actions)` 或允许 `on_click: Option<&str>`。

#### P1-9 · `mock_host` 缺少嵌套保护、调用记录断言与 `SurfaceV2` 静态校验器
- **类别**：Mock 测试
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/lib.rs:28-64`。
  1. `Reset::drop` 无条件将 `HANDLER` 设为 `None`，如果测试中出现嵌套 `with_mock`，内层退出后会清空外层 Mock；
  2. 没有内置默认桩（如 `host.capabilities()` / `path.*`）；
  3. 没有调用记录器（如验证 `canvas.render` 或 `process.exec` 被调用几次、传入了什么参数）；
  4. 没有 `SurfaceV2` 静态校验函数（如校验节点类型是否属于 47 项目录、`PluginLocalAction.op` 是否合法、`expr` 函数名是否在白名单、`sendDataKeys` 是否遗漏）。
- **影响**：第三方开发者写完单测后，仍可能把拼错的 `node_type`、非法 `op` 或非法 `expr` 带到宿主运行时才发现。
- **建议优化方案**：改进 `mock_host::with_mock` 改为保存/恢复旧 handler，增加 `CallRecorder` 与 `validate_surface_v2(&schema) -> Vec<ValidationIssue>` 供 `cargo test` 调用。

#### P1-10 · `mexplug-pack` 报错信息过泛且缺少 `--help` / `--version` / `--check`
- **类别**：工具链
- **具体位置与复现说明**：见本文第 2.3 节实测结果。
  - `apiVersion: 99` 只报 `清单身份或 API 声明无效。`，不说明具体出错字段与支持范围（3/4）；
  - `unknown:perm` 只报 `清单包含未识别的权限声明。`，不指出是哪条权限字符串；
  - `maxMemoryMb: 9999` 只报 `插件资源配额超出允许范围。`，不指出哪个字段及合法范围；
  - `commands: []`（无 `contributions`）只报 `命令声明无效。`，不提示需至少声明一个命令或扩展点；
  - 不支持 `--help`（退出码 2）、`--version` 和 `--check`（仅校验不生成产物）。
- **影响**：清单较复杂时定位错误需要二分排查，也不便集成进 CI 干跑检查。
- **建议优化方案**：报错中带出具体字段路径、非法值和合法约束；支持 `--help`、`--version`、`--check` 与可选 `--json` 结构化错误输出。

#### P1-11 · `host.capabilities` 返回字段含义与 `patch_data` / `remove_data_keys` 顺序未说明
- **类别**：文档缺失
- **具体位置与复现说明**：`vendor/sdk/API.md:296` 与 `surface_v2.rs:450-452, 540-548`。文档只列出了 `PluginUiV2Capabilities` 字段名，没有给出 JSON 示例及 `canvasFeatures[]`、`localActionOps[]`、`patchOps[]`、`bindingOps[]` 的精确字符串值；同时未说明同一次 `PluginSurfaceV2Update` 中同时包含 `patch_data` 与 `remove_data_keys` 时的执行顺序。
- **影响**：插件无法可靠地基于 `host::capabilities()` 做特性降级判断。
- **建议优化方案**：在 `API.md` 贴出一份宿主真实返回的 `host.capabilities` JSON 示例，并写明 `PluginSurfaceV2Update` 各字段的合并顺序。

---

### P2（命名一致性、强类型封装与 DX 体验打磨）

#### P2-1 · 版本字段命名不一致（`surfaceVersion` vs `a2UiVersion`）
- **类别**：命名或契约不一致
- **具体位置与复现说明**：`surface_v2.rs:304, 436` 中 `PluginSurfaceV2Schema` / `PluginSurfaceV2Update` 使用 `a2_ui_version`（JSON: `a2UiVersion`），而 `surface_v2.rs:394` 中 `PluginSurfaceV2EventRequest` 使用 `surface_version`（JSON: `surfaceVersion`）。
- **影响**：增加心智负担，手写 JSON 测试用例容易混淆。
- **建议优化方案**：在后续协议版本统一别名（可通过 `serde(alias = "a2UiVersion")` 平滑兼容）。

#### P2-2 · `host::*` 多个工具函数仍使用弱类型 `Value`，未复用已有强类型结构体
- **类别**：DX 体验
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/lib.rs:640-676, 760-791`。SDK 已定义了 `CanvasRenderResult`、`TextMetrics`、`ConversionResult`，但 `host::canvas_render`、`canvas_measure_text`、`image_convert`、`pdf_op`、`document_op`、`media_convert` 全部只接收和返回裸 `serde_json::Value`，没有提供 `*_typed` 封装。
- **影响**：插件开发者需要自己反序列化并重复写字段名。
- **建议优化方案**：补充 `canvas_render_typed`、`canvas_measure_text_typed` 与 `ConversionResult` 对应的 `*_typed` 方法，并逐步增加 `CanvasLayer` builder。

#### P2-3 · `surface_v2.rs` 与 `ui_v2.rs` 几乎缺少 `///` 文档注释
- **类别**：DX 体验
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/surface_v2.rs` 全文件 548 行几乎无 doc comment；`ui_v2.rs` 只有模块级 1 行注释。
- **影响**：开发者在 rust-analyzer 中悬停无法查看参数含义、默认值或合法枚举。
- **建议优化方案**：为所有公开 struct、字段和 `ui_v2::*` 构造器补充简短中文或英文 `///` 注释及示例。

#### P2-4 · `padding` / `margin` 四元字符串顺序未注明（易与 CSS 混淆）
- **类别**：文档缺失 / DX 体验
- **具体位置与复现说明**：`API.md:315`、`surface_v2.rs:119-121`。现有插件中写的是 `"12,10,12,12"`、`"10,0,6,0"`（Avalonia 的 `left,top,right,bottom` 顺序，与 CSS 的 `top right bottom left` 不同），但文档与 SDK 均未提示。
- **影响**：有前端背景的第三方开发者极易把上下左右写反。
- **建议优化方案**：在 `API.md` 与 `PluginUiStyle` 注释中明确 `padding`/`margin` 格式（单值、两值 `h,v`、四值 `left,top,right,bottom`）。

#### P2-5 · 缺少常用数据结构与组件重载的便捷构造器
- **类别**：DX 体验
- **具体位置与复现说明**：
  - `PluginSurfaceV2Schema`、`PluginSurfaceShortcut`、`PluginUiAction`、`PluginConfirmModal` 没有 builder；
  - `ui_v2::chip(label, active)`、`ui_v2::expander(title, expanded, children)` 只收固定 `bool`，不支持直接传绑定；
  - `ui_v2::text` 无 `text_bind` 快捷构造器；`ui_v2::image` 无 `image_url` / `image_path` 便捷构造器；`ui_v2::repeat` 不带 `key_field` 快捷参数；`ui_v2::drop_zone` 无法直接传自定义 `children`。
- **影响**：简单界面也要写较多 `.prop(...)` / `.bind(...)` 样板代码。
- **建议优化方案**：增加轻量便捷方法，保留现有签名完全向后兼容。

#### P2-6 · `PluginPreparation` 字段互斥优先级未说明；`export_plugin!` 未捕获 panic
- **类别**：文档缺失 / DX 体验
- **具体位置与复现说明**：`vendor/sdk/sdk/rust/src/lib.rs:372-383, 1085-1103`。
  - `PluginPreparation` 同时有 `configuration` / `form` / `panel` / `surface` / `surface_v2`，未说明同时设置多字段时宿主取哪个；
  - `export_plugin!` 直接调用 `handler`，若插件代码 panic 可能导致 Wasm trap，不会包装为 `{"ok":false,"error":"..."}`。
- **影响**：调试异常时报错不够友好。
- **建议优化方案**：在 `API.md` 写明 `PluginPreparation` 优先级（建议 `surface_v2 > surface > panel > form > configuration`），并在 `abi::dispatch` 文档说明 panic 行为。

#### P2-7 · `scripts/build-plugin.sh` 仅复制 `icon.png`
- **类别**：工具链 / DX 体验
- **具体位置与复现说明**：`scripts/build-plugin.sh:33`。`API.md:115` 声明 `iconFile` 支持 PNG / WebP / JPEG，但打包辅助脚本硬编码只判断并复制 `icon.png`。
- **影响**：使用 `icon.jpg` 或 `icon.webp` 的插件执行 `./scripts/build-plugin.sh` 时会触发 `找不到清单声明的图标文件` 错误。
- **建议优化方案**：改为从 `plugin.json` 读取 `iconFile` 字段并按路径复制。

#### P2-8 · `host::process_spawn` 与 `host::http_download` 未暴露文档中列出的可选参数
- **类别**：命名或契约不一致
- **具体位置与复现说明**：
  - `API.md:207` 列出 `process.spawn` 支持 `maxLogBytes`（默认 512 KB，上限 2 MB），但 `vendor/sdk/sdk/rust/src/lib.rs:897-923` 的 `host::process_spawn` 未提供该参数；
  - `API.md:215` 列出 `http.download` 支持 `timeoutSeconds`（1–300），但 `lib.rs:807-813` 的 `host::http_download` 未提供该参数。
- **影响**：开发者需要自定义超时或日志上限时只能退回手写 `call_host(...)`。
- **建议优化方案**：补充 `process_spawn_with_options` / `http_download_with_timeout`（保持旧签名兼容）。

---

## 4. SDK v3.1.0 / Rust SDK v4.1.0 修复进度清单

### 文档与契约对齐
- [x] 更新 `API.md`（源 `docs/plugins.md`）中所有滞后的版本号（`3.1.0` / `v4.1.0` / `apiVersion: 3 | 4`）及 `sdk.json`（`apiVersion: 4`、`a2UiVersion: 2`、`minWasmApiVersion: 3`、`minimumHostVersionApiV4: "2.0.44"`）
- [x] 移除 `API.md` 对不存在文件 `sdk-v32-findings.md` 的断链，改为指向独立仓库 `docs/sdk-v4-a2ui-v2-audit.md`
- [x] 补全完整的 API v4 `plugin.json` 示例与最小可运行 `SurfaceV2` Rust 示例
- [x] 补充 `canvas` v2 完整规范（`rotation` 顺时针度数、`anchor` 格式、8 种 `blendMode` 枚举、`tile` JSON 对象与 256 瓦片上限、递归 `{ "$bind" }` / `{ "$expr" }`、`pointerDown` / `pointerDrag` `{ x, y }` payload）
- [x] 补充 `drop_zone`、`file_picker`、`table`、`color_picker`、`shortcuts`（含顶排数字键 `D0`–`D9`）、`progress`、`tabs`、`image` 高级属性的精确字段与权限说明
- [x] 补充动态浅深色主题画刷键表、阴影键表、`PluginHostAction` 枚举表（含 `toast` 仅区分 `"error"` 与成功）、`host.capabilities` 真实返回样例、`expr` 运算符优先级与 14 函数作用域说明
- [x] 明确 `padding`/`margin` 的 Avalonia 四元顺序、`localOn` + `on` 执行顺序、`patchNodes.update` 合并语义、`remove_data_keys` → `patch_data` 应用顺序、`PluginPreparation` 字段优先级（`surface_v2 > surface > panel > form > configuration`）

### Rust SDK v4.1.0 & 宿主契约补齐
- [x] `PluginMenuInvokeResult` 新增 `openSurfaceV2` / `open_surface_v2`（宿主优先使用 `openSurfaceV2`，兼容回退 `openSurface`）
- [x] `ui_v2::builders` 补齐 `zoom_viewport`、`compare_slider`、`diff_viewer`、`commit_input`（47 项组件 100% 强类型覆盖并有单测断言）
- [x] `PluginUiV2Binding` 补齐 `path_or` / `not_equals` / `gt` / `gte` / `lt` / `lte` / `.fallback()`
- [x] `PluginLocalAction` 补齐 `append` / `append_from` / `remove` / `remove_from` / `reset` / `reset_to`
- [x] `SurfaceV2Patch` 补齐 `title` / `header_actions` / `replace_root` / `validation_error(s)` / `form_modal` 及 `*_node` 快捷方法
- [x] `PluginUiV2Node` 补齐全部 `PluginUiStyle` 链式方法与常用属性修饰器，并在 `API.md` 明确 `style` 覆盖 `props`
- [x] `PluginSurfaceV2EventRequest` 补齐 `payload_i64` / `payload_f64` / `payload_array` / `data_i64` / `data_array` / `data_strings` / `form_bool` / `form_i64` / `form_f64`
- [x] 补齐 `ui_v2::local_button`、`canvas_tile`、`table_column`、`canvas_render_typed`、`canvas_measure_text_typed`、`image_convert_typed`、`pdf_op_typed`、`document_op_typed`、`media_convert_typed`、`http_download_with_timeout`、`process_spawn_with_options`
- [x] 为 `surface_v2.rs` 与 `ui_v2.rs` 补全 `///` doc comments，并为 `surface_version` 增加 `#[serde(alias = "a2UiVersion")]`
- [ ] （可选）后续评估在 `export_plugin!` 中捕获 `panic` 转换为 `{"ok":false,"error":"..."}`

### 测试工具链与仓库脚本
- [x] 升级 `mock_host`：嵌套 `with_mock` 安全保存/恢复、`with_recording_mock` 调用记录、`default_capabilities_json()` 与 `validate_surface_v2` 静态校验器
- [x] 升级 `mexplug-pack`：精确打印出错字段名、当前值与合法范围；新增 `--help` / `--version` / `--check`
- [ ] （可选）`mexplug-pack` 新增 `--json` 结构化错误输出
- [x] 修复 `scripts/build-plugin.sh`：按 `plugin.json` 的 `iconFile` 动态复制图标文件（兼容 PNG / WebP / JPEG）
- [x] 继续将 `code-card-snap`、`shot-beautifier`、`pdf-watermark-shield` 迁至 `SurfaceV2` 实时 `canvas` 预览（全部已升级至 `2.0.0` 并通过真机 UI 与真实导出验证）
