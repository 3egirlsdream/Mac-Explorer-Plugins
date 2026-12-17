# 真机实测报告：AI 源码打包器 (`repo-pack-for-ai`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles` 与文件夹插件匹配）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 右键 `sample_project` 文件夹真机打包，自动忽略 `node_modules`/`.git` 并写入剪贴板：sample_project_ai_pack.md (421 B)
