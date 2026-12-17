use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

export_plugin!(handle);

#[derive(Clone)]
pub struct CoverTemplate {
    pub id: &'static str,
    pub name: &'static str,
    pub badge: &'static str,
    pub desc: &'static str,
    pub width: i32,
    pub height: i32,
    pub accent: &'static str,
    pub overlay_top: &'static str,
    pub overlay_bottom: &'static str,
    pub title_color: &'static str,
    pub style: &'static str,
}

pub const TEMPLATES: &[CoverTemplate] = &[
    CoverTemplate {
        id: "bilibili_16x9", name: "B 站 / YouTube 冲击封面", badge: "16:9", desc: "1920×1080 · 底部深色渐变 + 高亮标签",
        width: 1920, height: 1080, accent: "#FFF43F5E", overlay_top: "#10000000", overlay_bottom: "#D909090B",
        title_color: "#FFFFFFFF", style: "bottom_bold",
    },
    CoverTemplate {
        id: "wechat_235", name: "公众号头条首图", badge: "2.35:1", desc: "1410×600 · 左侧文字排布 + 右侧留影",
        width: 1410, height: 600, accent: "#FF10B981", overlay_top: "#CC0F172A", overlay_bottom: "#260F172A",
        title_color: "#FFFFFFFF", style: "left_editorial",
    },
    CoverTemplate {
        id: "xhs_3x4", name: "小红书 3:4 杂志封面", badge: "3:4", desc: "1200×1600 · 顶部白底杂志眉题 + 圆角主图",
        width: 1200, height: 1600, accent: "#FFEC4899", overlay_top: "#FFFDF2F8", overlay_bottom: "#FFFFFFFF",
        title_color: "#FF0F172A", style: "magazine_frame",
    },
    CoverTemplate {
        id: "podcast_1x1", name: "播客 / 专辑方图", badge: "1:1", desc: "1200×1200 · 居中大标题 + 顶部微角标",
        width: 1200, height: 1200, accent: "#FF8B5CF6", overlay_top: "#44000000", overlay_bottom: "#CC1E1B4B",
        title_color: "#FFFFFFFF", style: "center_poster",
    },
    CoverTemplate {
        id: "cinema_dark", name: "电影宽银幕黑金封面", badge: "21:9", desc: "1680×720 · 上下黑边 + 金色衬线风标题",
        width: 1680, height: 720, accent: "#FFF59E0B", overlay_top: "#33000000", overlay_bottom: "#CC000000",
        title_color: "#FFFEF3C7", style: "cinema",
    },
    CoverTemplate {
        id: "minimal_card", name: "极简卡片大字报", badge: "4:3", desc: "1440×1080 · 浅灰留白卡片 + 居中圆角照片",
        width: 1440, height: 1080, accent: "#FF0EA5E9", overlay_top: "#FFF8FAFC", overlay_bottom: "#FFE2E8F0",
        title_color: "#FF0F172A", style: "magazine_frame",
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StudioState {
    selected_id: String,
    query: String,
    headline: String,
    subtitle: String,
    badge_text: String,
    format: String,
}

impl Default for StudioState {
    fn default() -> Self {
        Self {
            selected_id: "bilibili_16x9".into(),
            query: String::new(),
            headline: "效率翻倍的 Mac 宝藏工具".into(),
            subtitle: "无需 PS · 右键一键生成专业封面".into(),
            badge_text: "干货推荐".into(),
            format: "jpg".into(),
        }
    }
}

fn load_state() -> StudioState {
    host::storage_get("studio_state")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(state: &StudioState) {
    if let Ok(raw) = serde_json::to_string(state) {
        let _ = host::storage_set("studio_state", &raw);
    }
}

fn find_template(id: &str) -> &'static CoverTemplate {
    TEMPLATES.iter().find(|t| t.id == id).unwrap_or(&TEMPLATES[0])
}

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "prepare" => {
            let inv: PluginInvocation = serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let state = load_state();
            ensure_template_thumbs();
            let panel = build_panel(&inv, &state, None, None);
            serde_json::to_vec(&PluginPreparation { panel: Some(panel), ..Default::default() })
                .map_err(|e| e.to_string())
        }
        "ui_action" => {
            let req: PluginPanelActionRequest = serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let panel = handle_ui_action(&req)?;
            serde_json::to_vec(&panel).map_err(|e| e.to_string())
        }
        "execute" => {
            let inv: PluginInvocation = serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let state = load_state();
            let res = render_final_cover(&inv, &state)?;
            serde_json::to_vec(&res).map_err(|e| e.to_string())
        }
        _ => Err(format!("不支持的动作：{action}")),
    }
}

fn ensure_template_thumbs() {
    for t in TEMPLATES {
        let thumb_path = format!("/data/thumb_{}.png", t.id);
        let exists = host::fs_stat(&thumb_path).map(|s| s.exists).unwrap_or(false);
        if exists {
            continue;
        }
        let _ = host::canvas_render(&json!({
            "width": 320,
            "height": 180,
            "backgroundColor": t.accent,
            "format": "png",
            "quality": 90,
            "output": thumb_path,
            "layers": [
                { "type": "gradient", "x": 0, "y": 0, "width": 320, "height": 180, "startColor": t.accent, "endColor": "#FF0F172A", "direction": "vertical" },
                { "type": "rect", "x": 18, "y": 18, "width": 84, "height": 26, "cornerRadius": 13, "color": "#44FFFFFF" },
                { "type": "text", "text": t.badge, "x": 60, "y": 23, "align": "center", "fontSize": 13, "fontWeight": "bold", "color": "#FFFFFFFF" },
                { "type": "text", "text": t.name, "x": 18, "y": 116, "fontSize": 18, "fontWeight": "bold", "color": "#FFFFFFFF", "maxWidth": 284 },
                { "type": "text", "text": format!("{}×{}", t.width, t.height), "x": 18, "y": 146, "fontSize": 13, "color": "#CCFFFFFF" }
            ]
        }));
    }
}

pub fn build_cover_canvas(tpl: &CoverTemplate, photo_path: &str, headline: &str, subtitle: &str, badge: &str, format: &str, out_path: &str) -> Value {
    let w = tpl.width;
    let h = tpl.height;
    let mut layers = Vec::new();

    if tpl.style == "magazine_frame" {
        layers.push(json!({ "type": "gradient", "x": 0, "y": 0, "width": w, "height": h, "startColor": tpl.overlay_top, "endColor": tpl.overlay_bottom, "direction": "vertical" }));
        let top_h = (h as f64 * 0.24) as i32;
        if !badge.trim().is_empty() {
            layers.push(json!({ "type": "rect", "x": 64, "y": 54, "width": 170, "height": 42, "cornerRadius": 21, "color": tpl.accent }));
            layers.push(json!({ "type": "text", "text": badge, "x": 149, "y": 63, "align": "center", "fontSize": 22, "fontWeight": "bold", "color": "#FFFFFFFF" }));
        }
        layers.push(json!({ "type": "text", "text": headline, "x": 64, "y": 118, "fontSize": 58, "fontWeight": "bold", "color": tpl.title_color, "maxWidth": w - 128 }));
        layers.push(json!({ "type": "text", "text": subtitle, "x": 64, "y": 196, "fontSize": 28, "color": "#FF64748B", "maxWidth": w - 128 }));
        layers.push(json!({
            "type": "image", "path": photo_path, "x": 64, "y": top_h, "width": w - 128, "height": h - top_h - 64,
            "fit": "cover", "cornerRadius": 28,
            "shadow": { "dx": 0, "dy": 16, "blur": 32, "color": "#33000000", "only": false }
        }));
    } else if tpl.style == "left_editorial" {
        layers.push(json!({ "type": "image", "path": photo_path, "x": 0, "y": 0, "width": w, "height": h, "fit": "cover" }));
        layers.push(json!({ "type": "gradient", "x": 0, "y": 0, "width": w, "height": h, "startColor": tpl.overlay_top, "endColor": tpl.overlay_bottom, "direction": "horizontal" }));
        if !badge.trim().is_empty() {
            layers.push(json!({ "type": "rect", "x": 72, "y": 130, "width": 168, "height": 42, "cornerRadius": 21, "color": tpl.accent }));
            layers.push(json!({ "type": "text", "text": badge, "x": 156, "y": 139, "align": "center", "fontSize": 22, "fontWeight": "bold", "color": "#FFFFFFFF" }));
        }
        layers.push(json!({ "type": "text", "text": headline, "x": 72, "y": 200, "fontSize": 64, "fontWeight": "bold", "color": tpl.title_color, "maxWidth": (w as f64 * 0.65) as i32 }));
        layers.push(json!({ "type": "text", "text": subtitle, "x": 72, "y": 296, "fontSize": 30, "color": "#E6FFFFFF", "maxWidth": (w as f64 * 0.65) as i32 }));
    } else if tpl.style == "cinema" {
        layers.push(json!({ "type": "image", "path": photo_path, "x": 0, "y": 0, "width": w, "height": h, "fit": "cover" }));
        layers.push(json!({ "type": "gradient", "x": 0, "y": 0, "width": w, "height": h, "startColor": tpl.overlay_top, "endColor": tpl.overlay_bottom, "direction": "vertical" }));
        layers.push(json!({ "type": "rect", "x": 0, "y": 0, "width": w, "height": 68, "color": "#FF000000" }));
        layers.push(json!({ "type": "rect", "x": 0, "y": h - 68, "width": w, "height": 68, "color": "#FF000000" }));
        layers.push(json!({ "type": "text", "text": headline, "x": w / 2, "y": h / 2 - 44, "align": "center", "fontSize": 72, "fontWeight": "bold", "color": tpl.title_color, "letterSpacing": 4.0, "maxWidth": w - 160 }));
        layers.push(json!({ "type": "text", "text": subtitle, "x": w / 2, "y": h / 2 + 46, "align": "center", "fontSize": 28, "color": "#CCFEF3C7", "maxWidth": w - 200 }));
    } else {
        // bottom_bold / center_poster
        layers.push(json!({ "type": "image", "path": photo_path, "x": 0, "y": 0, "width": w, "height": h, "fit": "cover" }));
        layers.push(json!({ "type": "gradient", "x": 0, "y": 0, "width": w, "height": h, "startColor": tpl.overlay_top, "endColor": tpl.overlay_bottom, "direction": "vertical" }));
        if !badge.trim().is_empty() {
            layers.push(json!({ "type": "rect", "x": 76, "y": 64, "width": 190, "height": 48, "cornerRadius": 24, "color": tpl.accent }));
            layers.push(json!({ "type": "text", "text": badge, "x": 171, "y": 74, "align": "center", "fontSize": 24, "fontWeight": "bold", "color": "#FFFFFFFF" }));
        }
        let title_y = if tpl.style == "center_poster" { h / 2 - 40 } else { h - 240 };
        let align = if tpl.style == "center_poster" { "center" } else { "left" };
        let tx = if tpl.style == "center_poster" { w / 2 } else { 76 };
        layers.push(json!({
            "type": "text", "text": headline, "x": tx, "y": title_y, "align": align,
            "fontSize": 78, "fontWeight": "bold", "color": tpl.title_color, "maxWidth": w - 152,
            "shadow": { "dx": 0, "dy": 6, "blur": 18, "color": "#88000000", "only": false }
        }));
        layers.push(json!({
            "type": "text", "text": subtitle, "x": tx, "y": title_y + 102, "align": align,
            "fontSize": 34, "color": "#E6FFFFFF", "maxWidth": w - 152
        }));
    }

    json!({
        "width": w, "height": h, "backgroundColor": "#FF0F172A",
        "format": format, "quality": 95, "output": out_path, "layers": layers
    })
}

fn render_final_cover(inv: &PluginInvocation, state: &StudioState) -> Result<PluginResult, String> {
    let file = inv.files.first().ok_or("未选中封面底图")?;
    let name = file.display_name();
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
    let tpl = find_template(&state.selected_id);
    let fmt = if state.format == "png" { "png" } else { "jpg" };
    let out_path = format!("/work/cover_{}.{fmt}", tpl.id);
    let payload = build_cover_canvas(
        tpl,
        file.effective_path(),
        &state.headline,
        &state.subtitle,
        &state.badge_text,
        fmt,
        &out_path,
    );
    host::canvas_render(&payload)?;
    let suggested = format!("{stem}_cover_{}.{fmt}", tpl.id);
    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        }],
        notification: Some(format!("封面已导出：{suggested}（{}×{}）", tpl.width, tpl.height)),
        ..Default::default()
    })
}

fn build_panel(
    inv: &PluginInvocation,
    state: &StudioState,
    form_modal: Option<PluginFormSchema>,
    status_override: Option<String>,
) -> PluginPanelSchema {
    let q = state.query.to_lowercase();
    let filtered: Vec<&CoverTemplate> = TEMPLATES
        .iter()
        .filter(|t| q.is_empty() || t.name.to_lowercase().contains(&q) || t.badge.to_lowercase().contains(&q) || t.desc.to_lowercase().contains(&q))
        .collect();

    let left_items: Vec<PluginPanelCard> = filtered
        .iter()
        .map(|t| {
            let active = t.id == state.selected_id;
            let mut payload = BTreeMap::new();
            payload.insert("templateId".into(), json!(t.id));
            PluginPanelCard {
                id: t.id.into(),
                title: t.name.into(),
                subtitle: Some(t.desc.into()),
                badge: Some(if active { format!("{} · 已选", t.badge) } else { t.badge.into() }),
                image_path: Some(format!("/data/thumb_{}.png", t.id)),
                primary_action: Some(PluginUiAction {
                    id: "select_template".into(),
                    label: if active { "当前选中".into() } else { "选用模板".into() },
                    style: if active { "primary".into() } else { "secondary".into() },
                    enabled: !active,
                    payload: Some(payload),
                }),
                secondary_action: None,
            }
        })
        .collect();

    let active_tpl = find_template(&state.selected_id);
    let src_name = inv.files.first().map(|f| f.display_name()).unwrap_or_default();

    let right_items = vec![
        PluginPanelCard {
            id: "active_tpl".into(),
            title: format!("当前模板：{}", active_tpl.name),
            subtitle: Some(format!("输出尺寸 {}×{} · 底图：{}", active_tpl.width, active_tpl.height, src_name)),
            badge: Some(active_tpl.badge.into()),
            image_path: Some(format!("/data/thumb_{}.png", active_tpl.id)),
            primary_action: Some(PluginUiAction { id: "export_cover".into(), label: "立即合成导出封面".into(), style: "primary".into(), enabled: true, payload: None }),
            secondary_action: Some(PluginUiAction { id: "open_edit".into(), label: "编辑文案…".into(), style: "secondary".into(), enabled: true, payload: None }),
        },
        PluginPanelCard {
            id: "copy_cfg".into(),
            title: format!("主标题：{}", state.headline),
            subtitle: Some(format!("副标题：{}  |  角标：{}", state.subtitle, state.badge_text)),
            badge: Some(state.format.to_uppercase()),
            image_path: None,
            primary_action: Some(PluginUiAction { id: "open_edit".into(), label: "修改标题与格式…".into(), style: "secondary".into(), enabled: true, payload: None }),
            secondary_action: None,
        },
    ];

    PluginPanelSchema {
        title: "封面排版工坊".into(),
        subtitle: Some(format!("源图：{src_name}")),
        width: 920,
        height: 620,
        header_actions: vec![
            PluginUiAction { id: "open_edit".into(), label: "编辑文案…".into(), style: "secondary".into(), enabled: true, payload: None },
            PluginUiAction { id: "export_cover".into(), label: "导出封面".into(), style: "primary".into(), enabled: true, payload: None },
        ],
        left_pane: Some(PluginPanelPane {
            title: format!("封面模板库（{}）", left_items.len()),
            search_placeholder: Some("搜索模板（如 公众号 / 小红书 / 16:9）".into()),
            search_query: Some(state.query.clone()),
            search_action_id: Some("search".into()),
            empty_text: Some("没有匹配的封面模板".into()),
            items: left_items,
            footer_action: None,
        }),
        right_pane: Some(PluginPanelPane {
            title: "当前排版配置".into(),
            empty_text: None,
            items: right_items,
            ..Default::default()
        }),
        status_text: status_override.or_else(|| Some(format!("已选「{}」({}×{})", active_tpl.name, active_tpl.width, active_tpl.height))),
        footer_hint: Some("左侧切换封面比例，右侧或顶部编辑文案后点击「导出封面」生成高清成品。".into()),
        completed: false,
        result: None,
        form_modal: form_modal.clone(),
        form_modal_submit_action_id: form_modal.map(|_| "save_edit".into()),
    }
}

fn handle_ui_action(req: &PluginPanelActionRequest) -> Result<PluginPanelSchema, String> {
    let mut state = load_state();
    match req.action_id.as_str() {
        "search" => {
            state.query = req.search_query.clone().unwrap_or_default();
            save_state(&state);
            Ok(build_panel(&req.invocation, &state, None, None))
        }
        "select_template" => {
            if let Some(id) = req.payload_str("templateId") {
                state.selected_id = id.to_string();
                save_state(&state);
            }
            Ok(build_panel(&req.invocation, &state, None, None))
        }
        "open_edit" => {
            let modal = PluginFormSchema {
                title: "编辑封面文案与格式".into(),
                submit_label: Some("保存配置".into()),
                fields: vec![
                    PluginFormField { id: "headline".into(), field_type: "text".into(), label: "主标题".into(), default: Some(json!(state.headline)), required: true, ..Default::default() },
                    PluginFormField { id: "subtitle".into(), field_type: "text".into(), label: "副标题".into(), default: Some(json!(state.subtitle)), ..Default::default() },
                    PluginFormField { id: "badgeText".into(), field_type: "text".into(), label: "角标徽章文字".into(), default: Some(json!(state.badge_text)), ..Default::default() },
                    PluginFormField {
                        id: "format".into(),
                        field_type: "segmented".into(),
                        label: "导出格式".into(),
                        default: Some(json!(state.format)),
                        options: Some(vec![
                            PluginSelectOption { value: "jpg".into(), label: "JPG".into(), description: None },
                            PluginSelectOption { value: "png".into(), label: "PNG".into(), description: None },
                        ]),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            Ok(build_panel(&req.invocation, &state, Some(modal), None))
        }
        "save_edit" => {
            if let Some(h) = req.form_str("headline") { state.headline = h.to_string(); }
            if let Some(s) = req.form_str("subtitle") { state.subtitle = s.to_string(); }
            if let Some(b) = req.form_str("badgeText") { state.badge_text = b.to_string(); }
            if let Some(f) = req.form_str("format") { state.format = f.to_string(); }
            save_state(&state);
            Ok(build_panel(&req.invocation, &state, None, Some("文案配置已更新".into())))
        }
        "export_cover" => {
            let res = render_final_cover(&req.invocation, &state)?;
            Ok(PluginPanelSchema {
                title: "封面排版工坊".into(),
                completed: true,
                result: Some(res),
                ..Default::default()
            })
        }
        _ => Ok(build_panel(&req.invocation, &state, None, None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_canvas_for_all_cover_templates() {
        for t in TEMPLATES {
            let v = build_cover_canvas(t, "/in/0/photo.jpg", "主标题", "副标题", "精选", "jpg", "/work/out.jpg");
            assert_eq!(v["width"], t.width);
            assert_eq!(v["height"], t.height);
            assert!(v["layers"].as_array().unwrap().len() >= 4);
        }
    }
}
