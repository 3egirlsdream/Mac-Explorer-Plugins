use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

export_plugin!(handle);

const HISTORY_KEY: &str = "upload_history_v1";
const MAX_HISTORY: usize = 30;
const MAX_QR_BYTES: usize = 62;
const QR_CANVAS_ID: &str = "upload_qr_canvas";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UploadRecord {
    id: String,
    name: String,
    url: String,
    is_image: bool,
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

fn load_history() -> Vec<UploadRecord> {
    host::storage_get(HISTORY_KEY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_history(items: &[UploadRecord]) {
    if let Ok(raw) = serde_json::to_string(items) {
        let _ = host::storage_set(HISTORY_KEY, &raw);
    }
}

fn history_to_list_items(items: &[UploadRecord], query: &str) -> Vec<Value> {
    let q = query.trim().to_ascii_lowercase();
    items
        .iter()
        .filter(|r| q.is_empty() || r.name.to_ascii_lowercase().contains(&q) || r.url.to_ascii_lowercase().contains(&q))
        .map(|r| {
            json!({
                "id": r.id,
                "title": r.name,
                "detail": r.url,
                "badge": if r.is_image { "图片" } else { "文件" },
                "badgeTone": if r.is_image { "accent" } else { "neutral" },
                "tooltip": r.url,
            })
        })
        .collect()
}

fn build_qr_canvas(url: &str, color: &str) -> PluginUiV2Node {
    let mut layers = vec![json!({
        "type": "rect", "x": 0, "y": 0, "width": 220, "height": 220,
        "cornerRadius": 12, "color": "#FFFFFFFF"
    })];
    if !url.is_empty() && url.len() <= MAX_QR_BYTES {
        layers.push(json!({
            "type": "qr",
            "data": url,
            "x": 14, "y": 14, "width": 192, "height": 192,
            "color": color,
            "backgroundColor": "#FFFFFFFF",
            "quietZone": 2,
            "opacity": 1.0
        }));
    } else {
        let (line1, line2) = if url.is_empty() {
            ("上传完成后", "自动生成分享二维码")
        } else {
            ("链接超过 62 字节", "请使用右侧一键复制")
        };
        layers.push(json!({
            "type": "text",
            "text": line1,
            "x": 110, "y": 88, "maxWidth": 188, "align": "center", "fontSize": 14, "color": "#FF64748B"
        }));
        layers.push(json!({
            "type": "text",
            "text": line2,
            "x": 110, "y": 114, "maxWidth": 188, "align": "center", "fontSize": 14, "color": "#FF64748B"
        }));
    }
    ui_v2::canvas(220, 220, "#FFFFFFFF", layers)
        .id(QR_CANVAS_ID)
        .width(184.0)
        .height(184.0)
        .align_h("center")
}

fn qr_status_text(url: &str) -> String {
    if url.is_empty() {
        "支持短直链 QR 编码（ISO/IEC 18004 版本 1–4，≤ 62 字节）".into()
    } else if url.len() > MAX_QR_BYTES {
        format!("当前 URL 共 {} 字节，超过 QR 上限（62 字节），请使用直链复制。", url.len())
    } else {
        format!("扫码直达（{} / 62 字节）", url.len())
    }
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let saved_url = host::setting_get("uploadUrl").ok().flatten().unwrap_or_default();
    let history = load_history();
    let queue_items: Vec<Value> = inv
        .files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let n = f.display_name();
            let img = is_image_name(&n) || n.to_ascii_lowercase().ends_with(".webp");
            json!({
                "id": format!("q_{i}"),
                "title": n,
                "detail": "待上传",
                "badge": if img { "图片" } else { "文件" },
                "badgeTone": if img { "accent" } else { "neutral" },
            })
        })
        .collect();

    let mut dm = BTreeMap::new();
    dm.insert("activeTab".into(), json!("upload"));
    dm.insert("overrideUrl".into(), json!(saved_url));
    dm.insert("linkFormat".into(), json!("markdown"));
    dm.insert("compressWebp".into(), json!(true));
    dm.insert("webpQuality".into(), json!(85));
    dm.insert("qrColor".into(), json!("#0F172A"));
    dm.insert("queueItems".into(), json!(queue_items));
    dm.insert("selectedItemId".into(), json!(""));
    dm.insert("activeUrl".into(), json!(""));
    dm.insert("activeName".into(), json!(""));
    dm.insert("activeIsImage".into(), json!(false));
    dm.insert("activeCode".into(), json!(""));
    dm.insert("copyAllText".into(), json!(""));
    dm.insert("qrNote".into(), json!(qr_status_text("")));
    dm.insert("historyItems".into(), json!(history_to_list_items(&history, "")));
    dm.insert("historyQuery".into(), json!(""));
    dm.insert("selectedHistoryId".into(), json!(""));
    dm.insert("progressPct".into(), json!(0.0));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("hasResults".into(), json!(false));
    dm.insert(
        "statusText".into(),
        json!(if saved_url.is_empty() {
            "请先配置上传接口 URL 或点击右上角「接口配置」".to_string()
        } else {
            format!("已选中 {} 个文件 · 就绪", inv.files.len())
        }),
    );

    let upload_left = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,*,Auto"),
        vec![
            ui_v2::flex_col(
                8.0,
                vec![
                    ui_v2::banner("warning", "尚未配置默认图床", "填入上传接口 URL，或点击右上角「接口配置」保存默认端点与 Token。")
                        .visible(PluginUiV2Binding::not_empty("overrideUrl").not()),
                    ui_v2::text_input("上传接口 URL（https://your-host/api/upload）", "overrideUrl"),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::segmented(
                                vec![
                                    json!({ "value": "markdown", "label": "Markdown" }),
                                    json!({ "value": "url", "label": "纯直链" }),
                                    json!({ "value": "html", "label": "HTML" }),
                                ],
                                "linkFormat",
                            )
                            .on("change", "reformat_links"),
                            ui_v2::spacer(0.0, 0.0).grow(1.0),
                            ui_v2::toggle("转 WebP", "compressWebp"),
                            ui_v2::number_input(50.0, 100.0, 5.0, "webpQuality").suffix("%").width(96.0),
                        ],
                    ),
                    ui_v2::progress_bar(Some("progressPct"), false)
                        .visible(PluginUiV2Binding::gt("progressPct", 0.0)),
                ],
            )
            .row(0)
            .padding("12,10,12,8"),
            ui_v2::list("queueItems", "selectedItemId", "没有待上传文件")
                .row(1)
                .variant("files")
                .prop("padding", json!("8,4"))
                .on("select", "select_result"),
            ui_v2::pane_footer(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::button("复制全部链接", "secondary", "copy_all")
                        .visible(PluginUiV2Binding::path("hasResults")),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::button("立即上传", "primary", "start_upload")
                        .bind("label", PluginUiV2Binding::expr("isBusy ? '正在上传…' : '立即上传'"))
                        .enabled(PluginUiV2Binding::path("isBusy").not())
                        .local_on(
                            "click",
                            vec![
                                PluginLocalAction::set("isBusy", json!(true)),
                                PluginLocalAction::set("statusText", json!("正在上传文件到图床…")),
                            ],
                        ),
                ],
            )])
            .row(2)
            .padding("12,10"),
        ],
    )]);

    let upload_right = ui_v2::pane(vec![ui_v2::scroll(vec![ui_v2::flex_col(
        10.0,
        vec![
            ui_v2::text_variant("分享二维码（SDK 3.2.0 QR）", "section"),
            ui_v2::card(
                "12",
                vec![ui_v2::flex_col(
                    8.0,
                    vec![
                        build_qr_canvas("", "#0F172A"),
                        ui_v2::flex_row(
                            8.0,
                            vec![
                                ui_v2::text_variant("前景色", "muted").grow(1.0),
                                ui_v2::color_picker("qrColor", false).on("change", "refresh_qr"),
                            ],
                        ),
                        ui_v2::text_variant("", "caption")
                            .wrap_text(true)
                            .bind("text", PluginUiV2Binding::path("qrNote")),
                    ],
                )],
            ),
            ui_v2::image_url("contain", PluginUiV2Binding::path("activeUrl"))
                .height(128.0)
                .checkerboard(true)
                .visible(PluginUiV2Binding::all(vec![
                    PluginUiV2Binding::not_empty("activeUrl"),
                    PluginUiV2Binding::path("activeIsImage"),
                ])),
            ui_v2::code_block("activeCode", "markdown")
                .height(74.0)
                .visible(PluginUiV2Binding::not_empty("activeUrl")),
            ui_v2::flex_row(
                6.0,
                vec![
                    ui_v2::button("直链", "secondary", "copy_url").grow(1.0),
                    ui_v2::button("Markdown", "secondary", "copy_md").grow(1.0),
                    ui_v2::button("HTML", "secondary", "copy_html").grow(1.0),
                ],
            )
            .visible(PluginUiV2Binding::not_empty("activeUrl")),
        ],
    )
    .padding("12")])]);

    let upload_tab = ui_v2::workspace_split(&["*", "324"], &[360.0, 280.0], vec![upload_left, upload_right])
        .tab("upload", "上传与结果")
        .tab_icon("apps");

    let history_tab = ui_v2::grid(
        None,
        Some("Auto,*"),
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::search_input("搜索历史文件名或 URL…", "historyQuery")
                        .grow(1.0)
                        .on("change", "filter_history"),
                    ui_v2::button("清空历史", "ghost", "clear_history"),
                ],
            )])
            .row(0)
            .padding("12,8"),
            ui_v2::list("historyItems", "selectedHistoryId", "暂无上传历史记录")
                .row(1)
                .variant("files")
                .prop("padding", json!("10,6"))
                .on("select", "select_history"),
        ],
    )
    .tab("history", "上传历史")
    .tab_icon("document");

    let schema = PluginSurfaceV2Schema::new("quick-upload-v2", "图床与文件快传")
        .subtitle(format!("已选 {} 个文件 · 自动生成 QR 与分享链接", inv.files.len()))
        .icon("apps")
        .presentation("dialog")
        .size(1000, 700)
        .min_size(760, 520)
        .resizable(true)
        .show_title_bar_divider(true)
        .header_actions(vec![PluginUiAction::secondary("open_settings", "接口配置")])
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "activeTab", "overrideUrl", "linkFormat", "compressWebp", "webpQuality",
            "qrColor", "activeUrl", "activeName", "activeIsImage", "copyAllText",
            "historyQuery", "isBusy",
        ])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("activeTab", json!("upload"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("activeTab", json!("history"))]),
        ])
        .root(ui_v2::tabs("activeTab", vec![upload_tab, history_tab]));

    Ok(PluginPreparation::with_surface_v2(schema))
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
    let qr_color = req.data_str("qrColor").unwrap_or("#0F172A");
    let link_fmt = req.data_str("linkFormat").unwrap_or("markdown");

    match req.action_id.as_str() {
        "open_settings" => Ok(SurfaceV2Patch::new()
            .host_action(PluginHostAction::open_plugin_settings())
            .build()),
        "refresh_qr" => {
            let active_url = req.data_str("activeUrl").unwrap_or("");
            Ok(SurfaceV2Patch::new()
                .replace_node(QR_CANVAS_ID, build_qr_canvas(active_url, qr_color))
                .set("qrNote", json!(qr_status_text(active_url)))
                .build())
        }
        "reformat_links" => {
            let url = req.data_str("activeUrl").unwrap_or("");
            let name = req.data_str("activeName").unwrap_or("");
            let is_img = req.data_bool("activeIsImage").unwrap_or(false);
            let formatted = if url.is_empty() { String::new() } else { format_link(link_fmt, name, url, is_img) };
            Ok(SurfaceV2Patch::new().set("activeCode", json!(formatted)).build())
        }
        "select_result" => {
            let item_id = req.payload_str("itemId").unwrap_or("");
            let history = load_history();
            if let Some(rec) = history.iter().find(|r| r.id == item_id) {
                let code = format_link(link_fmt, &rec.name, &rec.url, rec.is_image);
                return Ok(SurfaceV2Patch::new()
                    .set("activeUrl", json!(rec.url))
                    .set("activeName", json!(rec.name))
                    .set("activeIsImage", json!(rec.is_image))
                    .set("activeCode", json!(code))
                    .set("qrNote", json!(qr_status_text(&rec.url)))
                    .replace_node(QR_CANVAS_ID, build_qr_canvas(&rec.url, qr_color))
                    .build());
            }
            Ok(PluginSurfaceV2Update::default())
        }
        "filter_history" => {
            let q = req.data_str("historyQuery").unwrap_or("");
            let h = load_history();
            Ok(SurfaceV2Patch::new().set("historyItems", json!(history_to_list_items(&h, q))).build())
        }
        "select_history" => {
            let id = req.payload_str("itemId").unwrap_or("");
            let h = load_history();
            if let Some(rec) = h.iter().find(|r| r.id == id) {
                let code = format_link(link_fmt, &rec.name, &rec.url, rec.is_image);
                return Ok(SurfaceV2Patch::new()
                    .set("activeTab", json!("upload"))
                    .set("activeUrl", json!(rec.url))
                    .set("activeName", json!(rec.name))
                    .set("activeIsImage", json!(rec.is_image))
                    .set("activeCode", json!(code))
                    .set("qrNote", json!(qr_status_text(&rec.url)))
                    .replace_node(QR_CANVAS_ID, build_qr_canvas(&rec.url, qr_color))
                    .build());
            }
            Ok(PluginSurfaceV2Update::default())
        }
        "clear_history" => {
            save_history(&[]);
            Ok(SurfaceV2Patch::new()
                .set("historyItems", json!([]))
                .toast("已清空上传历史", "success")
                .build())
        }
        "copy_url" | "copy_md" | "copy_html" => {
            let url = req.data_str("activeUrl").unwrap_or("");
            let name = req.data_str("activeName").unwrap_or("file");
            let is_img = req.data_bool("activeIsImage").unwrap_or(false);
            let fmt = match req.action_id.as_str() {
                "copy_url" => "url",
                "copy_html" => "html",
                _ => "markdown",
            };
            let text = format_link(fmt, name, url, is_img);
            let _ = host::clipboard_write_text(&text);
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(text))
                .toast("已复制到剪贴板", "success")
                .build())
        }
        "copy_all" => {
            let text = req.data_str("copyAllText").unwrap_or("").to_string();
            let _ = host::clipboard_write_text(&text);
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(text))
                .toast("已复制全部链接", "success")
                .build())
        }
        "start_upload" => {
            let override_url = req.data_str("overrideUrl").unwrap_or("");
            let compress_webp = req.data_bool("compressWebp").unwrap_or(true);
            let quality = req.data_i64("webpQuality").unwrap_or(85).clamp(50, 100);
            let uploaded = run_upload(&req.invocation, override_url, link_fmt, compress_webp, quality)?;

            let mut history = load_history();
            let mut result_list = Vec::new();
            let mut lines = Vec::new();
            let mut first: Option<UploadRecord> = None;

            for rec in uploaded {
                let line = format_link(link_fmt, &rec.name, &rec.url, rec.is_image);
                lines.push(line.clone());
                result_list.push(json!({
                    "id": rec.id,
                    "title": rec.name,
                    "detail": line,
                    "badge": "已上传",
                    "badgeTone": "success",
                    "tooltip": rec.url,
                }));
                if first.is_none() {
                    first = Some(rec.clone());
                }
                history.insert(0, rec);
            }
            history.truncate(MAX_HISTORY);
            save_history(&history);

            let copy_all = lines.join("\n");
            let _ = host::clipboard_write_text(&copy_all);
            let mut patch = SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("progressPct", json!(100.0))
                .set("hasResults", json!(true))
                .set("queueItems", json!(result_list))
                .set("historyItems", json!(history_to_list_items(&history, "")))
                .set("copyAllText", json!(copy_all.clone()))
                .host_action(PluginHostAction::copy_text(copy_all))
                .set("statusText", json!("上传完成，链接已自动复制到剪贴板"))
                .toast("上传成功并已复制链接", "success");
            if let Some(f) = first {
                let code = format_link(link_fmt, &f.name, &f.url, f.is_image);
                patch = patch
                    .set("selectedItemId", json!(f.id))
                    .set("activeUrl", json!(f.url))
                    .set("activeName", json!(f.name))
                    .set("activeIsImage", json!(f.is_image))
                    .set("activeCode", json!(code))
                    .set("qrNote", json!(qr_status_text(&f.url)))
                    .replace_node(QR_CANVAS_ID, build_qr_canvas(&f.url, qr_color));
            }
            Ok(patch.build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn is_image_name(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "heic" | "heif" | "bmp" | "tif" | "tiff")
}

pub fn extract_url_from_body(body: &str, path_spec: &str) -> Option<String> {
    if let Ok(val) = serde_json::from_str::<Value>(body) {
        for candidate in path_spec.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let mut cur = &val;
            let mut ok = true;
            for seg in candidate.split('.') {
                if let Some(next) = cur.get(seg) {
                    cur = next;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                if let Some(s) = cur.as_str() {
                    if s.starts_with("http://") || s.starts_with("https://") {
                        return Some(s.to_string());
                    }
                }
            }
        }
    }
    let trimmed = body.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    None
}

pub fn format_link(format: &str, name: &str, url: &str, is_img: bool) -> String {
    match format {
        "url" => url.to_string(),
        "html" => {
            if is_img {
                format!("<img src=\"{url}\" alt=\"{name}\" />")
            } else {
                format!("<a href=\"{url}\">{name}</a>")
            }
        }
        _ => {
            if is_img {
                format!("![{name}]({url})")
            } else {
                format!("[{name}]({url})")
            }
        }
    }
}

fn run_upload(
    inv: &PluginInvocation,
    override_url: &str,
    _link_format: &str,
    compress_webp: bool,
    quality: i64,
) -> Result<Vec<UploadRecord>, String> {
    let url = if !override_url.trim().is_empty() {
        override_url.trim().to_string()
    } else {
        host::setting_get("uploadUrl")
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .ok_or("未配置上传接口 URL，请在界面或「设置 → 插件 → 配置」中填写。")?
    };

    let field_name = host::setting_get("fieldName").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "file".into());
    let auth_header = host::setting_get("authHeader").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Authorization".into());
    let token = host::secret_get("apiToken").ok().flatten().unwrap_or_default();
    let path_spec = host::setting_get("urlJsonPath").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "data.url,url,data.links.url".into());

    let mut headers = Map::new();
    if !token.trim().is_empty() {
        headers.insert(auth_header, json!(token.trim()));
    }

    let mut out = Vec::new();
    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let img = is_image_name(&name) || name.to_ascii_lowercase().ends_with(".webp");
        report_progress(&PluginProgress {
            message: format!("正在上传 {name}…"),
            percent: Some(((idx + 1) as f64) * 100.0 / (inv.files.len().max(1) as f64)),
            show_in_task_panel: inv.files.len() > 1,
            task_title: Some("上传文件到图床".into()),
        });

        let mut upload_path = file.effective_path().to_string();
        if compress_webp && is_image_name(&name) {
            if let Ok(conv) = host::image_convert_typed(&json!({
                "input": upload_path,
                "format": "Webp",
                "workSubdir": format!("webp_{idx}"),
                "options": { "quality": quality, "stripMetadata": true }
            })) {
                if !conv.output_path.is_empty() {
                    upload_path = conv.output_path;
                }
            }
        }

        let resp = host::http_upload_file(&json!({
            "url": url,
            "path": upload_path,
            "fieldName": field_name,
            "headers": Value::Object(headers.clone()),
            "timeoutSeconds": 120
        }))?;

        let ok = resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        let status = resp.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
        let body = resp.get("body").and_then(|v| v.as_str()).unwrap_or("");
        if !ok {
            return Err(format!("上传 {name} 失败（HTTP {status}）：{}", &body[..body.len().min(200)]));
        }

        let extracted = extract_url_from_body(body, &path_spec)
            .ok_or_else(|| format!("上传成功但未能按路径「{path_spec}」解析 URL，原始响应：{}", &body[..body.len().min(200)]))?;

        out.push(UploadRecord {
            id: format!("{}-{idx}", inv.invocation_id),
            name,
            url: extracted,
            is_image: img,
        });
    }
    Ok(out)
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let override_url = inv.param_str("overrideUrl").unwrap_or("");
    let link_format = inv.param_str("linkFormat").unwrap_or("markdown");
    let compress_webp = inv.param_bool("compressWebp").unwrap_or(true);
    let uploaded = run_upload(inv, override_url, link_format, compress_webp, 85)?;

    let mut items = Vec::new();
    let mut formatted_lines = Vec::new();
    let first_url = uploaded.first().map(|r| r.url.clone());

    for rec in &uploaded {
        let line = format_link(link_format, &rec.name, &rec.url, rec.is_image);
        formatted_lines.push(line.clone());
        items.push(PluginResultItem { label: rec.name.clone(), value: line, copyable: true });
    }
    let copy_all = formatted_lines.join("\n");
    Ok(PluginResult {
        clipboard_text: Some(copy_all.clone()),
        notification: Some(format!("已上传 {} 个文件并复制链接到剪贴板", items.len())),
        result_view: Some(PluginResultViewSchema {
            title: "上传完成".into(),
            summary: Some("分享链接已自动复制到系统剪贴板。".into()),
            items,
            copy_all_text: Some(copy_all),
            open_url: first_url,
            open_url_label: Some("在浏览器打开链接".into()),
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_url_validates_surface_v2_and_uploads_with_qr() {
        let body = r#"{"ok":true,"data":{"url":"https://cdn.example.com/a.webp"}}"#;
        let url = extract_url_from_body(body, "data.url,url").unwrap();
        assert_eq!(url, "https://cdn.example.com/a.webp");
        assert_eq!(format_link("markdown", "shot.png", &url, true), "![shot.png](https://cdn.example.com/a.webp)");

        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "upload".into(),
            files: vec![PluginFile {
                path: "/in/0/shot.png".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/shot.png".into()),
                file_name: Some("shot.png".into()),
            }],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        };

        mock_host::with_mock(
            |op, req| match op {
                "storage.get" => match req["key"].as_str().unwrap_or("") {
                    "settings:uploadUrl" => Ok(json!({ "value": "https://img.test/upload" })),
                    "settings:urlJsonPath" => Ok(json!({ "value": "data.url,url" })),
                    _ => Ok(json!({ "value": "" })),
                },
                "secrets.get" => Ok(json!({ "value": "" })),
                "storage.set" => Ok(json!({ "ok": true })),
                "image.convert" => Ok(json!({ "outputPath": "/work/shot.webp" })),
                "http.uploadFile" => Ok(json!({ "ok": true, "status": 200, "body": r#"{"url":"https://i.test/a.webp"}"# })),
                "clipboard.writeText" => Ok(json!({ "ok": true })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
                let issues = validate_surface_v2(&s);
                assert!(issues.is_empty(), "issues: {issues:?}");

                let ev = PluginSurfaceV2EventRequest {
                    surface_version: 2,
                    invocation: inv.clone(),
                    surface_id: "quick-upload-v2".into(),
                    action_id: "start_upload".into(),
                    node_id: None,
                    event_type: None,
                    payload: None,
                    data_model: Some(BTreeMap::from([
                        ("overrideUrl".into(), json!("https://img.test/upload")),
                        ("linkFormat".into(), json!("markdown")),
                    ])),
                    form_values: None,
                };
                let upd = handle_surface_event(&ev).unwrap();
                let pd = upd.patch_data.unwrap();
                assert_eq!(pd["activeUrl"], json!("https://i.test/a.webp"));
                assert!(upd.patch_nodes.is_some());
            },
        );
    }
}
