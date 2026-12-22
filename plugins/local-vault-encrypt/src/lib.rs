mod html_capsule;
mod png_stego;

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hmac::Hmac;
use macexplorer_plugin_sdk::*;
use pbkdf2::pbkdf2;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

export_plugin!(handle);

const MAGIC_V1: &[u8; 5] = b"MEVT\x01";
const MAGIC_V2: &[u8; 5] = b"MEVT\x02";
const BUNDLE_MAGIC: &[u8; 4] = b"MEB1";
const PBKDF2_ITERS: u32 = 100_000;
const MAX_HTML_PLAIN_BYTES: usize = 25 * 1024 * 1024;
const MAX_QR_BYTES: usize = 62;
const COVER_CANVAS_ID: &str = "vault_cover_canvas";
const QR_CANVAS_ID: &str = "vault_qr_canvas";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultHeader {
    pub version: u32,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub payload_format: Option<String>,
    pub cipher: String,
    pub kdf: String,
    pub iterations: u32,
    pub salt_b64: String,
    pub nonce_b64: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub hint: Option<String>,
    pub item_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BundleMeta {
    files: Vec<BundleEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BundleEntry {
    name: String,
    size: usize,
}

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

fn mode_label(mode: Option<&str>) -> &'static str {
    match mode {
        Some("stego_png") => "图种隐身 PNG",
        Some("self_html") => "浏览器自解压 HTML",
        _ => "旧版 .mevault 保险箱",
    }
}

pub fn password_strength_score(pw: &str) -> (i32, &'static str, &'static str) {
    if pw.is_empty() {
        return (0, "未输入", "neutral");
    }
    let len = pw.chars().count();
    let has_lower = pw.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = pw.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = pw.chars().any(|c| c.is_ascii_digit());
    let has_symbol = pw.chars().any(|c| !c.is_alphanumeric());
    let classes = [has_lower, has_upper, has_digit, has_symbol].iter().filter(|b| **b).count() as i32;
    let score = (len as i32 * 6 + classes * 12).clamp(10, 100);
    if score < 40 {
        (score, "偏弱", "danger")
    } else if score < 70 {
        (score, "中等", "warning")
    } else if score < 90 {
        (score, "强", "success")
    } else {
        (score, "极强", "accent")
    }
}

fn cover_palette(style: &str) -> (&'static str, &'static str, &'static str, &'static str, &'static str, &'static str) {
    match style {
        "sunset" => ("#FF1F1630", "#FFF97316", "#FF7C3AED", "#55FDE047", "#44FB7185", "#33FFFFFF"),
        "forest" => ("#FF0B2520", "#FF0F766E", "#FF064E3B", "#4434D399", "#33A7F3D0", "#22FFFFFF"),
        _ => ("#FF0F172A", "#FF1D4ED8", "#FF6D28D9", "#5538BDF8", "#44C084FC", "#28FFFFFF"),
    }
}

fn build_cover_layers(style: &str, custom_path: &str, embed_qr: bool, qr_data: &str) -> Vec<Value> {
    let mut layers = Vec::new();
    if !custom_path.trim().is_empty() {
        layers.push(json!({
            "type": "image",
            "path": custom_path.trim(),
            "x": 0, "y": 0, "width": 1200, "height": 800,
            "fit": "cover"
        }));
    } else {
        let (_, start_c, end_c, orb1, orb2, orb3) = cover_palette(style);
        layers.push(json!({ "type": "gradient", "x": 0, "y": 0, "width": 1200, "height": 800, "startColor": start_c, "endColor": end_c, "direction": "horizontal" }));
        layers.push(json!({ "type": "rect", "x": 680, "y": -140, "width": 660, "height": 660, "cornerRadius": 330, "color": orb1 }));
        layers.push(json!({ "type": "rect", "x": -180, "y": 360, "width": 640, "height": 640, "cornerRadius": 320, "color": orb2 }));
        layers.push(json!({ "type": "rect", "x": 420, "y": 240, "width": 360, "height": 360, "cornerRadius": 180, "color": orb3 }));
    }

    if embed_qr && !qr_data.is_empty() && qr_data.len() <= MAX_QR_BYTES {
        layers.push(json!({
            "type": "rect", "x": 968, "y": 568, "width": 188, "height": 188,
            "cornerRadius": 18, "color": "#EEFFFFFF"
        }));
        layers.push(json!({
            "type": "qr", "data": qr_data, "x": 982, "y": 582, "width": 160, "height": 160,
            "color": "#FF0F172A", "backgroundColor": "#FFFFFFFF", "quietZone": 2, "opacity": 1.0
        }));
    }
    layers
}

fn build_cover_canvas_node(style: &str, custom_path: &str, embed_qr: bool, qr_data: &str) -> PluginUiV2Node {
    let (bg, _, _, _, _, _) = cover_palette(style);
    ui_v2::canvas(1200, 800, bg, build_cover_layers(style, custom_path, embed_qr, qr_data))
        .id(COVER_CANVAS_ID)
        .grow(1.0)
}

fn build_qr_preview_node(qr_data: &str) -> PluginUiV2Node {
    let mut layers = vec![json!({
        "type": "rect", "x": 0, "y": 0, "width": 180, "height": 180,
        "cornerRadius": 12, "color": "#FFFFFFFF"
    })];
    if !qr_data.is_empty() && qr_data.len() <= MAX_QR_BYTES {
        layers.push(json!({
            "type": "qr", "data": qr_data, "x": 10, "y": 10, "width": 160, "height": 160,
            "color": "#FF0F172A", "backgroundColor": "#FFFFFFFF", "quietZone": 2, "opacity": 1.0
        }));
    } else {
        let (line1, line2) = if qr_data.is_empty() {
            ("填入封签或提示", "自动生成二维码")
        } else {
            ("超过 62 字节", "无法编码 QR")
        };
        layers.push(json!({
            "type": "text",
            "text": line1,
            "x": 90, "y": 68, "maxWidth": 156, "align": "center", "fontSize": 14, "color": "#FF64748B"
        }));
        layers.push(json!({
            "type": "text",
            "text": line2,
            "x": 90, "y": 94, "maxWidth": 156, "align": "center", "fontSize": 14, "color": "#FF64748B"
        }));
    }
    ui_v2::canvas(180, 180, "#FFFFFFFF", layers)
        .id(QR_CANVAS_ID)
        .width(120.0)
        .height(120.0)
}

fn extract_capsule_from_file(data: &[u8]) -> Result<Vec<u8>, String> {
    if png_stego::is_png(data) {
        return match png_stego::extract_from_png(data)? {
            Some(cap) => Ok(cap),
            None => Err("这张图片是普通 PNG，未检测到隐藏的密信胶囊。".into()),
        };
    }
    if data.starts_with(MAGIC_V2) || data.starts_with(MAGIC_V1) {
        return Ok(data.to_vec());
    }
    if let Ok(text) = std::str::from_utf8(data) {
        if let Some(cap) = html_capsule::extract_from_html(text) {
            return Ok(cap);
        }
        let trimmed = text.trim_start();
        if trimmed.starts_with("<!DOCTYPE") || trimmed.starts_with("<html") || trimmed.starts_with("<HTML") {
            return Err("这个 HTML 文件不包含密信胶囊数据。".into());
        }
    }
    Err("未在文件中检测到有效的密信胶囊数据（支持图种 PNG、自解压 HTML 或旧版 .mevault）。".into())
}

fn inspect_capsule_file(path: &str) -> Result<(String, String, String, String, String), String> {
    let raw = fs::read(path).map_err(|e| format!("读取文件失败：{e}"))?;
    let cap = extract_capsule_from_file(&raw)?;
    let (hdr, _, _) = parse_vault(&cap)?;
    let mode = mode_label(hdr.mode.as_deref()).to_string();
    let count = format!("{} 个隐藏文件", hdr.item_count);
    let note = hdr.note.unwrap_or_default();
    let hint = hdr.hint.unwrap_or_default();
    let algo = format!("{} / {} ({})", hdr.cipher, hdr.kdf, hdr.iterations);
    Ok((mode, count, note, hint, algo))
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let is_decrypt = inv.command_id == "decrypt";
    let default_name = inv
        .files
        .first()
        .map(|f| {
            let n = f.display_name();
            let stem = n.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or(n);
            format!("{stem}_capsule")
        })
        .unwrap_or_else(|| "secret_capsule".to_string());

    let (dec_path, dec_mode, dec_count, dec_note, dec_hint, dec_algo, dec_status) = if is_decrypt {
        if let Some(f) = inv.files.first() {
            match inspect_capsule_file(f.effective_path()) {
                Ok((m, c, n, h, a)) => (f.effective_path().to_string(), m, c, n, h, a, "已识别有效密信胶囊，请输入口令解密".to_string()),
                Err(e) => (f.effective_path().to_string(), "未识别".into(), "—".into(), String::new(), String::new(), "—".into(), e),
            }
        } else {
            (String::new(), "—".into(), "—".into(), String::new(), String::new(), "—".into(), "请选择密信文件".into())
        }
    } else {
        (String::new(), "—".into(), "—".into(), String::new(), String::new(), "—".into(), "选择封装模式后输入口令即可生成".into())
    };

    let mut dm = BTreeMap::new();
    dm.insert("activeTab".into(), json!(if is_decrypt { "decrypt" } else { "encrypt" }));
    dm.insert("mode".into(), json!("stego_png"));
    dm.insert("archiveName".into(), json!(default_name));
    dm.insert("password".into(), json!(""));
    dm.insert("confirmPassword".into(), json!(""));
    dm.insert("coverStyle".into(), json!("aurora"));
    dm.insert("customCoverPath".into(), json!(""));
    dm.insert("note".into(), json!(""));
    dm.insert("hint".into(), json!(""));
    dm.insert("embedQrOnCover".into(), json!(false));
    dm.insert("strengthPct".into(), json!(0));
    dm.insert("strengthText".into(), json!("未输入"));
    dm.insert("strengthTone".into(), json!("neutral"));
    dm.insert("qrHintText".into(), json!("公开封签或口令提示会自动生成可扫码 QR（≤ 62 字节）"));

    dm.insert("decryptPath".into(), json!(dec_path));
    dm.insert("decryptPassword".into(), json!(""));
    dm.insert("decMode".into(), json!(dec_mode));
    dm.insert("decCount".into(), json!(dec_count));
    dm.insert("decNote".into(), json!(if dec_note.trim().is_empty() { "（无）".to_string() } else { dec_note }));
    dm.insert("decHint".into(), json!(if dec_hint.trim().is_empty() { "（无）".to_string() } else { dec_hint }));
    dm.insert("decAlgo".into(), json!(dec_algo));
    dm.insert("decSummary".into(), json!(dec_status));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("已选中 {} 项 · AES-256-GCM 隐藏全部文件名与内容", inv.files.len())));

    let encrypt_left = ui_v2::pane(vec![ui_v2::flex_col(
        10.0,
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("伪装封面实时预览", "section").grow(1.0),
                    ui_v2::badge("", "neutral")
                        .bind("text", PluginUiV2Binding::expr("mode == 'self_html' ? 'HTML 离线自解压' : 'PNG 图种隐身'")),
                ],
            )])
            .padding("12,8"),
            build_cover_canvas_node("aurora", "", false, ""),
            ui_v2::card(
                "12,10",
                vec![ui_v2::flex_row(
                    12.0,
                    vec![
                        build_qr_preview_node(""),
                        ui_v2::flex_col(
                            6.0,
                            vec![
                                ui_v2::text_variant("公开封签 / 提示二维码", "section"),
                                ui_v2::text_variant("", "caption")
                                    .wrap_text(true)
                                    .bind("text", PluginUiV2Binding::path("qrHintText")),
                                ui_v2::toggle("将此二维码印在封面右下角", "embedQrOnCover")
                                    .on("change", "refresh_preview"),
                            ],
                        )
                        .grow(1.0),
                    ],
                )],
            ),
        ],
    )
    .padding("10")]);

    let encrypt_right = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::scroll(vec![ui_v2::flex_col(
                8.0,
                vec![
                    ui_v2::segmented_stretch(
                        vec![
                            json!({ "value": "stego_png", "label": "图种隐身 (.png)" }),
                            json!({ "value": "self_html", "label": "自解压 (.html)" }),
                        ],
                        "mode",
                    ),
                    ui_v2::text_variant("输出文件名", "muted"),
                    ui_v2::text_input("自动追加 .png 或 .html", "archiveName"),
                    ui_v2::divider(false),
                    ui_v2::text_variant("加密口令", "muted"),
                    ui_v2::password_input("请输入高强度口令", "password").on("change", "update_strength"),
                    ui_v2::password_input("再次输入同一口令", "confirmPassword"),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::progress_bar(Some("strengthPct"), false).grow(1.0),
                            ui_v2::badge("", "neutral")
                                .bind("text", PluginUiV2Binding::path("strengthText"))
                                .bind("tone", PluginUiV2Binding::path("strengthTone")),
                        ],
                    ),
                    ui_v2::divider(false),
                    ui_v2::text_variant("封面图样式（图种模式）", "muted"),
                    ui_v2::select(
                        vec![
                            json!({ "value": "aurora", "label": "极简极光（内置高清 PNG）" }),
                            json!({ "value": "sunset", "label": "暖阳海岸（内置高清 PNG）" }),
                            json!({ "value": "forest", "label": "静谧松林（内置高清 PNG）" }),
                        ],
                        "coverStyle",
                    )
                    .on("change", "refresh_preview"),
                    ui_v2::file_picker("file", "自选封面…", "customCoverPath")
                        .accept_extensions(&[".png"])
                        .on("change", "refresh_preview"),
                    ui_v2::divider(false),
                    ui_v2::text_variant("公开封签说明（可选明文）", "muted"),
                    ui_v2::text_input("例如：发给财务部 · 仅限内部查阅", "note").on("change", "refresh_preview"),
                    ui_v2::text_variant("密码提示（可选明文）", "muted"),
                    ui_v2::text_input("例如：项目代号 + 4 位日期", "hint").on("change", "refresh_preview"),
                ],
            )
            .padding("12")])
            .row(0),
            ui_v2::pane_footer(vec![ui_v2::button("立即封装密信", "primary", "run_encrypt")
                .bind("label", PluginUiV2Binding::expr("isBusy ? '正在封装加密…' : '立即封装密信'"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在执行 AES-256-GCM 认证加密…")),
                    ],
                )
                .align_h("stretch")])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let encrypt_tab = ui_v2::workspace_split(&["*", "356"], &[380.0, 300.0], vec![encrypt_left, encrypt_right])
        .tab("encrypt", "加密打包")
        .tab_icon("compress");

    let decrypt_tab = ui_v2::scroll(vec![ui_v2::flex_col(
        12.0,
        vec![
            ui_v2::card(
                "14,12",
                vec![ui_v2::flex_col(
                    8.0,
                    vec![
                        ui_v2::text_variant("选择密信胶囊文件", "section"),
                        ui_v2::file_picker("file", "选择密信…", "decryptPath")
                            .accept_extensions(&[".png", ".html", ".htm", ".mevault"])
                            .on("change", "inspect_capsule"),
                        ui_v2::banner("info", "识别状态", "")
                            .bind("message", PluginUiV2Binding::path("decSummary")),
                    ],
                )],
            ),
            ui_v2::card(
                "14,12",
                vec![ui_v2::flex_col(
                    6.0,
                    vec![
                        ui_v2::text_variant("密信封签元数据", "section"),
                        ui_v2::flex_row(8.0, vec![ui_v2::text_variant("胶囊类型", "muted").width(96.0), ui_v2::badge("", "accent").bind("text", PluginUiV2Binding::path("decMode"))]),
                        ui_v2::flex_row(8.0, vec![ui_v2::text_variant("隐藏文件数", "muted").width(96.0), ui_v2::text_bind(PluginUiV2Binding::path("decCount"))]),
                        ui_v2::flex_row(8.0, vec![ui_v2::text_variant("公开封签", "muted").width(96.0), ui_v2::text_bind(PluginUiV2Binding::path_or("decNote", json!("（无）")))]),
                        ui_v2::flex_row(8.0, vec![ui_v2::text_variant("密码提示", "muted").width(96.0), ui_v2::text_bind(PluginUiV2Binding::path_or("decHint", json!("（无）")))]),
                        ui_v2::flex_row(8.0, vec![ui_v2::text_variant("加密规格", "muted").width(96.0), ui_v2::text_variant("", "mono").bind("text", PluginUiV2Binding::path("decAlgo"))]),
                    ],
                )],
            ),
            ui_v2::card(
                "14,12",
                vec![ui_v2::flex_col(
                    8.0,
                    vec![
                        ui_v2::text_variant("输入解密口令", "section"),
                        ui_v2::password_input("请输入封装时设置的口令", "decryptPassword"),
                        ui_v2::button("验证封签并解密还原", "primary", "run_decrypt")
                            .bind("label", PluginUiV2Binding::expr("isBusy ? '正在解密校验…' : '验证封签并解密还原'"))
                            .enabled(PluginUiV2Binding::path("isBusy").not())
                            .local_on(
                                "click",
                                vec![
                                    PluginLocalAction::set("isBusy", json!(true)),
                                    PluginLocalAction::set("statusText", json!("正在校验封签与口令并解密…")),
                                ],
                            )
                            .align_h("stretch"),
                    ],
                )],
            ),
        ],
    )
    .padding("16")])
    .tab("decrypt", "解密还原")
    .tab_icon("options");

    let schema = PluginSurfaceV2Schema::new("local-vault-v3", "密信胶囊")
        .subtitle(format!("AES-256-GCM 图种隐身 / 自解压 HTML · 已选 {} 项", inv.files.len()))
        .icon("compress")
        .presentation("dialog")
        .size(1020, 720)
        .min_size(780, 560)
        .resizable(true)
        .show_title_bar_divider(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "activeTab", "mode", "archiveName", "password", "confirmPassword",
            "coverStyle", "customCoverPath", "note", "hint", "embedQrOnCover",
            "decryptPath", "decryptPassword", "isBusy",
        ])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("activeTab", json!("encrypt"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("activeTab", json!("decrypt"))]),
        ])
        .root(ui_v2::tabs("activeTab", vec![encrypt_tab, decrypt_tab]));

    Ok(PluginPreparation::with_surface_v2(schema))
}

fn qr_payload_from_req(req: &PluginSurfaceV2EventRequest) -> String {
    let note = req.data_str("note").unwrap_or("").trim();
    let hint = req.data_str("hint").unwrap_or("").trim();
    match (note.is_empty(), hint.is_empty()) {
        (false, false) => format!("{note} | {hint}"),
        (false, true) => note.to_string(),
        (true, false) => hint.to_string(),
        (true, true) => String::new(),
    }
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("statusText", json!(format!("操作失败：{err}")))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    match req.action_id.as_str() {
        "update_strength" => {
            let pw = req.data_str("password").unwrap_or("");
            let (pct, label, tone) = password_strength_score(pw);
            Ok(SurfaceV2Patch::new()
                .set("strengthPct", json!(pct))
                .set("strengthText", json!(label))
                .set("strengthTone", json!(tone))
                .build())
        }
        "refresh_preview" => {
            let style = req.data_str("coverStyle").unwrap_or("aurora");
            let custom = req.data_str("customCoverPath").unwrap_or("");
            let embed_qr = req.data_bool("embedQrOnCover").unwrap_or(false);
            let qr_data = qr_payload_from_req(req);
            let qr_hint = if qr_data.is_empty() {
                "公开封签或口令提示会自动生成可扫码 QR（≤ 62 字节）".to_string()
            } else if qr_data.len() > MAX_QR_BYTES {
                format!("当前文字共 {} 字节，超出 QR 版本 1–4 上限（62 字节），请精简。", qr_data.len())
            } else {
                format!("已生成公开 QR 预览（{} / 62 字节，不含加密口令）", qr_data.len())
            };
            Ok(SurfaceV2Patch::new()
                .set("qrHintText", json!(qr_hint))
                .replace_node(COVER_CANVAS_ID, build_cover_canvas_node(style, custom, embed_qr, &qr_data))
                .replace_node(QR_CANVAS_ID, build_qr_preview_node(&qr_data))
                .build())
        }
        "inspect_capsule" => {
            let path = req.data_str("decryptPath").unwrap_or("");
            if path.trim().is_empty() {
                return Ok(PluginSurfaceV2Update::default());
            }
            match inspect_capsule_file(path) {
                Ok((m, c, n, h, a)) => Ok(SurfaceV2Patch::new()
                    .set("decMode", json!(m))
                    .set("decCount", json!(c))
                    .set("decNote", json!(if n.trim().is_empty() { "（无）".to_string() } else { n }))
                    .set("decHint", json!(if h.trim().is_empty() { "（无）".to_string() } else { h }))
                    .set("decAlgo", json!(a))
                    .set("decSummary", json!("已识别有效密信胶囊，请输入口令解密"))
                    .build()),
                Err(e) => Ok(SurfaceV2Patch::new()
                    .set("decMode", json!("未识别"))
                    .set("decCount", json!("—"))
                    .set("decNote", json!("（无）"))
                    .set("decHint", json!("（无）"))
                    .set("decAlgo", json!("—"))
                    .set("decSummary", json!(e))
                    .build()),
            }
        }
        "run_encrypt" => {
            let pw = req.data_str("password").unwrap_or("");
            let confirm = req.data_str("confirmPassword").unwrap_or("");
            let mode = req.data_str("mode").unwrap_or("stego_png");
            let archive = req.data_str("archiveName").unwrap_or("secret_capsule");
            let style = req.data_str("coverStyle").unwrap_or("aurora");
            let custom = req.data_str("customCoverPath").unwrap_or("");
            let note = req.data_str("note").map(|s| s.to_string());
            let hint = req.data_str("hint").map(|s| s.to_string());
            let embed_qr = req.data_bool("embedQrOnCover").unwrap_or(false);
            let qr_data = qr_payload_from_req(req);
            let res = run_encrypt(
                &req.invocation,
                pw,
                confirm,
                mode,
                archive,
                style,
                custom,
                note,
                hint,
                embed_qr,
                &qr_data,
            )?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .result(res, true)
                .build())
        }
        "run_decrypt" => {
            let path = req
                .data_str("decryptPath")
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .or_else(|| req.invocation.files.first().map(|f| f.effective_path().to_string()))
                .ok_or("请先选择需要解密的密信文件")?;
            let pw = req.data_str("decryptPassword").unwrap_or("");
            let res = run_decrypt(&req.invocation, &path, pw)?;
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
        "encrypt" => {
            let note = inv.param_str("note").map(|s| s.to_string());
            let hint = inv.param_str("hint").map(|s| s.to_string());
            run_encrypt(
                inv,
                inv.param_str("password").unwrap_or(""),
                inv.param_str("confirmPassword").unwrap_or(""),
                inv.param_str("mode").unwrap_or("stego_png"),
                inv.param_str("archiveName").unwrap_or("secret_capsule"),
                inv.param_str("coverStyle").unwrap_or("aurora"),
                inv.param_str("customCoverPath").unwrap_or(""),
                note,
                hint,
                false,
                "",
            )
        }
        "decrypt" => {
            let file = inv.files.first().ok_or("未选择密信文件")?;
            run_decrypt(inv, file.effective_path(), inv.param_str("password").unwrap_or(""))
        }
        other => Err(format!("未知命令：{other}")),
    }
}

pub fn encrypt_capsule(
    plain: &[u8],
    password: &str,
    mode: &str,
    payload_format: &str,
    note: Option<String>,
    hint: Option<String>,
    item_count: usize,
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), String> {
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    getrandom::getrandom(&mut salt).map_err(|e| format!("生成随机盐失败：{e}"))?;
    getrandom::getrandom(&mut nonce_bytes).map_err(|e| format!("生成随机 Nonce 失败：{e}"))?;

    let mut key = [0u8; 32];
    pbkdf2::<Hmac<Sha256>>(password.as_bytes(), &salt, PBKDF2_ITERS, &mut key)
        .map_err(|e| format!("密钥派生失败：{e}"))?;

    let header = VaultHeader {
        version: 2,
        mode: Some(mode.to_string()),
        payload_format: Some(payload_format.to_string()),
        cipher: "AES-256-GCM".to_string(),
        kdf: "PBKDF2-HMAC-SHA256".to_string(),
        iterations: PBKDF2_ITERS,
        salt_b64: B64.encode(salt),
        nonce_b64: B64.encode(nonce_bytes),
        note: note.filter(|s| !s.trim().is_empty()),
        hint: hint.filter(|s| !s.trim().is_empty()),
        item_count,
    };
    let hdr_bytes = serde_json::to_vec(&header).map_err(|e| e.to_string())?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| format!("初始化加密器失败：{e}"))?;
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload { msg: plain, aad: &hdr_bytes },
        )
        .map_err(|_| "AES-256-GCM 加密失败".to_string())?;

    let mut capsule = Vec::with_capacity(MAGIC_V2.len() + 4 + hdr_bytes.len() + ciphertext.len());
    capsule.extend_from_slice(MAGIC_V2);
    capsule.extend_from_slice(&(hdr_bytes.len() as u32).to_be_bytes());
    capsule.extend_from_slice(&hdr_bytes);
    capsule.extend_from_slice(&ciphertext);
    Ok((capsule, hdr_bytes, ciphertext))
}

pub fn parse_vault(data: &[u8]) -> Result<(VaultHeader, &[u8], &[u8]), String> {
    if data.len() < 9 || (!data.starts_with(MAGIC_V2) && !data.starts_with(MAGIC_V1)) {
        return Err("不是有效的密信胶囊数据。".to_string());
    }
    let hdr_len = u32::from_be_bytes(data[5..9].try_into().unwrap()) as usize;
    if hdr_len == 0 || 9 + hdr_len > data.len() {
        return Err("密信胶囊头部损坏。".to_string());
    }
    let hdr_bytes = &data[9..9 + hdr_len];
    let header: VaultHeader =
        serde_json::from_slice(hdr_bytes).map_err(|e| format!("密信头部解析失败：{e}"))?;
    Ok((header, hdr_bytes, &data[9 + hdr_len..]))
}

pub fn decrypt_bytes(vault_data: &[u8], password: &str) -> Result<(VaultHeader, Vec<u8>), String> {
    let (header, hdr_bytes, ciphertext) = parse_vault(vault_data)?;
    let salt = B64.decode(&header.salt_b64).map_err(|_| "盐值格式损坏".to_string())?;
    let nonce_vec = B64.decode(&header.nonce_b64).map_err(|_| "Nonce 格式损坏".to_string())?;
    if nonce_vec.len() != 12 {
        return Err("Nonce 长度无效".to_string());
    }
    let mut key = [0u8; 32];
    pbkdf2::<Hmac<Sha256>>(password.as_bytes(), &salt, header.iterations.max(1000), &mut key)
        .map_err(|e| format!("密钥派生失败：{e}"))?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| "密钥无效".to_string())?;
    let plain = cipher
        .decrypt(
            Nonce::from_slice(&nonce_vec),
            Payload { msg: ciphertext, aad: hdr_bytes },
        )
        .map_err(|_| "口令错误或密信文件已被篡改，校验未通过。".to_string())?;
    Ok((header, plain))
}

pub fn encode_meb1_bundle(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let meta = BundleMeta {
        files: files
            .iter()
            .map(|(name, bytes)| BundleEntry { name: name.clone(), size: bytes.len() })
            .collect(),
    };
    let meta_bytes = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
    let total_data: usize = files.iter().map(|(_, b)| b.len()).sum();
    let mut out = Vec::with_capacity(8 + meta_bytes.len() + total_data);
    out.extend_from_slice(BUNDLE_MAGIC);
    out.extend_from_slice(&(meta_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(&meta_bytes);
    for (_, b) in files {
        out.extend_from_slice(b);
    }
    Ok(out)
}

pub fn decode_meb1_bundle(plain: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if plain.len() < 8 || &plain[..4] != BUNDLE_MAGIC {
        return Err("不是有效的 MEB1 文件束。".into());
    }
    let meta_len = u32::from_be_bytes(plain[4..8].try_into().unwrap()) as usize;
    if 8 + meta_len > plain.len() {
        return Err("密信文件束元数据损坏。".into());
    }
    let meta: BundleMeta =
        serde_json::from_slice(&plain[8..8 + meta_len]).map_err(|e| format!("解析文件束失败：{e}"))?;
    let mut pos = 8 + meta_len;
    let mut files = Vec::with_capacity(meta.files.len());
    for entry in meta.files {
        if pos + entry.size > plain.len() {
            return Err("密信文件束内容截断。".into());
        }
        files.push((entry.name, plain[pos..pos + entry.size].to_vec()));
        pos += entry.size;
    }
    Ok(files)
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '\0'))
        .collect();
    if cleaned.is_empty() { "secret_capsule".to_string() } else { cleaned }
}

fn collect_input_files(
    dir: &Path,
    prefix: &str,
    out: &mut Vec<(String, Vec<u8>)>,
    total_bytes: &mut usize,
    limit: usize,
) -> Result<(), String> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("读取目录失败：{e}"))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".DS_Store" {
            continue;
        }
        let path = entry.path();
        let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        if path.is_dir() {
            collect_input_files(&path, &rel, out, total_bytes, limit)?;
        } else if path.is_file() {
            let bytes = fs::read(&path).map_err(|e| format!("读取 {rel} 失败：{e}"))?;
            *total_bytes += bytes.len();
            if *total_bytes > limit {
                return Err(format!(
                    "浏览器自解压 HTML 密信总大小上限为 {} MB，更大文件请切换到「图种隐身 (.png)」模式。",
                    limit / (1024 * 1024)
                ));
            }
            out.push((rel, bytes));
        }
    }
    Ok(())
}

fn render_cover_png(style: &str, custom_path: &str, embed_qr: bool, qr_data: &str, out_path: &str) -> Result<Vec<u8>, String> {
    let (bg, _, _, _, _, _) = cover_palette(style);
    host::canvas_render_typed(&json!({
        "width": 1200,
        "height": 800,
        "backgroundColor": bg,
        "format": "png",
        "quality": 95,
        "output": out_path,
        "layers": build_cover_layers(style, custom_path, embed_qr, qr_data)
    }))?;
    fs::read(out_path).map_err(|e| format!("读取封面图失败：{e}"))
}

#[allow(clippy::too_many_arguments)]
fn run_encrypt(
    inv: &PluginInvocation,
    password: &str,
    confirm: &str,
    mode: &str,
    raw_name: &str,
    cover_style: &str,
    custom_cover_path: &str,
    note: Option<String>,
    hint: Option<String>,
    embed_qr: bool,
    qr_data: &str,
) -> Result<PluginResult, String> {
    if password.is_empty() {
        return Err("请输入加密口令。".to_string());
    }
    if password != confirm {
        return Err("两次输入的口令不一致，请重新输入。".to_string());
    }
    let base_name = sanitize_filename(
        raw_name
            .trim_end_matches(".png")
            .trim_end_matches(".html")
            .trim_end_matches(".htm")
            .trim_end_matches(".mevault"),
    );

    if mode == "self_html" {
        report_progress(&PluginProgress {
            message: "正在打包并加密生成离线 HTML 密信…".into(),
            percent: Some(30.0),
            show_in_task_panel: true,
            task_title: Some("封装密信胶囊".into()),
        });

        let mut files = Vec::new();
        let mut total_bytes = 0usize;
        for f in &inv.files {
            let p = Path::new(f.effective_path());
            if p.is_dir() {
                collect_input_files(p, &f.display_name(), &mut files, &mut total_bytes, MAX_HTML_PLAIN_BYTES)?;
            } else {
                let bytes = fs::read(p).map_err(|e| format!("读取 {} 失败：{e}", f.display_name()))?;
                total_bytes += bytes.len();
                if total_bytes > MAX_HTML_PLAIN_BYTES {
                    return Err(format!(
                        "浏览器自解压 HTML 密信总大小上限为 {} MB，更大文件请切换到「图种隐身 (.png)」模式。",
                        MAX_HTML_PLAIN_BYTES / (1024 * 1024)
                    ));
                }
                files.push((f.display_name(), bytes));
            }
        }
        if files.is_empty() {
            return Err("选中的目录中没有可封装的文件。".into());
        }

        let item_count = files.len();
        let bundle = encode_meb1_bundle(&files)?;
        let (capsule, hdr_bytes, ciphertext) = encrypt_capsule(
            &bundle, password, "self_html", "meb1", note.clone(), hint.clone(), item_count,
        )?;
        let html = html_capsule::build_self_decrypt_html(
            &base_name, note.as_deref(), hint.as_deref(), item_count, &capsule, &hdr_bytes, &ciphertext,
        );
        let suggested = format!("{base_name}.html");
        let out_path = format!("{}/{suggested}", inv.work_directory.trim_end_matches('/'));
        fs::write(&out_path, html.as_bytes()).map_err(|e| format!("写入 HTML 密信失败：{e}"))?;

        return Ok(PluginResult {
            outputs: vec![PluginOutput {
                path: out_path,
                suggested_name: suggested.clone(),
                source_path: inv.files.first().map(|f| f.path.clone()),
                subdirectory: None,
            }],
            notification: Some(format!("已生成浏览器离线自解压密信：{suggested}")),
            result_view: Some(PluginResultViewSchema {
                title: "浏览器自解压密信已生成".into(),
                summary: Some("对方无需安装任何软件，在 Mac / Windows / 手机浏览器中双击打开输入口令即可完全离线解密。".into()),
                items: vec![
                    PluginResultItem { label: "输出文件".into(), value: suggested, copyable: true },
                    PluginResultItem { label: "封装模式".into(), value: "浏览器零依赖离线自解压 (.html)".into(), copyable: false },
                    PluginResultItem { label: "隐藏文件数".into(), value: format!("{item_count} 个文件（文件名已全隐藏）"), copyable: false },
                    PluginResultItem { label: "密信体积".into(), value: format!("{} 字节", html.len()), copyable: false },
                    PluginResultItem { label: "加密规格".into(), value: format!("AES-256-GCM / PBKDF2-SHA256 ({PBKDF2_ITERS} 次迭代)"), copyable: true },
                ],
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    report_progress(&PluginProgress {
        message: "正在打包原始文件并绘制伪装封面图…".into(),
        percent: Some(45.0),
        show_in_task_panel: true,
        task_title: Some("封装图种密信".into()),
    });

    let sources: Vec<&str> = inv.files.iter().map(|f| f.effective_path()).collect();
    let zip_path = format!("{}/plain.zip", inv.work_directory.trim_end_matches('/'));
    let zip_info = host::zip_create(&sources, &zip_path)?;
    let entry_count = zip_info
        .get("entries")
        .and_then(|v| v.as_u64())
        .unwrap_or(inv.files.len() as u64) as usize;

    let plain_zip = fs::read(&zip_path).map_err(|e| format!("读取临时打包数据失败：{e}"))?;
    let (capsule, _, _) = encrypt_capsule(&plain_zip, password, "stego_png", "zip", note, hint, entry_count)?;

    let cover_path = format!("{}/cover_raw.png", inv.work_directory.trim_end_matches('/'));
    let cover_png = render_cover_png(cover_style, custom_cover_path, embed_qr, qr_data, &cover_path)?;
    let stego_png = png_stego::embed_in_png(&cover_png, &capsule)?;
    let suggested = format!("{base_name}.png");
    let out_path = format!("{}/{suggested}", inv.work_directory.trim_end_matches('/'));
    fs::write(&out_path, &stego_png).map_err(|e| format!("写入图种 PNG 失败：{e}"))?;

    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: inv.files.first().map(|f| f.path.clone()),
            subdirectory: None,
        }],
        notification: Some(format!("已将 {entry_count} 个文件隐身藏入 {suggested}")),
        result_view: Some(PluginResultViewSchema {
            title: "图种隐身密信已生成".into(),
            summary: Some("表面是一张正常预览的艺术 PNG 图片。转发时请勾选「原图」避免社交软件二次压缩。".into()),
            items: vec![
                PluginResultItem { label: "输出图片".into(), value: suggested, copyable: true },
                PluginResultItem { label: "封装模式".into(), value: "图种隐身 PNG（标准 meVt 私有块 + CRC32）".into(), copyable: false },
                PluginResultItem { label: "隐藏文件数".into(), value: format!("{entry_count} 个文件（文件名已全隐藏）"), copyable: false },
                PluginResultItem { label: "成图大小".into(), value: format!("{} 字节", stego_png.len()), copyable: false },
                PluginResultItem { label: "加密规格".into(), value: format!("AES-256-GCM / PBKDF2-SHA256 ({PBKDF2_ITERS} 次迭代)"), copyable: true },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn collect_files_recursively(dir: &Path, base_rel: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = if base_rel.is_empty() { name.clone() } else { format!("{base_rel}/{name}") };
        if path.is_dir() {
            collect_files_recursively(&path, &rel, out)?;
        } else if path.is_file() {
            out.push((path.to_string_lossy().to_string(), rel));
        }
    }
    Ok(())
}

fn strip_known_ext(name: &str) -> String {
    for ext in [".png", ".PNG", ".html", ".htm", ".HTML", ".HTM", ".mevault"] {
        if let Some(s) = name.strip_suffix(ext) {
            return s.to_string();
        }
    }
    name.to_string()
}

fn run_decrypt(inv: &PluginInvocation, file_path: &str, password: &str) -> Result<PluginResult, String> {
    if password.is_empty() {
        return Err("请输入解密口令。".to_string());
    }
    report_progress(&PluginProgress {
        message: "正在校验封签与口令并解密…".into(),
        percent: Some(35.0),
        show_in_task_panel: true,
        task_title: Some("解密密信胶囊".into()),
    });

    let raw_data = fs::read(file_path).map_err(|e| format!("读取文件失败：{e}"))?;
    let capsule_data = extract_capsule_from_file(&raw_data)?;
    let (hdr, plain) = decrypt_bytes(&capsule_data, password)?;

    let file_name = file_path.rsplit('/').next().unwrap_or("capsule");
    let stem = strip_known_ext(file_name);
    let subdir_name = format!("{stem}_decrypted");
    let work_root = inv.work_directory.trim_end_matches('/');
    let extract_root = format!("{work_root}/extracted");
    let _ = fs::remove_dir_all(&extract_root);
    fs::create_dir_all(&extract_root).map_err(|e| format!("创建临时目录失败：{e}"))?;

    let mut extracted_files: Vec<(String, String)> = Vec::new();
    let zip_path = format!("{work_root}/decrypted.zip");

    if plain.starts_with(BUNDLE_MAGIC) {
        let bundle_files = decode_meb1_bundle(&plain)?;
        for (rel, bytes) in bundle_files {
            let safe_rel = rel.trim_start_matches('/');
            if safe_rel.contains("..") {
                return Err("检测到不安全的相对路径，已拒绝解压。".into());
            }
            let target = Path::new(&extract_root).join(safe_rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建子目录失败：{e}"))?;
            }
            fs::write(&target, &bytes).map_err(|e| format!("写出 {safe_rel} 失败：{e}"))?;
            extracted_files.push((target.to_string_lossy().to_string(), safe_rel.to_string()));
        }
        if extracted_files.iter().any(|(_, rel)| rel.contains('/')) {
            let _ = host::zip_create(&[&extract_root], &zip_path)?;
        }
    } else {
        fs::write(&zip_path, &plain).map_err(|e| format!("写入临时解密包失败：{e}"))?;
        host::zip_extract(&zip_path, &extract_root)?;
        collect_files_recursively(Path::new(&extract_root), "", &mut extracted_files)?;
    }

    let source_path = inv.files.first().map(|f| f.path.clone());
    let mut outputs = Vec::new();
    let has_nested = extracted_files.iter().any(|(_, rel)| rel.contains('/'));
    if has_nested {
        outputs.push(PluginOutput {
            path: zip_path,
            suggested_name: format!("{stem}_decrypted.zip"),
            source_path,
            subdirectory: None,
        });
    } else {
        for (abs, rel) in &extracted_files {
            outputs.push(PluginOutput {
                path: abs.clone(),
                suggested_name: rel.clone(),
                source_path: source_path.clone(),
                subdirectory: Some(subdir_name.clone()),
            });
        }
    }

    let mut items = vec![PluginResultItem { label: "来源类型".into(), value: mode_label(hdr.mode.as_deref()).into(), copyable: false }];
    if let Some(n) = hdr.note.as_deref().filter(|s| !s.trim().is_empty()) {
        items.push(PluginResultItem { label: "防篡改封签".into(), value: n.to_string(), copyable: true });
    }
    for (_, rel) in extracted_files.iter().take(20) {
        items.push(PluginResultItem { label: "已还原文件".into(), value: rel.clone(), copyable: true });
    }

    Ok(PluginResult {
        outputs,
        notification: Some(format!("解密成功：共还原 {} 个文件", extracted_files.len())),
        result_view: Some(PluginResultViewSchema {
            title: "密信胶囊解密成功".into(),
            summary: Some(if has_nested {
                "密信包含多层目录结构，已完整还原为标准 ZIP 压缩包。".into()
            } else {
                format!("已还原 {} 个文件到目录「{subdir_name}」。", extracted_files.len())
            }),
            items,
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_valid_png() -> Vec<u8> {
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let ihdr: [u8; 13] = [0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0];
        png.extend_from_slice(&(ihdr.len() as u32).to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&ihdr);
        let mut c = b"IHDR".to_vec();
        c.extend_from_slice(&ihdr);
        png.extend_from_slice(&png_stego::crc32(&c).to_be_bytes());
        png.extend_from_slice(&0u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&png_stego::crc32(b"IEND").to_be_bytes());
        png
    }

    #[test]
    fn stego_png_and_html_roundtrip_and_tamper_rejection() {
        let files = vec![
            ("secret.txt".into(), b"hello confidential world".to_vec()),
            ("nested/doc.md".into(), b"# Top Secret".to_vec()),
        ];
        let bundle = encode_meb1_bundle(&files).unwrap();
        let (capsule, hdr_bytes, ct) = encrypt_capsule(
            &bundle, "S3cur3!Pass", "stego_png", "meb1", Some("发给财务部".into()), Some("测试提示".into()), 2,
        ).unwrap();

        let base_png = minimal_valid_png();
        assert!(png_stego::extract_from_png(&base_png).unwrap().is_none());
        let stego = png_stego::embed_in_png(&base_png, &capsule).unwrap();
        let extracted = png_stego::extract_from_png(&stego).unwrap().unwrap();
        assert_eq!(extracted, capsule);
        let (hdr, plain) = decrypt_bytes(&extracted, "S3cur3!Pass").unwrap();
        assert_eq!(hdr.note.as_deref(), Some("发给财务部"));
        assert_eq!(decode_meb1_bundle(&plain).unwrap(), files);

        let mut bad_stego = stego.clone();
        let mid = bad_stego.len() - 20;
        bad_stego[mid] ^= 0xFF;
        assert!(png_stego::extract_from_png(&bad_stego).is_err());
        assert!(decrypt_bytes(&capsule, "WrongPass").unwrap_err().contains("口令错误"));

        let html = html_capsule::build_self_decrypt_html("机密报告", Some("发给财务部"), Some("测试提示"), 2, &capsule, &hdr_bytes, &ct);
        assert_eq!(html_capsule::extract_from_html(&html).unwrap(), capsule);
    }

    #[test]
    fn surface_v2_validates_strength_qr_and_gradient_direction() {
        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "encrypt".into(),
            files: vec![PluginFile {
                path: "/in/0/secret.pdf".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/secret.pdf".into()),
                file_name: Some("secret.pdf".into()),
            }],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        };
        let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
        let issues = validate_surface_v2(&s);
        assert!(issues.is_empty(), "issues: {issues:?}");

        let layers = build_cover_layers("aurora", "", true, "public-seal-2026");
        assert_eq!(layers[0]["direction"], json!("horizontal"));
        assert!(layers.iter().any(|l| l["type"] == "qr"));

        let (score, _, _) = password_strength_score("Str0ng!Pass#2026");
        assert!(score >= 90);

        let ev = PluginSurfaceV2EventRequest {
            surface_version: 2,
            invocation: inv,
            surface_id: "local-vault-v3".into(),
            action_id: "refresh_preview".into(),
            node_id: None,
            event_type: None,
            payload: None,
            data_model: Some(BTreeMap::from([
                ("coverStyle".into(), json!("forest")),
                ("embedQrOnCover".into(), json!(true)),
                ("note".into(), json!("seal-ok")),
            ])),
            form_values: None,
        };
        let upd = handle_surface_event(&ev).unwrap();
        assert_eq!(upd.patch_nodes.unwrap().len(), 2);
    }
}
