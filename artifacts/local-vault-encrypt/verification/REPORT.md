# 真机实测报告：本地加密保险箱 (`local-vault-encrypt`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles`）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- AES-256-GCM 加密打包：live_secret.mevault (928 B)
- 解密弹窗自动读取并展示明文密码提示「实测密码提示」，验证解密还原：live_secret_decrypted/hello_plugin.rs (316 B), live_secret_decrypted/sensitive_log.txt (317 B)
