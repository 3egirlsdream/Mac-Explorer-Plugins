# 验证报告：隐私脱敏卫士 (`privacy-sanitizer`)

- 状态：**PASS**（双命令全链路 WASI Preview 1 实测通过）
- 图片清 EXIF：生成 `photo_01_sony_clean.jpg` (30732 B)
- 文本打码：生成 `sensitive_log_redacted.txt` (272 B)，验证手机号/邮箱/身份证/银行卡/API Key 全部脱敏
