use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;

export_plugin!(handle);

const MAX_DIFF_CHARS: usize = 48_000;

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "prepare" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| format!("无效调用请求：{e}"))?;
            serde_json::to_vec(&prepare(&inv)?).map_err(|e| e.to_string())
        }
        "surface_event" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| format!("无效事件请求：{e}"))?;
            serde_json::to_vec(&handle_surface_event_safe(&req)).map_err(|e| e.to_string())
        }
        "execute" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| format!("无效调用请求：{e}"))?;
            serde_json::to_vec(&execute(&inv)?).map_err(|e| e.to_string())
        }
        _ => Err(format!("不支持的动作：{action}")),
    }
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    match inv.command_id.as_str() {
        "strip-image-exif" => Ok(PluginPreparation::with_surface_v2(build_exif_surface(inv))),
        "redact-text" => Ok(PluginPreparation::with_surface_v2(build_redact_surface(inv)?)),
        other => Err(format!("未知命令：{other}")),
    }
}

fn collect_exif_rows(vpath: &str) -> Vec<Value> {
    let Ok(exif) = host::exif_read_typed(vpath) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    let mut push_row = |id: &str, label: &str, val: Option<String>, risk: &str| {
        if let Some(v) = val.filter(|s| !s.trim().is_empty()) {
            rows.push(json!({ "id": id, "field": label, "value": v, "risk": risk }));
        }
    };
    push_row("make", "品牌", exif.make, "中");
    push_row("model", "机型", exif.model, "中");
    push_row("lens", "镜头", exif.lens_model.or(exif.lens_make), "低");
    push_row("time", "拍摄时间", exif.date_time_original.or(exif.date_time), "高");
    push_row("software", "软件", exif.software, "低");
    push_row("artist", "作者", exif.artist, "高");
    push_row("copyright", "版权", exif.copyright, "中");
    push_row("desc", "描述", exif.image_description, "中");
    if exif.width > 0 && exif.height > 0 {
        rows.push(json!({
            "id": "size",
            "field": "分辨率",
            "value": format!("{} × {}", exif.width, exif.height),
            "risk": "保留"
        }));
    }
    rows
}

fn build_exif_surface(inv: &PluginInvocation) -> PluginSurfaceV2Schema {
    let total = inv.files.len().max(1);
    let first = &inv.files[0];
    let rows = collect_exif_rows(first.effective_path());
    let risk_count = rows.iter().filter(|r| r["risk"] != "保留").count();

    let mut dm = BTreeMap::new();
    dm.insert("mode".into(), json!("exif"));
    dm.insert("currentIdx".into(), json!(0));
    dm.insert("fileCount".into(), json!(total));
    dm.insert("currentName".into(), json!(first.display_name()));
    dm.insert("currentPath".into(), json!(first.effective_path()));
    dm.insert("exifRows".into(), json!(rows));
    dm.insert("selectedExifId".into(), json!(""));
    dm.insert("riskBadge".into(), json!(if risk_count > 0 { format!("发现 {risk_count} 项元数据") } else { "未检测到敏感 EXIF".to_string() }));
    dm.insert("riskTone".into(), json!(if risk_count > 0 { "warning" } else { "success" }));
    dm.insert("format".into(), json!("keep"));
    dm.insert("quality".into(), json!(92));
    dm.insert("suffix".into(), json!("_clean"));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("已选中 {total} 张图片 · 无损重存将移除 EXIF/GPS")));

    let left_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,*,Auto"),
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("", "section").grow(1.0).bind("text", PluginUiV2Binding::path("currentName")),
                    ui_v2::badge("", "warning")
                        .bind("text", PluginUiV2Binding::path("riskBadge"))
                        .bind("tone", PluginUiV2Binding::path("riskTone")),
                    ui_v2::button("上一张", "ghost", "prev_img").visible(PluginUiV2Binding::gt("fileCount", 1.0)),
                    ui_v2::button("下一张", "ghost", "next_img").visible(PluginUiV2Binding::gt("fileCount", 1.0)),
                ],
            )])
            .row(0)
            .padding("12,8"),
            ui_v2::image_path("contain", PluginUiV2Binding::path("currentPath"))
                .checkerboard(true)
                .row(1)
                .margin("12"),
            ui_v2::table(
                "exifRows",
                "selectedExifId",
                vec![
                    table_column("field", "元数据项", "100", true, "left"),
                    table_column("value", "检测到内容", "*", false, "left"),
                    table_column("risk", "隐私风险", "76", true, "center"),
                ],
            )
            .row(2)
            .height(180.0),
        ],
    )]);

    let right_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::scroll(vec![ui_v2::flex_col(
                10.0,
                vec![
                    ui_v2::text_variant("输出格式", "section"),
                    ui_v2::segmented_stretch(
                        vec![
                            json!({ "value": "keep", "label": "原格式" }),
                            json!({ "value": "Jpg", "label": "JPG" }),
                            json!({ "value": "Png", "label": "PNG" }),
                            json!({ "value": "Webp", "label": "WebP" }),
                        ],
                        "format",
                    ),
                    ui_v2::divider(false),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("有损质量", "muted").grow(1.0),
                            ui_v2::number_input(60.0, 100.0, 1.0, "quality").suffix("%").width(108.0),
                        ],
                    ),
                    ui_v2::text_variant("副本后缀", "muted"),
                    ui_v2::text_input("_clean", "suffix"),
                    ui_v2::banner("info", "安全说明", "将保留原图，并生成已剥离拍摄设备、时间及位置元数据的干净副本。"),
                ],
            )
            .padding("12")])
            .row(0),
            ui_v2::pane_footer(vec![ui_v2::button("开始清除 EXIF", "primary", "run_exif")
                .bind("label", PluginUiV2Binding::expr("isBusy ? '正在处理…' : (fileCount > 1 ? concat('批量清除 ', string(fileCount), ' 张图片') : '开始清除 EXIF')"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在移除图片隐私元数据…")),
                    ],
                )
                .align_h("stretch")])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    PluginSurfaceV2Schema::new("privacy-exif-v2", "清除图片隐私信息（EXIF）")
        .subtitle(format!("已选中 {total} 张图片 · 元数据检测与剥离"))
        .icon("image")
        .presentation("dialog")
        .size(980, 680)
        .min_size(740, 520)
        .resizable(true)
        .show_title_bar_divider(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&["mode", "currentIdx", "format", "quality", "suffix", "isBusy"])
        .root(ui_v2::workspace_split(&["*", "316"], &[380.0, 270.0], vec![left_pane, right_pane]))
}

fn build_redact_surface(inv: &PluginInvocation) -> Result<PluginSurfaceV2Schema, String> {
    let first = inv.files.first().ok_or("未选择文本文件")?;
    let raw = fs::read_to_string(first.effective_path())
        .map_err(|e| format!("无法按 UTF-8 读取 {}：{e}", first.display_name()))?;
    let opts = RedactOptions::default();
    let (redacted, stats) = redact_content(&raw, &opts);
    let diff = build_unified_diff(&first.display_name(), &redacted_name(&first.display_name(), "_redacted"), &raw, &redacted);

    let mut dm = BTreeMap::new();
    dm.insert("mode".into(), json!("redact"));
    dm.insert("currentIdx".into(), json!(0));
    dm.insert("fileCount".into(), json!(inv.files.len()));
    dm.insert("currentName".into(), json!(first.display_name()));
    dm.insert("maskPhone".into(), json!(true));
    dm.insert("maskEmail".into(), json!(true));
    dm.insert("maskIdCard".into(), json!(true));
    dm.insert("maskBankCard".into(), json!(true));
    dm.insert("maskSecrets".into(), json!(true));
    dm.insert("maskIpv4".into(), json!(false));
    dm.insert("customPatterns".into(), json!(""));
    dm.insert("suffix".into(), json!("_redacted"));
    dm.insert("viewMode".into(), json!("side"));
    dm.insert("diffText".into(), json!(diff));
    dm.insert("redactedPreview".into(), json!(clip_chars(&redacted, MAX_DIFF_CHARS)));
    dm.insert("totalHits".into(), json!(stats.total()));
    dm.insert("phoneHits".into(), json!(stats.phones));
    dm.insert("emailHits".into(), json!(stats.emails));
    dm.insert("idHits".into(), json!(stats.id_cards));
    dm.insert("bankHits".into(), json!(stats.bank_cards));
    dm.insert("secretHits".into(), json!(stats.secrets));
    dm.insert("ipv4Hits".into(), json!(stats.ipv4));
    dm.insert("customHits".into(), json!(stats.custom));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("当前文件发现 {} 处敏感信息 · 预览实时对比", stats.total())));

    let rule_row = |label: &str, key: &str, badge_key: &str| {
        ui_v2::flex_row(
            8.0,
            vec![
                ui_v2::toggle(label, key).grow(1.0).on("change", "refresh_redact"),
                ui_v2::badge("", "neutral")
                    .shrink(0.0)
                    .bind("text", PluginUiV2Binding::expr(format!("string({badge_key})"))),
            ],
        )
    };

    let left_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,*,Auto"),
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                6.0,
                vec![
                    ui_v2::text_variant("", "section").grow(1.0).bind("text", PluginUiV2Binding::path("currentName")),
                    ui_v2::button("上一份", "ghost", "prev_doc").visible(PluginUiV2Binding::gt("fileCount", 1.0)),
                    ui_v2::button("下一份", "ghost", "next_doc").visible(PluginUiV2Binding::gt("fileCount", 1.0)),
                ],
            )])
            .row(0)
            .padding("12,8"),
            ui_v2::scroll(vec![ui_v2::flex_col(
                8.0,
                vec![
                    ui_v2::text_variant("内置打码规则", "section"),
                    rule_row("中国大陆手机号", "maskPhone", "phoneHits"),
                    rule_row("电子邮箱地址", "maskEmail", "emailHits"),
                    rule_row("18 位身份证号", "maskIdCard", "idHits"),
                    rule_row("银行卡号 (16–19位)", "maskBankCard", "bankHits"),
                    rule_row("API Key / Token", "maskSecrets", "secretHits"),
                    rule_row("IPv4 地址", "maskIpv4", "ipv4Hits"),
                    ui_v2::divider(false),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("自定义词 / 通配符 *", "section").grow(1.0),
                            ui_v2::badge("", "accent")
                                .bind("text", PluginUiV2Binding::expr("string(customHits)")),
                        ],
                    ),
                    ui_v2::multiline_input("每行一条，支持 * 通配符（如 secret_*）", 82.0, "customPatterns")
                        .on("change", "refresh_redact"),
                    ui_v2::button("刷新预览", "secondary", "refresh_redact").align_h("stretch"),
                    ui_v2::divider(false),
                    ui_v2::text_variant("脱敏副本后缀", "muted"),
                    ui_v2::text_input("_redacted", "suffix"),
                ],
            )
            .padding("12")])
            .row(1),
            ui_v2::pane_footer(vec![ui_v2::button("导出脱敏副本", "primary", "run_redact")
                .bind("label", PluginUiV2Binding::expr("isBusy ? '正在导出…' : (fileCount > 1 ? concat('批量导出 ', string(fileCount), ' 份') : '导出脱敏副本')"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在生成脱敏副本…")),
                    ],
                )
                .align_h("stretch")])
            .row(2)
            .padding("12,10"),
        ],
    )]);

    let right_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,*,Auto"),
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::badge("", "accent")
                        .bind("text", PluginUiV2Binding::expr("concat('命中 ', string(totalHits), ' 处')")),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::segmented(
                        vec![
                            json!({ "value": "side", "label": "并排对比" }),
                            json!({ "value": "unified", "label": "统一视图" }),
                            json!({ "value": "result", "label": "脱敏结果" }),
                        ],
                        "viewMode",
                    )
                    .shrink(0.0),
                ],
            )])
            .row(0)
            .padding("12,8"),
            ui_v2::flex_col(
                0.0,
                vec![
                    ui_v2::diff_viewer(
                        "diffText",
                        PluginUiV2Binding::equals("viewMode", json!("unified")),
                        "当前规则下未命中需要打码的内容",
                    )
                    .grow(1.0)
                    .visible(PluginUiV2Binding::not_equals("viewMode", json!("result"))),
                    ui_v2::code_block("redactedPreview", "text")
                        .grow(1.0)
                        .visible(PluginUiV2Binding::equals("viewMode", json!("result"))),
                ],
            )
            .row(1),
            ui_v2::pane_footer(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::button("复制脱敏文本", "secondary", "copy_redacted").shrink(0.0),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::text_variant("所有脱敏均在本地沙盒完成，原文件不受影响", "caption"),
                ],
            )])
            .row(2)
            .padding("12,8"),
        ],
    )]);

    Ok(PluginSurfaceV2Schema::new("privacy-redact-v2", "文本 / 日志敏感信息打码")
        .subtitle(format!("已选中 {} 个文件 · 实时前后差异对比", inv.files.len()))
        .icon("options")
        .presentation("dialog")
        .size(1100, 720)
        .min_size(800, 540)
        .resizable(true)
        .show_title_bar_divider(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "mode", "currentIdx", "maskPhone", "maskEmail", "maskIdCard",
            "maskBankCard", "maskSecrets", "maskIpv4", "customPatterns", "suffix", "viewMode", "isBusy",
        ])
        .root(ui_v2::workspace_split(&["324", "*"], &[280.0, 400.0], vec![left_pane, right_pane])))
}

fn redacted_name(name: &str, suffix: &str) -> String {
    let (stem, ext) = split_stem_ext(name);
    let ext = if ext.is_empty() { ".txt" } else { ext };
    format!("{stem}{suffix}{ext}")
}

fn clip_chars(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…\n（预览已截断，完整内容请导出副本）", &s[..cut])
}

pub fn build_unified_diff(left_name: &str, right_name: &str, orig: &str, redacted: &str) -> String {
    let ol: Vec<&str> = orig.lines().collect();
    let rl: Vec<&str> = redacted.lines().collect();
    let max_len = ol.len().max(rl.len());
    let mut changed = 0usize;
    let mut body = String::new();
    for i in 0..max_len.min(300) {
        let a = ol.get(i).copied().unwrap_or("");
        let b = rl.get(i).copied().unwrap_or("");
        if a != b {
            changed += 1;
            body.push('-');
            body.push_str(a);
            body.push('\n');
            body.push('+');
            body.push_str(b);
            body.push('\n');
        } else {
            body.push(' ');
            body.push_str(a);
            body.push('\n');
        }
    }
    if changed == 0 {
        return String::new();
    }
    clip_chars(&format!("--- a/{left_name}\n+++ b/{right_name}\n@@ -1,{} +1,{} @@\n{body}", ol.len(), rl.len()), MAX_DIFF_CHARS)
}

fn options_from_data(req: &PluginSurfaceV2EventRequest) -> RedactOptions {
    let custom_raw = req.data_str("customPatterns").unwrap_or("");
    let custom_patterns = custom_raw
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    RedactOptions {
        phone: req.data_bool("maskPhone").unwrap_or(true),
        email: req.data_bool("maskEmail").unwrap_or(true),
        id_card: req.data_bool("maskIdCard").unwrap_or(true),
        bank_card: req.data_bool("maskBankCard").unwrap_or(true),
        secrets: req.data_bool("maskSecrets").unwrap_or(true),
        ipv4: req.data_bool("maskIpv4").unwrap_or(false),
        custom_patterns,
    }
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("statusText", json!(format!("处理失败：{err}")))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    let inv = &req.invocation;
    let total = inv.files.len().max(1);
    let idx = req.data_i64("currentIdx").unwrap_or(0).clamp(0, (total - 1) as i64) as usize;

    match req.action_id.as_str() {
        "prev_img" | "next_img" => {
            let next = if req.action_id == "prev_img" { (idx + total - 1) % total } else { (idx + 1) % total };
            let file = &inv.files[next];
            let rows = collect_exif_rows(file.effective_path());
            let risk_count = rows.iter().filter(|r| r["risk"] != "保留").count();
            Ok(SurfaceV2Patch::new()
                .set("currentIdx", json!(next))
                .set("currentName", json!(file.display_name()))
                .set("currentPath", json!(file.effective_path()))
                .set("exifRows", json!(rows))
                .set("riskBadge", json!(if risk_count > 0 { format!("发现 {risk_count} 项元数据") } else { "未检测到敏感 EXIF".to_string() }))
                .set("riskTone", json!(if risk_count > 0 { "warning" } else { "success" }))
                .build())
        }
        "run_exif" => {
            let fmt = req.data_str("format").unwrap_or("keep");
            let quality = req.data_i64("quality").unwrap_or(92).clamp(60, 100);
            let suffix = req.data_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_clean");
            let res = run_strip_exif(inv, fmt, quality, suffix)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .result(res, true)
                .build())
        }
        "prev_doc" | "next_doc" | "refresh_redact" => {
            let next = match req.action_id.as_str() {
                "prev_doc" => (idx + total - 1) % total,
                "next_doc" => (idx + 1) % total,
                _ => idx,
            };
            let file = &inv.files[next];
            let raw = fs::read_to_string(file.effective_path())
                .map_err(|e| format!("无法按 UTF-8 读取 {}：{e}", file.display_name()))?;
            let opts = options_from_data(req);
            let suffix = req.data_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_redacted");
            let (redacted, stats) = redact_content(&raw, &opts);
            let diff = build_unified_diff(&file.display_name(), &redacted_name(&file.display_name(), suffix), &raw, &redacted);
            Ok(SurfaceV2Patch::new()
                .set("currentIdx", json!(next))
                .set("currentName", json!(file.display_name()))
                .set("diffText", json!(diff))
                .set("redactedPreview", json!(clip_chars(&redacted, MAX_DIFF_CHARS)))
                .set("totalHits", json!(stats.total()))
                .set("phoneHits", json!(stats.phones))
                .set("emailHits", json!(stats.emails))
                .set("idHits", json!(stats.id_cards))
                .set("bankHits", json!(stats.bank_cards))
                .set("secretHits", json!(stats.secrets))
                .set("ipv4Hits", json!(stats.ipv4))
                .set("customHits", json!(stats.custom))
                .set("statusText", json!(format!("已刷新预览 · 共命中 {} 处敏感信息", stats.total())))
                .build())
        }
        "copy_redacted" => {
            let file = &inv.files[idx];
            let raw = fs::read_to_string(file.effective_path()).map_err(|e| format!("读取失败：{e}"))?;
            let opts = options_from_data(req);
            let (redacted, stats) = redact_content(&raw, &opts);
            let _ = host::clipboard_write_text(&redacted);
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(redacted))
                .set("statusText", json!(format!("已复制脱敏文本（打码 {} 处）", stats.total())))
                .toast("脱敏文本已复制", "success")
                .build())
        }
        "run_redact" => {
            let opts = options_from_data(req);
            let suffix = req.data_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_redacted");
            let res = run_redact_text(inv, &opts, suffix)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    match inv.command_id.as_str() {
        "strip-image-exif" => {
            let fmt = inv.param_str("format").unwrap_or("keep");
            let quality = inv.param_i64("quality").unwrap_or(92).clamp(60, 100);
            let suffix = inv.param_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_clean");
            run_strip_exif(inv, fmt, quality, suffix)
        }
        "redact-text" => {
            let custom_patterns = inv
                .param_str("customPatterns")
                .unwrap_or("")
                .lines()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let opts = RedactOptions {
                phone: inv.param_bool("maskPhone").unwrap_or(true),
                email: inv.param_bool("maskEmail").unwrap_or(true),
                id_card: inv.param_bool("maskIdCard").unwrap_or(true),
                bank_card: inv.param_bool("maskBankCard").unwrap_or(true),
                secrets: inv.param_bool("maskSecrets").unwrap_or(true),
                ipv4: inv.param_bool("maskIpv4").unwrap_or(false),
                custom_patterns,
            };
            let suffix = inv.param_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_redacted");
            run_redact_text(inv, &opts, suffix)
        }
        other => Err(format!("未知命令：{other}")),
    }
}

fn pick_target_format(selected: &str, file_name: &str) -> (&'static str, &'static str) {
    match selected {
        "Jpg" => ("Jpg", "jpg"),
        "Png" => ("Png", "png"),
        "Webp" => ("Webp", "webp"),
        _ => {
            let ext = file_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            match ext.as_str() {
                "png" => ("Png", "png"),
                "webp" => ("Webp", "webp"),
                "heic" | "heif" => ("Heic", "heic"),
                "tif" | "tiff" => ("Tiff", "tiff"),
                _ => ("Jpg", "jpg"),
            }
        }
    }
}

fn split_stem_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(idx) if idx > 0 => (&name[..idx], &name[idx..]),
        _ => (name, ""),
    }
}

fn run_strip_exif(inv: &PluginInvocation, format_choice: &str, quality: i64, suffix: &str) -> Result<PluginResult, String> {
    let mut outputs = Vec::new();
    let mut items = Vec::new();
    let total = inv.files.len();

    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        report_progress(&PluginProgress {
            message: format!("正在清除 EXIF：{name}"),
            percent: Some((idx as f64) * 100.0 / (total.max(1) as f64)),
            show_in_task_panel: total > 1,
            task_title: Some("清除图片隐私信息".into()),
        });

        let vpath = file.effective_path();
        let mut found_tags = Vec::new();
        if let Ok(exif) = host::exif_read_typed(vpath) {
            if let Some(m) = exif.make { found_tags.push(format!("品牌:{m}")); }
            if let Some(m) = exif.model { found_tags.push(format!("机型:{m}")); }
            if let Some(l) = exif.lens_model { found_tags.push(format!("镜头:{l}")); }
            if let Some(d) = exif.date_time_original.or(exif.date_time) { found_tags.push(format!("时间:{d}")); }
            if let Some(s) = exif.software { found_tags.push(format!("软件:{s}")); }
        }

        let (fmt, ext) = pick_target_format(format_choice, &name);
        let conv = host::image_convert_typed(&json!({
            "input": vpath,
            "format": fmt,
            "workSubdir": format!("clean_{idx}"),
            "options": {
                "quality": quality,
                "resizeMode": "original",
                "stripMetadata": true
            }
        }))?;
        let out_path = if conv.output_path.is_empty() {
            return Err(format!("宿主未返回输出路径：{name}"));
        } else {
            conv.output_path
        };

        let (stem, _) = split_stem_ext(&name);
        let suggested = format!("{stem}{suffix}.{ext}");
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });

        let detail = if found_tags.is_empty() {
            format!("已重存为 {suggested}（原图无可见相机 EXIF）")
        } else {
            format!("已移除 {} 项元数据（{}）→ {suggested}", found_tags.len(), found_tags.join(" / "))
        };
        items.push(PluginResultItem { label: name, value: detail, copyable: true });
    }

    Ok(PluginResult {
        outputs,
        notification: Some(format!("已清除 {total} 张图片的 EXIF 隐私信息")),
        result_view: Some(PluginResultViewSchema {
            title: "图片隐私清除完成".to_string(),
            summary: Some("已保留原始图片，并生成清除元数据后的安全副本。".to_string()),
            items,
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct RedactStats {
    pub phones: usize,
    pub emails: usize,
    pub id_cards: usize,
    pub bank_cards: usize,
    pub secrets: usize,
    pub ipv4: usize,
    pub custom: usize,
}

impl RedactStats {
    pub fn total(&self) -> usize {
        self.phones + self.emails + self.id_cards + self.bank_cards + self.secrets + self.ipv4 + self.custom
    }
}

#[derive(Clone, Debug)]
pub struct RedactOptions {
    pub phone: bool,
    pub email: bool,
    pub id_card: bool,
    pub bank_card: bool,
    pub secrets: bool,
    pub ipv4: bool,
    pub custom_patterns: Vec<String>,
}

impl Default for RedactOptions {
    fn default() -> Self {
        Self {
            phone: true,
            email: true,
            id_card: true,
            bank_card: true,
            secrets: true,
            ipv4: false,
            custom_patterns: Vec::new(),
        }
    }
}

pub fn redact_content(input: &str, opts: &RedactOptions) -> (String, RedactStats) {
    let mut stats = RedactStats::default();
    let mut text = input.to_string();
    if opts.secrets {
        text = redact_secrets(&text, &mut stats.secrets);
    }
    if opts.email {
        text = redact_emails(&text, &mut stats.emails);
    }
    if opts.id_card {
        text = redact_id_cards(&text, &mut stats.id_cards);
    }
    if opts.bank_card {
        text = redact_bank_cards(&text, &mut stats.bank_cards);
    }
    if opts.phone {
        text = redact_phones(&text, &mut stats.phones);
    }
    if opts.ipv4 {
        text = redact_ipv4(&text, &mut stats.ipv4);
    }
    if !opts.custom_patterns.is_empty() {
        text = redact_custom_patterns(&text, &opts.custom_patterns, &mut stats.custom);
    }
    (text, stats)
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

fn redact_secrets(input: &str, count: &mut usize) -> String {
    let prefixes = [
        "sk-proj-", "sk-ant-", "sk-", "ghp_", "gho_", "github_pat_", "AKIA", "xoxb-", "xoxp-",
        "AIza", "Bearer ",
    ];
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let mut matched = None;
        for p in &prefixes {
            if bytes[i..].starts_with(p.as_bytes()) {
                let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
                if prev_ok {
                    matched = Some(*p);
                    break;
                }
            }
        }
        if let Some(p) = matched {
            let start_tok = i + p.len();
            let mut end = start_tok;
            while end < bytes.len() && is_token_char(bytes[end]) {
                end += 1;
            }
            let min_tail = if p == "AKIA" { 12 } else { 10 };
            if end - start_tok >= min_tail {
                *count += 1;
                out.push_str(p);
                let visible_tail = 4.min(end - start_tok);
                out.push_str("********");
                out.push_str(&input[end - visible_tail..end]);
                i = end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_emails(input: &str, count: &mut usize) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' && !out.is_empty() {
            let out_bytes = out.as_bytes();
            let mut local_start = out_bytes.len();
            while local_start > 0 {
                let c = out_bytes[local_start - 1];
                if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'+') {
                    local_start -= 1;
                } else {
                    break;
                }
            }
            let local_len = out_bytes.len() - local_start;
            let mut dom_end = i + 1;
            let mut has_dot = false;
            while dom_end < bytes.len() {
                let c = bytes[dom_end];
                if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-') {
                    if c == b'.' {
                        has_dot = true;
                    }
                    dom_end += 1;
                } else {
                    break;
                }
            }
            let dom_len = dom_end - (i + 1);
            if local_len >= 1 && dom_len >= 4 && has_dot && bytes[dom_end - 1].is_ascii_alphabetic() {
                *count += 1;
                let first_char = out[local_start..].chars().next().unwrap();
                out.truncate(local_start);
                out.push(first_char);
                out.push_str("***@");
                out.push_str(&input[i + 1..dom_end]);
                i = dom_end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_id_cards(input: &str, count: &mut usize) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 18 <= bytes.len() {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let next_ok = i + 18 == bytes.len() || !bytes[i + 18].is_ascii_alphanumeric();
            if prev_ok
                && next_ok
                && matches!(bytes[i], b'1'..=b'8')
                && bytes[i..i + 17].iter().all(|b| b.is_ascii_digit())
                && (bytes[i + 17].is_ascii_digit() || matches!(bytes[i + 17], b'X' | b'x'))
            {
                let year: u32 = input[i + 6..i + 10].parse().unwrap_or(0);
                let month: u32 = input[i + 10..i + 12].parse().unwrap_or(0);
                let day: u32 = input[i + 12..i + 14].parse().unwrap_or(0);
                if (1900..=2099).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day) {
                    *count += 1;
                    out.push_str(&input[i..i + 3]);
                    out.push_str("***********");
                    out.push_str(&input[i + 14..i + 18]);
                    i += 18;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_bank_cards(input: &str, count: &mut usize) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let mut end = i;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let len = end - i;
            let next_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if prev_ok && next_ok && (16..=19).contains(&len) && matches!(bytes[i], b'3'..=b'6') {
                *count += 1;
                out.push_str(&input[i..i + 4]);
                out.push_str(&"*".repeat(len - 8));
                out.push_str(&input[end - 4..end]);
                i = end;
                continue;
            }
            out.push_str(&input[i..end]);
            i = end;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_phones(input: &str, count: &mut usize) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 11 <= bytes.len()
            && bytes[i] == b'1'
            && matches!(bytes[i + 1], b'3'..=b'9')
            && bytes[i..i + 11].iter().all(|b| b.is_ascii_digit())
        {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let next_ok = i + 11 == bytes.len() || !bytes[i + 11].is_ascii_alphanumeric();
            if prev_ok && next_ok {
                *count += 1;
                out.push_str(&input[i..i + 3]);
                out.push_str("****");
                out.push_str(&input[i + 7..i + 11]);
                i += 11;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_ipv4(input: &str, count: &mut usize) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'.')) {
            let mut j = i;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
                j += 1;
            }
            let cand = &input[i..j];
            let next_ok = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
            let parts: Vec<&str> = cand.split('.').collect();
            if next_ok && parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u16>().map(|n| n <= 255).unwrap_or(false)) {
                *count += 1;
                out.push_str(parts[0]);
                out.push_str(".*.*.");
                out.push_str(parts[3]);
                i = j;
                continue;
            }
            out.push_str(cand);
            i = j;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn wildcard_token_match(pattern: &str, token: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = token.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut matched = 0usize;
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            matched = ti;
            pi += 1;
        } else if let Some(si) = star {
            pi = si + 1;
            matched += 1;
            ti = matched;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn redact_custom_patterns(input: &str, patterns: &[String], count: &mut usize) -> String {
    let mut text = input.to_string();
    for pat in patterns {
        let trimmed = pat.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !trimmed.contains('*') {
            let hits = text.matches(trimmed).count();
            if hits > 0 {
                *count += hits;
                text = text.replace(trimmed, "[REDACTED]");
            }
        } else {
            let mut next = String::with_capacity(text.len());
            let mut buf = String::new();
            for ch in text.chars() {
                if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.') {
                    buf.push(ch);
                } else {
                    if !buf.is_empty() {
                        if wildcard_token_match(trimmed, &buf) {
                            *count += 1;
                            next.push_str("[REDACTED]");
                        } else {
                            next.push_str(&buf);
                        }
                        buf.clear();
                    }
                    next.push(ch);
                }
            }
            if !buf.is_empty() {
                if wildcard_token_match(trimmed, &buf) {
                    *count += 1;
                    next.push_str("[REDACTED]");
                } else {
                    next.push_str(&buf);
                }
            }
            text = next;
        }
    }
    text
}

fn run_redact_text(inv: &PluginInvocation, opts: &RedactOptions, suffix: &str) -> Result<PluginResult, String> {
    let mut outputs = Vec::new();
    let mut items = Vec::new();
    let mut grand_total = 0usize;

    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let raw = fs::read_to_string(file.effective_path())
            .map_err(|e| format!("无法按 UTF-8 文本读取 {name}：{e}"))?;
        let (redacted, stats) = redact_content(&raw, &opts);
        grand_total += stats.total();

        let out_dir = format!("{}/redact_{idx}", inv.work_directory.trim_end_matches('/'));
        fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
        let out_path = format!("{out_dir}/output.txt");
        fs::write(&out_path, redacted).map_err(|e| e.to_string())?;

        let suggested = redacted_name(&name, suffix);
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
        items.push(PluginResultItem {
            label: name,
            value: format!(
                "共打码 {} 处（手机 {} / 邮箱 {} / 身份证 {} / 银行卡 {} / 密钥 {} / IP {} / 自定义 {}）→ {}",
                stats.total(), stats.phones, stats.emails, stats.id_cards, stats.bank_cards, stats.secrets, stats.ipv4, stats.custom, suggested
            ),
            copyable: true,
        });
    }

    Ok(PluginResult {
        outputs,
        notification: Some(format!("脱敏完成：共打码 {grand_total} 处敏感信息")),
        result_view: Some(PluginResultViewSchema {
            title: "敏感信息脱敏完成".to_string(),
            summary: Some(format!("处理 {} 个文件，累计打码 {grand_total} 处敏感信息。", inv.files.len())),
            items,
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_all_sensitive_categories_and_custom_patterns() {
        let sample = "Phone: 13812345678\nEmail: alice.wang@example.com\nID: 11010119900307123X\nCard: 6222021234567890123\nKey: sk-proj-abc1234567890XYZ9876\nGH: ghp_1234567890abcdef123456\nIP: 192.168.10.25\nTag: internal_9981\n";
        let (out, stats) = redact_content(
            sample,
            &RedactOptions {
                phone: true,
                email: true,
                id_card: true,
                bank_card: true,
                secrets: true,
                ipv4: true,
                custom_patterns: vec!["internal_*".into()],
            },
        );
        assert_eq!(stats.phones, 1);
        assert_eq!(stats.emails, 1);
        assert_eq!(stats.id_cards, 1);
        assert_eq!(stats.bank_cards, 1);
        assert_eq!(stats.secrets, 2);
        assert_eq!(stats.ipv4, 1);
        assert_eq!(stats.custom, 1);
        assert!(out.contains("138****5678"));
        assert!(out.contains("a***@example.com"));
        assert!(out.contains("192.*.*.25"));
        assert!(out.contains("[REDACTED]"));
    }

    #[test]
    fn redact_and_exif_surfaces_validate_and_respond_to_events() {
        let tmp = std::env::temp_dir().join("mep_privacy_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let doc = tmp.join("app.log");
        fs::write(&doc, "user=13812345678 mail=bob@acme.org ip=10.20.30.40\n").unwrap();

        let redact_inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "redact-text".into(),
            files: vec![PluginFile {
                path: doc.to_string_lossy().into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some(doc.to_string_lossy().into()),
                file_name: Some("app.log".into()),
            }],
            work_directory: tmp.to_string_lossy().into(),
            parameters: None,
            culture: "zh-CN".into(),
        };
        let s = prepare(&redact_inv).unwrap().surface_v2.expect("redact surface");
        assert!(validate_surface_v2(&s).is_empty());

        let ev = PluginSurfaceV2EventRequest {
            surface_version: 2,
            invocation: redact_inv,
            surface_id: "privacy-redact-v2".into(),
            action_id: "refresh_redact".into(),
            node_id: None,
            event_type: None,
            payload: None,
            data_model: Some(BTreeMap::from([
                ("maskIpv4".into(), json!(true)),
                ("customPatterns".into(), json!("bob")),
            ])),
            form_values: None,
        };
        let upd = handle_surface_event(&ev).unwrap();
        let pd = upd.patch_data.unwrap();
        assert_eq!(pd["ipv4Hits"], json!(1));
        assert!(pd["redactedPreview"].as_str().unwrap().contains("10.*.*.40"));

        let exif_inv = PluginInvocation {
            invocation_id: "2".into(),
            command_id: "strip-image-exif".into(),
            files: vec![PluginFile {
                path: "/in/0/photo.jpg".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/photo.jpg".into()),
                file_name: Some("photo.jpg".into()),
            }],
            work_directory: tmp.to_string_lossy().into(),
            parameters: None,
            culture: "zh-CN".into(),
        };
        mock_host::with_mock(
            |op, _| match op {
                "exif.read" => Ok(json!({ "width": 1920, "height": 1080, "make": "Sony", "model": "A7M4" })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                let s2 = prepare(&exif_inv).unwrap().surface_v2.expect("exif surface");
                assert!(validate_surface_v2(&s2).is_empty());
                assert_eq!(s2.data_model.unwrap()["riskTone"], json!("warning"));
            },
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
