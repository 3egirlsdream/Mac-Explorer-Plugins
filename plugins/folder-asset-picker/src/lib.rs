use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

export_plugin!(handle);

const PAGE_SIZE: usize = 24;
const FETCH_LIMIT: usize = 240;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PickerState {
    #[serde(default = "default_query")]
    query: String,
    #[serde(default)]
    all_results: Vec<String>,
    #[serde(default)]
    visible_count: usize,
    #[serde(default)]
    queue: Vec<String>,
    #[serde(default = "default_format")]
    export_format: String,
    #[serde(default = "default_tint")]
    tint_color: String,
    #[serde(default = "default_png_size")]
    png_size: i32,
}

fn default_query() -> String { "rocket".into() }
fn default_format() -> String { "svg".into() }
fn default_tint() -> String { "#111827".into() }
fn default_png_size() -> i32 { 256 }

impl Default for PickerState {
    fn default() -> Self {
        Self {
            query: default_query(),
            all_results: Vec::new(),
            visible_count: 0,
            queue: Vec::new(),
            export_format: default_format(),
            tint_color: default_tint(),
            png_size: default_png_size(),
        }
    }
}

fn load_state() -> PickerState {
    host::storage_get("picker_state_v2")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(state: &PickerState) {
    if let Ok(raw) = serde_json::to_string(state) {
        let _ = host::storage_set("picker_state_v2", &raw);
    }
}

pub fn url_encode_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn icon_svg_url(icon_id: &str) -> Option<(String, String, String)> {
    let (prefix, name) = icon_id.split_once(':')?;
    let url = format!("https://api.iconify.design/{prefix}/{name}.svg");
    Some((prefix.to_string(), name.to_string(), url))
}

pub fn build_search_url(query: &str) -> String {
    let q = if query.trim().is_empty() { "star" } else { query.trim() };
    format!(
        "https://api.iconify.design/search?query={}&limit={}",
        url_encode_query(q),
        FETCH_LIMIT
    )
}

pub fn safe_cache_key(icon_id: &str) -> String {
    icon_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

pub fn next_visible_count(current: usize, total: usize) -> usize {
    (current.saturating_add(PAGE_SIZE)).min(total)
}

fn fetch_iconify_all(query: &str) -> Result<Vec<String>, String> {
    let url = build_search_url(query);
    let resp = host::http_request(&json!({
        "url": url,
        "method": "GET",
        "headers": { "Accept": "application/json" },
        "timeoutSeconds": 20
    }))?;
    if !resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
        let st = resp.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
        return Err(format!("Iconify 搜索失败（HTTP {st}）"));
    }
    let body = resp.get("body").and_then(|v| v.as_str()).unwrap_or("{}");
    let v: Value = serde_json::from_str(body).map_err(|e| format!("解析 Iconify 响应失败：{e}"))?;
    let mut icons = Vec::new();
    if let Some(arr) = v.get("icons").and_then(|a| a.as_array()) {
        for x in arr {
            if let Some(s) = x.as_str() {
                if !icons.iter().any(|existing: &String| existing == s) {
                    icons.push(s.to_string());
                }
            }
        }
    }
    Ok(icons)
}

fn format_icon_items(state: &PickerState) -> Vec<Value> {
    let shown = state.visible_count.min(state.all_results.len());
    state
        .all_results
        .iter()
        .take(shown)
        .map(|id| {
            let in_q = state.queue.contains(id);
            let (prefix, name) = id.split_once(':').unwrap_or(("icon", id));
            let safe = safe_cache_key(id);
            let preview_url = format!("https://api.iconify.design/{prefix}/{name}.svg?width=64&height=64&color=%2364748B");
            json!({
                "id": id,
                "name": name,
                "prefix": prefix,
                "inQueue": in_q,
                "previewUrl": preview_url,
                "fallbackPath": format!("/data/ico_{safe}.png")
            })
        })
        .collect()
}

fn download_icons(inv: &PluginInvocation, icons: &[String], state: &PickerState) -> Result<PluginResult, String> {
    if icons.is_empty() {
        return Err("请先选择至少一个图标加入下载队列。".into());
    }
    let folder = inv.files.first().ok_or("未选中目标文件夹")?;
    let subdir = format!("{}_icons", folder.display_name());
    let mut outputs = Vec::new();

    for (idx, icon_id) in icons.iter().enumerate() {
        let Some((prefix, name, url)) = icon_svg_url(icon_id) else { continue; };
        let svg_out = format!("/work/icon_{idx}.svg");
        host::http_download_with_timeout(&url, &svg_out, None, Some(30))?;

        if state.export_format == "png" || state.export_format == "both" {
            let png_out = format!("/work/icon_{idx}.png");
            let size = state.png_size.clamp(32, 1024);
            let tint = normalize_argb(&state.tint_color);
            host::canvas_render_typed(&json!({
                "width": size, "height": size, "backgroundColor": "#00000000",
                "format": "png", "quality": 95, "output": png_out,
                "layers": [{ "type": "svg", "path": svg_out, "x": size / 10, "y": size / 10, "width": size * 8 / 10, "height": size * 8 / 10, "tintColor": tint }]
            }))?;
            outputs.push(PluginOutput {
                path: png_out,
                suggested_name: format!("{prefix}_{name}_{size}px.png"),
                source_path: Some(folder.path.clone()),
                subdirectory: Some(subdir.clone()),
            });
        }
        if state.export_format == "svg" || state.export_format == "both" {
            outputs.push(PluginOutput {
                path: svg_out,
                suggested_name: format!("{prefix}_{name}.svg"),
                source_path: Some(folder.path.clone()),
                subdirectory: Some(subdir.clone()),
            });
        }
    }

    Ok(PluginResult {
        notification: Some(format!("已下载 {} 个开源图标文件到「{subdir}」", outputs.len())),
        outputs,
        ..Default::default()
    })
}

fn normalize_argb(hex: &str) -> String {
    let trimmed = hex.trim();
    if trimmed.starts_with('#') && trimmed.len() == 7 {
        format!("#FF{}", &trimmed[1..])
    } else if trimmed.starts_with('#') && trimmed.len() == 9 {
        trimmed.to_string()
    } else {
        "#FF111827".into()
    }
}

fn build_picker_surface(inv: &PluginInvocation, state: &PickerState, status: Option<String>) -> PluginSurfaceV2Schema {
    let folder_name = inv.files.first().map(|f| f.display_name()).unwrap_or_default();
    let total = state.all_results.len();
    let shown = state.visible_count.min(total);
    let has_more = shown < total;

    let mut dm = BTreeMap::new();
    dm.insert("query".into(), json!(state.query));
    dm.insert("iconItems".into(), json!(format_icon_items(state)));
    dm.insert("queue".into(), json!(state.queue));
    dm.insert("queueCount".into(), json!(state.queue.len()));
    dm.insert("hasMore".into(), json!(has_more));
    dm.insert("exportFormat".into(), json!(state.export_format));
    dm.insert("tintColor".into(), json!(state.tint_color));
    dm.insert("pngSize".into(), json!(state.png_size));
    dm.insert("isBusy".into(), json!(false));
    dm.insert(
        "statusText".into(),
        json!(status.unwrap_or_else(|| format!("关键词「{}」已显示 {shown}/{total} 个开源图标", state.query))),
    );

    let icon_card = ui_v2::card(
        "8",
        vec![ui_v2::flex_col(
            6.0,
            vec![
                ui_v2::image_url("contain", PluginUiV2Binding::path("$item.previewUrl"))
                    .height(52.0)
                    .adaptive_thumbnail(true)
                    .bind("fallbackPath", PluginUiV2Binding::path("$item.fallbackPath")),
                ui_v2::text("")
                    .font_weight("semibold")
                    .bind("text", PluginUiV2Binding::path("$item.name")),
                ui_v2::flex_row(
                    4.0,
                    vec![
                        ui_v2::badge("", "neutral")
                            .shrink(0.0)
                            .bind("text", PluginUiV2Binding::expr("concat('#', string($index + 1), '/', string($count))")),
                        ui_v2::badge_chip("", None)
                            .shrink(0.0)
                            .bind("text", PluginUiV2Binding::path("$parent.exportFormat")),
                    ],
                ),
                ui_v2::flex_row(
                    6.0,
                    vec![
                        ui_v2::button("加入队列", "secondary", "toggle_queue")
                            .grow(1.0)
                            .bind("label", PluginUiV2Binding::expr("$item.inQueue ? '已加入' : '加入队列'")),
                        ui_v2::button("下载", "primary", "quick_download")
                            .shrink(0.0)
                            .enabled(PluginUiV2Binding::path("isBusy").not()),
                    ],
                ),
            ],
        )],
    )
    .radius(8.0)
    .bg("SurfaceMutedBrush");

    let top_bar = ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::search_input("搜索 Iconify（如 folder, camera, spark）", "query")
                .id("iconify_search")
                .debounce_ms(260)
                .grow(1.0)
                .on("change", "search"),
            ui_v2::segmented(
                vec![
                    ui_option("svg", "SVG"),
                    ui_option("png", "PNG"),
                    ui_option("both", "双格式"),
                ],
                "exportFormat",
            )
            .shrink(0.0),
            ui_v2::color_picker("tintColor", true).shrink(0.0),
            ui_v2::number_input(32.0, 1024.0, 32.0, "pngSize")
                .suffix("px")
                .width(96.0)
                .shrink(0.0),
            ui_v2::button("批量下载", "primary", "download_queue")
                .shrink(0.0)
                .bind("label", PluginUiV2Binding::expr("isBusy ? '下载中…' : concat('批量下载 (', string(queueCount), ')')"))
                .enabled(PluginUiV2Binding::all(vec![
                    PluginUiV2Binding::path("isBusy").not(),
                    PluginUiV2Binding::gt("queueCount", 0.0),
                ]))
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在批量下载图标…")),
                    ],
                ),
        ],
    );

    let drop_bar = ui_v2::drop_zone(
        "也可拖入本地 .svg 文件，按当前着色与尺寸转换导出",
        &[".svg"],
        "drop_local_svg",
    )
    .height(48.0);

    let grid = ui_v2::repeat("iconItems", "responsive_grid", icon_card)
        .key_field("id")
        .min_item_width(172.0)
        .gap(10.0)
        .scrollable(true)
        .empty_text("暂无匹配图标，试试输入 star / folder / heart")
        .grow(1.0);

    let load_more_bar = ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::text_variant("", "caption")
                .grow(1.0)
                .bind("text", PluginUiV2Binding::path("statusText")),
            ui_v2::button("加载更多", "secondary", "load_more")
                .visible(PluginUiV2Binding::path("hasMore")),
        ],
    );

    PluginSurfaceV2Schema::new("asset-picker-v2", "免费开源图标与素材下载器（Iconify）")
        .subtitle(format!("目标目录：{folder_name} · 远程 imageUrl 直连预览"))
        .icon("apps")
        .presentation("dialog")
        .size(1020, 700)
        .min_size(740, 500)
        .resizable(true)
        .content_padding("14")
        .data_map(dm)
        .send_data_keys(&["query", "exportFormat", "tintColor", "pngSize", "isBusy"])
        .root(ui_v2::flex_col(10.0, vec![top_bar, drop_bar, grid, load_more_bar]))
}

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "prepare" => {
            let inv: PluginInvocation = serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let mut state = load_state();
            let mut status = None;
            if state.all_results.is_empty() || state.visible_count == 0 {
                match fetch_iconify_all(&state.query) {
                    Ok(icons) => {
                        state.visible_count = next_visible_count(0, icons.len());
                        state.all_results = icons;
                        save_state(&state);
                    }
                    Err(e) => status = Some(format!("初始搜索失败：{e}")),
                }
            }
            let prep = PluginPreparation::with_surface_v2(build_picker_surface(&inv, &state, status));
            serde_json::to_vec(&prep).map_err(|e| e.to_string())
        }
        "surface_event" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| format!("Invalid v2 event: {e}"))?;
            serde_json::to_vec(&handle_surface_event_safe(&req)).map_err(|e| e.to_string())
        }
        "execute" => {
            let inv: PluginInvocation = serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let state = load_state();
            let list = if state.queue.is_empty() {
                state.all_results.iter().take(1).cloned().collect()
            } else {
                state.queue.clone()
            };
            let res = download_icons(&inv, &list, &state)?;
            serde_json::to_vec(&res).map_err(|e| e.to_string())
        }
        _ => Err(format!("不支持的动作：{action}")),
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
    let mut state = load_state();
    if let Some(f) = req.data_str("exportFormat") { state.export_format = f.to_string(); }
    if let Some(c) = req.data_str("tintColor") { state.tint_color = c.to_string(); }
    if let Some(sz) = req.data_f64("pngSize") { state.png_size = sz.round().clamp(32.0, 1024.0) as i32; }

    match req.action_id.as_str() {
        "search" => {
            state.query = req.payload_str("value").or_else(|| req.data_str("query")).unwrap_or("").to_string();
            let icons = fetch_iconify_all(&state.query)?;
            state.visible_count = next_visible_count(0, icons.len());
            state.all_results = icons;
            save_state(&state);
            let shown = state.visible_count.min(state.all_results.len());
            let total = state.all_results.len();
            Ok(SurfaceV2Patch::new()
                .set("iconItems", json!(format_icon_items(&state)))
                .set("hasMore", json!(shown < total))
                .set("statusText", json!(format!("关键词「{}」已显示 {shown}/{total} 个开源图标", state.query)))
                .build())
        }
        "load_more" => {
            state.visible_count = next_visible_count(state.visible_count, state.all_results.len());
            save_state(&state);
            let shown = state.visible_count.min(state.all_results.len());
            let total = state.all_results.len();
            Ok(SurfaceV2Patch::new()
                .set("iconItems", json!(format_icon_items(&state)))
                .set("hasMore", json!(shown < total))
                .set("statusText", json!(format!("已显示 {shown}/{total} 个开源图标")))
                .build())
        }
        "toggle_queue" => {
            if let Some(id) = req.payload_str("itemId").or_else(|| req.payload_str("id")) {
                if state.queue.iter().any(|x| x == id) {
                    state.queue.retain(|x| x != id);
                } else {
                    state.queue.push(id.to_string());
                }
                save_state(&state);
            }
            Ok(SurfaceV2Patch::new()
                .set("iconItems", json!(format_icon_items(&state)))
                .set("queue", json!(state.queue))
                .set("queueCount", json!(state.queue.len()))
                .build())
        }
        "drop_local_svg" => {
            let folder = req.invocation.files.first().ok_or("未选中目标文件夹")?;
            let subdir = format!("{}_icons", folder.display_name());
            let size = state.png_size.clamp(32, 1024);
            let tint = normalize_argb(&state.tint_color);
            let mut outputs = Vec::new();
            let mut names = Vec::new();
            if let Some(files) = req.payload_array("files") {
                for (idx, f) in files.iter().enumerate() {
                    if f.get("isDirectory").and_then(|v| v.as_bool()).unwrap_or(false) {
                        continue;
                    }
                    let Some(path) = f.get("path").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    let name = f.get("name").and_then(|v| v.as_str()).unwrap_or(path);
                    if !name.to_lowercase().ends_with(".svg") {
                        continue;
                    }
                    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
                    let png_out = format!("/work/dropped_svg_{idx}.png");
                    host::canvas_render_typed(&json!({
                        "width": size, "height": size, "backgroundColor": "#00000000",
                        "format": "png", "quality": 95, "output": png_out,
                        "layers": [{ "type": "svg", "path": path, "x": size / 10, "y": size / 10, "width": size * 8 / 10, "height": size * 8 / 10, "tintColor": tint }]
                    }))?;
                    outputs.push(PluginOutput {
                        path: png_out,
                        suggested_name: format!("{stem}_{size}px.png"),
                        source_path: Some(folder.path.clone()),
                        subdirectory: Some(subdir.clone()),
                    });
                    names.push(name.to_string());
                }
            }
            if outputs.is_empty() {
                return Ok(SurfaceV2Patch::new()
                    .toast("未检测到拖入的 .svg 文件", "error")
                    .build());
            }
            let count = outputs.len();
            let msg = format!("已将 {count} 个本地 SVG（{}）着色导出为 {size}px PNG", names.join("、"));
            Ok(SurfaceV2Patch::new()
                .set("statusText", json!(msg.clone()))
                .toast(msg, "success")
                .result(PluginResult { outputs, ..Default::default() }, false)
                .build())
        }
        "quick_download" => {
            let id = req.payload_str("itemId").or_else(|| req.payload_str("id")).ok_or("缺少图标 ID")?;
            let res = download_icons(&req.invocation, &[id.to_string()], &state)?;
            save_state(&state);
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .result(res, true)
                .build())
        }
        "download_queue" => {
            let queue = state.queue.clone();
            let res = download_icons(&req.invocation, &queue, &state)?;
            state.queue.clear();
            save_state(&state);
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("queue", json!([]))
                .set("queueCount", json!(0))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_query_and_builds_iconify_svg_url() {
        assert_eq!(url_encode_query("cloud upload"), "cloud%20upload");
        let (p, n, u) = icon_svg_url("lucide:rocket").unwrap();
        assert_eq!(p, "lucide");
        assert_eq!(n, "rocket");
        assert_eq!(u, "https://api.iconify.design/lucide/rocket.svg");
        assert!(build_search_url("rocket").contains("limit=240"));
        assert!(!build_search_url("rocket").contains("start="));
        assert_eq!(safe_cache_key("material-symbols:rocket/24"), "material-symbols_rocket_24");
        assert_eq!(next_visible_count(0, 128), 24);
        assert_eq!(next_visible_count(120, 128), 128);
    }

    #[test]
    fn picker_surface_v2_uses_image_url_responsive_grid_repeat_and_drop_zone() {
        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "pick-assets".into(),
            files: vec![PluginFile {
                path: "/in/0".into(),
                source: "local".into(),
                is_directory: true,
                virtual_path: Some("/in/0".into()),
                file_name: Some("assets".into()),
            }],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        };
        let state = PickerState {
            all_results: vec!["lucide:rocket".into()],
            visible_count: 1,
            ..Default::default()
        };
        let s = build_picker_surface(&inv, &state, None);
        assert!(validate_surface_v2(&s).is_empty(), "issues: {:?}", validate_surface_v2(&s));
        assert_eq!(s.a2_ui_version, 2);
        let tree_json = serde_json::to_string(&s.root).unwrap();
        assert!(tree_json.contains("responsive_grid"));
        assert!(tree_json.contains("imageUrl"));
        assert!(tree_json.contains("fallbackPath"));
        assert!(tree_json.contains("drop_zone"));
        assert!(tree_json.contains("$parent.exportFormat"));
        assert!(tree_json.contains("color_picker"));

        let drop_upd = mock_host::with_mock(
            |op, _| match op {
                "storage.get" => Ok(json!({ "value": null })),
                "canvas.render" => Ok(json!({ "width": 256, "height": 256, "bytes": 1024 })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                handle_surface_event_safe(&PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: inv,
                    surface_id: "asset-picker-v2".into(),
                    action_id: "drop_local_svg".into(),
                    node_id: None,
                    event_type: Some("drop".into()),
                    payload: Some(BTreeMap::from([(
                        "files".into(),
                        json!([
                            { "path": "/Users/demo/logo.svg", "name": "logo.svg", "isDirectory": false, "size": 512 }
                        ]),
                    )])),
                    data_model: None,
                    form_values: None,
                })
            },
        );
        let res = drop_upd.result.expect("drop outputs");
        assert_eq!(res.outputs.len(), 1);
        assert_eq!(res.outputs[0].suggested_name, "logo_256px.png");
    }
}
