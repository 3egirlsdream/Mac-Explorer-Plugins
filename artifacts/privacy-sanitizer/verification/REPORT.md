# 真机实测报告：隐私脱敏卫士 (`privacy-sanitizer`)

- **运行宿主**：本机 `/Applications/Mac Explorer.app`（NativeAOT `osx-arm64`，已修复 `DialogSettingsStyles`）
- **实测状态**：**PASS（真实导入 + 右键菜单 + WAMR 沙盒 + 原生弹窗 + 磁盘产物全部通过）**

## 实测详情
- 图片清除 EXIF：`photo_01_sony.jpg` → photo_01_sony_clean.jpg (44068 B)
- 文本敏感信息打码：`sensitive_log.txt` → sensitive_log_redacted.txt (272 B)（9 处手机/邮箱/身份证/银行卡/密钥全部脱敏）
