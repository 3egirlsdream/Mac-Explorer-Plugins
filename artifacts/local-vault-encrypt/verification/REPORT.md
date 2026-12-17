# 验证报告：密信胶囊 (`local-vault-encrypt` v2.0.0)

- 状态：**PASS**（图种隐身 PNG + 浏览器零依赖离线自解压 HTML 双模式完整闭环通过）
- 图种 PNG 实测：生成标准 `1200×800` 艺术封面 PNG（`meVt` 私有块 + IEEE CRC-32），通过 `sips` 合法图像校验并由插件逐字节解密还原
- 浏览器 HTML 实测：生成零依赖单文件离线 HTML（约 20 KB），实测同时通过浏览器原生 `WebCrypto (crypto.subtle)`、纯 JS 兜底引擎（`file://` 离线兼容）以及 Mac Explorer 插件端解密校验
- 留存验证产物：`holiday_photo_stego.png`、`client_delivery_self_decrypt.html`
