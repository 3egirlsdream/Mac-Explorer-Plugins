use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

export_plugin!(handle);

const PAGE_SIZE: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PickerState {
    query: String,
    start: usize,
    has_more: bool,
    results: Vec<String>,
    queue: Vec<String>,
    export_format: String,
    tint_color: String,
    png_size: i32,
}

impl Default for PickerState {
    fn default() -> Self {
        Self {
            query: "rocket".into(),
            start: 0,
            has_more: false,
            results: Vec::new(),
            queue: Vec::new(),
            export_format: "svg".into(),
            tint_color: "#111827".into(),
            png_size: 256,
        }
    }
}

fn load_state() -> PickerState {
    host::storage_get("picker_state")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(state: &PickerState) {
    if let Ok(raw) = serde_json::to_string(state) {
        let _ = host::storage_set("picker_state", &raw);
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

fn fetch_iconify_page(query: &str, start: usize) -> Result<(Vec<String>, bool), String> {
    let q = if query.trim().is_empty() { "star" } else { query.trim() };
    let url = format!(
        "https://api.iconify.design/search?query={}&limit={}&start={}",
        url_encode_query(q),
        PAGE_SIZE,
        start
    );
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
    let icons: Vec<String> = v
        .get("icons")
        .and_then(|a| a.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let has_more = icons.len() >= PAGE_SIZE;
    Ok((icons, has_more))
}

fn cache_icon_preview(icon_id: &str) -> Option<String> {
    let safe = icon_id.replace(':', "_");
    let png_path = format!("/data/ico_{safe}.png");
    if host::fs_stat(&png_path).map(|s| s.exists).unwrap_or(false) {
        return Some(png_path);
    }
    let (_, _, url) = icon_svg_url(icon_id)?;
    let svg_path = format!("/data/ico_{safe}.svg");
    if !host::fs_stat(&svg_path).map(|s| s.exists).unwrap_or(false) {
        host::http_download(&url, &svg_path, None).ok()?;
    }
    host::canvas_render(&json!({
        "width": 128,
        "height": 128,
        "backgroundColor": "#FFF8FAFC",
        "format": "png",
        "quality": 90,
        "output": png_path,
        "layers": [
            { "type": "rect", "x": 4, "y": 4, "width": 120, "height": 120, "cornerRadius": 20, "color": "#FFFFFFFF", "strokeColor": "#FFE2E8F0", "strokeWidth": 2 },
            { "type": "svg", "path": svg_path, "x": 24, "y": 24, "width": 80, "height": 80, "tintColor": "#FF0F172A" }
        ]
    }))
    .ok()?;
    Some(png_path)
}

fn download_icons(inv: &PluginInvocation, icons: &[String], state: &PickerState) -> Result<PluginResult, String> {
    if icons.is_empty() {
        return Err("请先从左侧选择至少一个图标加入队列。".into());
    }
    let folder = inv.files.first().ok_or("未选中目标文件夹")?;
    let subdir = format!("{}_icons", folder.display_name());
    let mut outputs = Vec::new();

    for (idx, icon_id) in icons.iter().enumerate() {
        let Some((prefix, name, url)) = icon_svg_url(icon_id) else { continue; };
        let svg_out = format!("/work/icon_{idx}.svg");
        host::http_download(&url, &svg_out, None)?;

        if state.export_format == "png" || state.export_format == "both" {
            let png_out = format!("/work/icon_{idx}.png");
            let size = state.png_size.clamp(32, 1024);
            let tint = if state.tint_color.starts_with('#') && state.tint_color.len() == 7 {
                format!("#FF{}", &state.tint_color[1..])
            } else {
                "#FF111827".into()
            };
            host::canvas_render(&json!({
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

fn build_panel(inv: &PluginInvocation, state: &PickerState, modal: Option<PluginFormSchema>, status: Option<String>) -> PluginPanelSchema {
    let folder_name = inv.files.first().map(|f| f.display_name()).unwrap_or_default();

    let left_items: Vec<PluginPanelCard> = state
        .results
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let in_q = state.queue.contains(id);
            let (prefix, name) = id.split_once(':').unwrap_or(("icon", id));
            let mut payload = BTreeMap::new();
            payload.insert("iconId".into(), json!(id));
            PluginPanelCard {
                id: id.clone(),
                title: name.to_string(),
                subtitle: Some(format!("图标集：{prefix}")),
                badge: Some(if in_q { "已加入".into() } else { prefix.into() }),
                image_path: if i < 12 { cache_icon_preview(id) } else { None },
                primary_action: Some(PluginUiAction {
                    id: "add_queue".into(),
                    label: if in_q { "已在队列".into() } else { "加入队列".into() },
                    style: if in_q { "secondary".into() } else { "primary".into() },
                    enabled: !in_q,
                    payload: Some(payload.clone()),
                }),
                secondary_action: Some(PluginUiAction {
                    id: "quick_download".into(),
                    label: "立即下载".into(),
                    style: "secondary".into(),
                    enabled: true,
                    payload: Some(payload),
                }),
            }
        })
        .collect();

    let footer_action = if state.has_more {
        Some(PluginUiAction {
            id: "load_more".into(),
            label: format!("加载更多（已加载 {} 项）", state.results.len()),
            style: "secondary".into(),
            enabled: true,
            payload: None,
        })
    } else {
        None
    };

    let right_items: Vec<PluginPanelCard> = state
        .queue
        .iter()
        .map(|id| {
            let mut payload = BTreeMap::new();
            payload.insert("iconId".into(), json!(id));
            PluginPanelCard {
                id: format!("q_{id}"),
                title: id.clone(),
                subtitle: Some(format!("导出格式：{}", state.export_format.to_uppercase())),
                badge: Some("待下载".into()),
                image_path: cache_icon_preview(id),
                primary_action: Some(PluginUiAction {
                    id: "remove_queue".into(),
                    label: "移出".into(),
                    style: "secondary".into(),
                    enabled: true,
                    payload: Some(payload),
                }),
                secondary_action: None,
            }
        })
        .collect();

    PluginPanelSchema {
        title: "免费开源图标与素材下载器（Iconify）".into(),
        subtitle: Some(format!("目标目录：{folder_name} · 导出：{}", state.export_format.to_uppercase())),
        width: 940,
        height: 640,
        header_actions: vec![
            PluginUiAction { id: "open_options".into(), label: "导出设置…".into(), style: "secondary".into(), enabled: true, payload: None },
            PluginUiAction {
                id: "download_queue".into(),
                label: format!("批量下载（{}）", state.queue.len()),
                style: "primary".into(),
                enabled: !state.queue.is_empty(),
                payload: None,
            },
        ],
        left_pane: Some(PluginPanelPane {
            title: format!("Iconify 图标搜索（已加载 {} 项）", state.results.len()),
            search_placeholder: Some("输入英文关键词搜索（如 folder, camera, spark, cloud）".into()),
            search_query: Some(state.query.clone()),
            search_action_id: Some("search".into()),
            empty_text: Some("暂无匹配图标，试试输入 star / folder / heart".into()),
            items: left_items,
            footer_action,
        }),
        right_pane: Some(PluginPanelPane {
            title: format!("待下载队列（{}）", state.queue.len()),
            empty_text: Some("从左侧点击「加入队列」即可批量下载，或直接点「立即下载」保存单个图标。".into()),
            items: right_items,
            ..Default::default()
        }),
        status_text: status.or_else(|| Some(format!("关键词「{}」已加载 {} 个开源图标", state.query, state.results.len()))),
        footer_hint: Some("数据来自公开免 Key 的 Iconify API，滚动左侧到底部可自动加载下一页。".into()),
        completed: false,
        result: None,
        form_modal: modal.clone(),
        form_modal_submit_action_id: modal.map(|_| "save_options".into()),
    }
}

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "prepare" => {
            let inv: PluginInvocation = serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let mut state = load_state();
            let mut status = None;
            if state.results.is_empty() {
                match fetch_iconify_page(&state.query, 0) {
                    Ok((icons, has_more)) => {
                        state.results = icons;
                        state.has_more = has_more;
                        state.start = state.results.len();
                        save_state(&state);
                    }
                    Err(e) => status = Some(format!("初始搜索失败：{e}")),
                }
            }
            let panel = build_panel(&inv, &state, None, status);
            serde_json::to_vec(&PluginPreparation { panel: Some(panel), ..Default::default() })
                .map_err(|e| e.to_string())
        }
        "ui_action" => {
            let req: PluginPanelActionRequest = serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let mut state = load_state();
            let panel = match req.action_id.as_str() {
                "search" => {
                    state.query = req.search_query.clone().unwrap_or_default();
                    state.start = 0;
                    let status = match fetch_iconify_page(&state.query, 0) {
                        Ok((icons, has_more)) => {
                            state.results = icons;
                            state.has_more = has_more;
                            state.start = state.results.len();
                            None
                        }
                        Err(e) => Some(e),
                    };
                    save_state(&state);
                    build_panel(&req.invocation, &state, None, status)
                }
                "load_more" => {
                    let status = match fetch_iconify_page(&state.query, state.start) {
                        Ok((more, has_more)) => {
                            state.has_more = has_more;
                            for ic in more {
                                if !state.results.contains(&ic) {
                                    state.results.push(ic);
                                }
                            }
                            state.start = state.results.len();
                            None
                        }
                        Err(e) => Some(e),
                    };
                    save_state(&state);
                    build_panel(&req.invocation, &state, None, status)
                }
                "add_queue" => {
                    if let Some(id) = req.payload_str("iconId") {
                        if !state.queue.iter().any(|x| x == id) {
                            state.queue.push(id.to_string());
                        }
                        save_state(&state);
                    }
                    build_panel(&req.invocation, &state, None, None)
                }
                "remove_queue" => {
                    if let Some(id) = req.payload_str("iconId") {
                        state.queue.retain(|x| x != id);
                        save_state(&state);
                    }
                    build_panel(&req.invocation, &state, None, None)
                }
                "open_options" => {
                    let modal = PluginFormSchema {
                        title: "图标导出格式设置".into(),
                        submit_label: Some("保存".into()),
                        fields: vec![
                            PluginFormField {
                                id: "exportFormat".into(),
                                field_type: "segmented".into(),
                                label: "下载格式".into(),
                                default: Some(json!(state.export_format)),
                                options: Some(vec![
                                    PluginSelectOption { value: "svg".into(), label: "SVG".into(), description: None },
                                    PluginSelectOption { value: "png".into(), label: "PNG".into(), description: None },
                                    PluginSelectOption { value: "both".into(), label: "SVG + PNG".into(), description: None },
                                ]),
                                ..Default::default()
                            },
                            PluginFormField { id: "tintColor".into(), field_type: "text".into(), label: "PNG 着色十六进制".into(), default: Some(json!(state.tint_color)), ..Default::default() },
                            PluginFormField { id: "pngSize".into(), field_type: "number".into(), label: "PNG 边长".into(), default: Some(json!(state.png_size)), min: Some(32.0), max: Some(1024.0), step: Some(32.0), suffix: Some("px".into()), ..Default::default() },
                        ],
                        ..Default::default()
                    };
                    build_panel(&req.invocation, &state, Some(modal), None)
                }
                "save_options" => {
                    if let Some(f) = req.form_str("exportFormat") { state.export_format = f.to_string(); }
                    if let Some(c) = req.form_str("tintColor") { state.tint_color = c.to_string(); }
                    if let Some(sz) = req.form_values.as_ref().and_then(|m| m.get("pngSize")).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))) {
                        state.png_size = sz.clamp(32, 1024) as i32;
                    }
                    save_state(&state);
                    build_panel(&req.invocation, &state, None, Some("导出配置已保存".into()))
                }
                "quick_download" => {
                    let id = req.payload_str("iconId").ok_or("缺少图标 ID")?;
                    let res = download_icons(&req.invocation, &[id.to_string()], &state)?;
                    PluginPanelSchema { title: "免费图标下载器".into(), completed: true, result: Some(res), ..Default::default() }
                }
                "download_queue" => {
                    let queue = state.queue.clone();
                    let res = download_icons(&req.invocation, &queue, &state)?;
                    state.queue.clear();
                    save_state(&state);
                    PluginPanelSchema { title: "免费图标下载器".into(), completed: true, result: Some(res), ..Default::default() }
                }
                _ => build_panel(&req.invocation, &state, None, None),
            };
            serde_json::to_vec(&panel).map_err(|e| e.to_string())
        }
        "execute" => {
            let inv: PluginInvocation = serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let state = load_state();
            let list = if state.queue.is_empty() {
                state.results.iter().take(1).cloned().collect()
            } else {
                state.queue.clone()
            };
            let res = download_icons(&inv, &list, &state)?;
            serde_json::to_vec(&res).map_err(|e| e.to_string())
        }
        _ => Err(format!("不支持的动作：{action}")),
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
    }
}
