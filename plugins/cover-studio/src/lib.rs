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
pub struct StudioState {
    selected_id: String,
    query: String,
    headline: String,
    subtitle: String,
    badge_text: String,
    accent_color: String,
    title_color: String,
    blend_mode: String,
    badge_x: f64,
    badge_y: f64,
    badge_rotation: f64,
    watermark_text: String,
    tile_watermark: bool,
    tile_spacing: i32,
    title_size: i32,
    corner_radius: i32,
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
            accent_color: "#FFF43F5E".into(),
            title_color: "#FFFFFFFF".into(),
            blend_mode: "normal".into(),
            badge_x: 0.14,
            badge_y: 0.10,
            badge_rotation: -4.0,
            watermark_text: "MacExplorer".into(),
            tile_watermark: false,
            tile_spacing: 220,
            title_size: 76,
            corner_radius: 22,
            format: "jpg".into(),
        }
    }
}

fn load_state() -> StudioState {
    host::storage_get("studio_state_v2")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(state: &StudioState) {
    if let Ok(raw) = serde_json::to_string(state) {
        let _ = host::storage_set("studio_state_v2", &raw);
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
            let prep = PluginPreparation::with_surface_v2(build_studio_surface(&inv, &state));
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
        let _ = host::canvas_render_typed(&json!({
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

/// Builds the live preview layers using recursive `{ "$bind" }` / `{ "$expr" }` expressions.
pub fn build_live_canvas_layers(tpl: &CoverTemplate, photo_path: &str) -> Vec<Value> {
    let w = tpl.width;
    let h = tpl.height;
    let mut layers = vec![
        json!({
            "type": "image",
            "path": photo_path,
            "x": 0,
            "y": 0,
            "width": w,
            "height": h,
            "fit": "cover",
            "cornerRadius": { "$bind": "cornerRadius" }
        }),
        json!({
            "type": "gradient",
            "x": 0,
            "y": 0,
            "width": w,
            "height": h,
            "startColor": tpl.overlay_top,
            "endColor": tpl.overlay_bottom,
            "direction": if tpl.style == "left_editorial" { "horizontal" } else { "vertical" },
            "blendMode": { "$bind": "blendMode" }
        }),
        json!({
            "type": "text",
            "text": { "$bind": "watermarkText" },
            "x": w / 2,
            "y": h / 2,
            "align": "center",
            "fontSize": 42,
            "fontWeight": "semibold",
            "color": "#26FFFFFF",
            "opacity": { "$expr": "tileWatermark ? 1 : 0" },
            "rotation": -24.0,
            "anchor": "center",
            "tile": {
                "spacingX": { "$bind": "tileSpacing" },
                "spacingY": { "$bind": "tileSpacing" },
                "angle": -24.0
            }
        }),
        json!({
            "type": "rect",
            "x": { "$expr": format!("round(badgeX * {w}) - 95") },
            "y": { "$expr": format!("round(badgeY * {h}) - 24") },
            "width": 190,
            "height": 48,
            "cornerRadius": 24,
            "color": { "$bind": "accentColor" },
            "rotation": { "$bind": "badgeRotation" },
            "anchor": "center"
        }),
        json!({
            "type": "text",
            "text": { "$bind": "badgeText" },
            "x": { "$expr": format!("round(badgeX * {w})") },
            "y": { "$expr": format!("round(badgeY * {h}) - 13") },
            "align": "center",
            "fontSize": 24,
            "fontWeight": "bold",
            "color": "#FFFFFFFF",
            "rotation": { "$bind": "badgeRotation" },
            "anchor": "center"
        }),
        json!({
            "type": "text",
            "text": { "$bind": "headline" },
            "x": if tpl.style == "center_poster" || tpl.style == "cinema" { w / 2 } else { 76 },
            "y": if tpl.style == "magazine_frame" { 118 } else if tpl.style == "center_poster" || tpl.style == "cinema" { h / 2 - 44 } else { h - 240 },
            "align": if tpl.style == "center_poster" || tpl.style == "cinema" { "center" } else { "left" },
            "fontSize": { "$bind": "titleSize" },
            "fontWeight": "bold",
            "color": { "$bind": "titleColor" },
            "maxWidth": w - 152,
            "shadow": { "dx": 0, "dy": 6, "blur": 18, "color": "#88000000", "only": false }
        }),
        json!({
            "type": "text",
            "text": { "$bind": "subtitle" },
            "x": if tpl.style == "center_poster" || tpl.style == "cinema" { w / 2 } else { 76 },
            "y": if tpl.style == "magazine_frame" { 206 } else if tpl.style == "center_poster" || tpl.style == "cinema" { h / 2 + 54 } else { h - 132 },
            "align": if tpl.style == "center_poster" || tpl.style == "cinema" { "center" } else { "left" },
            "fontSize": 32,
            "color": "#E6FFFFFF",
            "maxWidth": w - 152
        }),
    ];
    if tpl.style == "cinema" {
        layers.insert(2, json!({ "type": "rect", "x": 0, "y": 0, "width": w, "height": 68, "color": "#FF000000" }));
        layers.insert(3, json!({ "type": "rect", "x": 0, "y": h - 68, "width": w, "height": 68, "color": "#FF000000" }));
    }
    layers
}

/// Builds static export payload sharing the same visual properties as live preview.
pub fn build_cover_canvas(tpl: &CoverTemplate, photo_path: &str, state: &StudioState, format: &str, out_path: &str) -> Value {
    let w = tpl.width;
    let h = tpl.height;
    let bx = (state.badge_x.clamp(0.05, 0.95) * w as f64).round() as i32;
    let by = (state.badge_y.clamp(0.05, 0.95) * h as f64).round() as i32;
    let mut layers = vec![
        json!({
            "type": "image", "path": photo_path, "x": 0, "y": 0, "width": w, "height": h,
            "fit": "cover", "cornerRadius": state.corner_radius.max(0)
        }),
        json!({
            "type": "gradient", "x": 0, "y": 0, "width": w, "height": h,
            "startColor": tpl.overlay_top, "endColor": tpl.overlay_bottom,
            "direction": if tpl.style == "left_editorial" { "horizontal" } else { "vertical" },
            "blendMode": state.blend_mode
        }),
    ];
    if state.tile_watermark && !state.watermark_text.trim().is_empty() {
        let sp = state.tile_spacing.clamp(80, 600) as f64;
        layers.push(json!({
            "type": "text",
            "text": state.watermark_text.trim(),
            "x": w / 2, "y": h / 2, "align": "center",
            "fontSize": 42, "fontWeight": "semibold", "color": "#26FFFFFF",
            "rotation": -24.0, "anchor": "center",
            "tile": canvas_tile(sp, sp, None, None, Some(-24.0))
        }));
    }
    if tpl.style == "cinema" {
        layers.push(json!({ "type": "rect", "x": 0, "y": 0, "width": w, "height": 68, "color": "#FF000000" }));
        layers.push(json!({ "type": "rect", "x": 0, "y": h - 68, "width": w, "height": 68, "color": "#FF000000" }));
    }
    if !state.badge_text.trim().is_empty() {
        layers.push(json!({
            "type": "rect", "x": bx - 95, "y": by - 24, "width": 190, "height": 48,
            "cornerRadius": 24, "color": state.accent_color,
            "rotation": state.badge_rotation, "anchor": "center"
        }));
        layers.push(json!({
            "type": "text", "text": state.badge_text, "x": bx, "y": by - 13, "align": "center",
            "fontSize": 24, "fontWeight": "bold", "color": "#FFFFFFFF",
            "rotation": state.badge_rotation, "anchor": "center"
        }));
    }
    let title_y = if tpl.style == "magazine_frame" { 118 } else if tpl.style == "center_poster" || tpl.style == "cinema" { h / 2 - 44 } else { h - 240 };
    let align = if tpl.style == "center_poster" || tpl.style == "cinema" { "center" } else { "left" };
    let tx = if tpl.style == "center_poster" || tpl.style == "cinema" { w / 2 } else { 76 };
    layers.push(json!({
        "type": "text", "text": state.headline, "x": tx, "y": title_y, "align": align,
        "fontSize": state.title_size.clamp(32, 128), "fontWeight": "bold", "color": state.title_color,
        "maxWidth": w - 152,
        "shadow": { "dx": 0, "dy": 6, "blur": 18, "color": "#88000000", "only": false }
    }));
    layers.push(json!({
        "type": "text", "text": state.subtitle, "x": tx, "y": title_y + 98, "align": align,
        "fontSize": 32, "color": "#E6FFFFFF", "maxWidth": w - 152
    }));

    json!({
        "width": w, "height": h, "backgroundColor": "#FF0F172A",
        "format": format, "quality": 95, "output": out_path, "layers": layers
    })
}

fn template_items(query: &str) -> Vec<Value> {
    let q = query.trim().to_lowercase();
    TEMPLATES
        .iter()
        .filter(|t| q.is_empty() || t.name.to_lowercase().contains(&q) || t.badge.to_lowercase().contains(&q) || t.desc.to_lowercase().contains(&q))
        .map(|t| {
            json!({
                "id": t.id,
                "name": t.name,
                "badge": t.badge,
                "desc": t.desc,
                "sizeText": format!("{}×{}", t.width, t.height),
                "thumb": format!("/data/thumb_{}.png", t.id)
            })
        })
        .collect()
}

fn build_studio_surface(inv: &PluginInvocation, state: &StudioState) -> PluginSurfaceV2Schema {
    let active_tpl = find_template(&state.selected_id);
    let src_name = inv.files.first().map(|f| f.display_name()).unwrap_or_else(|| "cover.jpg".into());
    let photo_path = inv.files.first().map(|f| f.effective_path()).unwrap_or("");

    let mut dm = BTreeMap::new();
    dm.insert("query".into(), json!(state.query));
    dm.insert("templateItems".into(), json!(template_items(&state.query)));
    dm.insert("selectedId".into(), json!(state.selected_id));
    dm.insert("selectedName".into(), json!(active_tpl.name));
    dm.insert("headline".into(), json!(state.headline));
    dm.insert("subtitle".into(), json!(state.subtitle));
    dm.insert("badgeText".into(), json!(state.badge_text));
    dm.insert("accentColor".into(), json!(state.accent_color));
    dm.insert("titleColor".into(), json!(state.title_color));
    dm.insert("blendMode".into(), json!(state.blend_mode));
    dm.insert("badgeX".into(), json!(state.badge_x));
    dm.insert("badgeY".into(), json!(state.badge_y));
    dm.insert("badgeRotation".into(), json!(state.badge_rotation));
    dm.insert("watermarkText".into(), json!(state.watermark_text));
    dm.insert("tileWatermark".into(), json!(state.tile_watermark));
    dm.insert("tileSpacing".into(), json!(state.tile_spacing));
    dm.insert("titleSize".into(), json!(state.title_size));
    dm.insert("cornerRadius".into(), json!(state.corner_radius));
    dm.insert("format".into(), json!(state.format));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("{} ({}×{}) · 可直接拖拽画布定位角标", active_tpl.name, active_tpl.width, active_tpl.height)));

    PluginSurfaceV2Schema::new("cover-studio-v2", "封面排版工坊")
        .subtitle(format!("源图：{src_name}"))
        .icon("image")
        .presentation("dialog")
        .size(1180, 760)
        .min_size(860, 560)
        .resizable(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "selectedId", "query", "headline", "subtitle", "badgeText",
            "accentColor", "titleColor", "blendMode", "badgeX", "badgeY",
            "badgeRotation", "watermarkText", "tileWatermark", "tileSpacing",
            "titleSize", "cornerRadius", "format", "isBusy",
        ])
        .root(build_studio_tree(active_tpl, photo_path))
}

fn build_studio_tree(active_tpl: &CoverTemplate, photo_path: &str) -> PluginUiV2Node {
    let tpl_card = ui_v2::card(
        "8",
        vec![ui_v2::flex_row(
            8.0,
            vec![
                ui_v2::image("cover")
                    .width(64.0)
                    .height(36.0)
                    .radius(4.0)
                    .shrink(0.0)
                    .bind("path", PluginUiV2Binding::path("$item.thumb")),
                ui_v2::flex_col(
                    2.0,
                    vec![
                        ui_v2::text("")
                            .font_weight("semibold")
                            .bind("text", PluginUiV2Binding::path("$item.name")),
                        ui_v2::text_variant("", "caption")
                            .bind("text", PluginUiV2Binding::path("$item.sizeText")),
                    ],
                )
                .grow(1.0),
                ui_v2::badge_chip("", None)
                    .shrink(0.0)
                    .bind("text", PluginUiV2Binding::path("$item.badge")),
            ],
        )],
    )
    .radius(8.0)
    .bind(
        "background",
        PluginUiV2Binding::expr("$item.id == selectedId ? 'InteractionSelectedBrush' : 'SurfaceMutedBrush'"),
    )
    .on("click", "select_template");

    let left_pane = ui_v2::pane(vec![ui_v2::flex_col(
        8.0,
        vec![
            ui_v2::search_input("搜索模板…", "query")
                .id("tpl_search")
                .debounce_ms(200)
                .on("change", "search_templates"),
            ui_v2::scroll(vec![ui_v2::repeat("templateItems", "column", tpl_card)
                .key_field("id")
                .empty_text("未找到匹配模板")])
            .grow(1.0),
        ],
    )
    .padding("10")]);

    let live_canvas = ui_v2::canvas(
        active_tpl.width,
        active_tpl.height,
        "#FF0F172A",
        build_live_canvas_layers(active_tpl, photo_path),
    )
    .id("cover_live_canvas")
    .checkerboard(true)
    .bind_x("badgeX")
    .bind_y("badgeY")
    .on("pointerDrag", "update_badge_pos")
    .grow(1.0);

    let center_pane = ui_v2::pane(vec![ui_v2::flex_col(
        8.0,
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("实时矢量画布预览", "section").grow(1.0),
                    ui_v2::badge("", "neutral")
                        .shrink(0.0)
                        .bind(
                            "text",
                            PluginUiV2Binding::expr("concat('角标 ', string(round(badgeX * 100)), '%, ', string(round(badgeY * 100)), '%')"),
                        ),
                ],
            )])
            .padding("12,8"),
            live_canvas,
        ],
    )
    .padding("10")]);

    let right_scroll = ui_v2::scroll(vec![ui_v2::flex_col(
        10.0,
        vec![
            ui_v2::text_variant("文案与排版", "section"),
            ui_v2::text_input("主标题", "headline"),
            ui_v2::text_input("副标题", "subtitle"),
            ui_v2::text_input("角标文案", "badgeText"),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("标题字号", "muted").grow(1.0),
                    ui_v2::number_input(32.0, 128.0, 2.0, "titleSize")
                        .suffix("px")
                        .width(104.0),
                ],
            ),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("圆角半径", "muted").grow(1.0),
                    ui_v2::number_input(0.0, 80.0, 2.0, "cornerRadius")
                        .suffix("px")
                        .width(104.0),
                ],
            ),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("角标旋转", "muted").grow(1.0),
                    ui_v2::number_input(-45.0, 45.0, 1.0, "badgeRotation")
                        .suffix("°")
                        .width(104.0),
                ],
            ),
            ui_v2::divider(false),
            ui_v2::text_variant("配色与混合模式", "section"),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("角标色", "muted").grow(1.0),
                    ui_v2::color_picker("accentColor", true).shrink(0.0),
                ],
            ),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("标题色", "muted").grow(1.0),
                    ui_v2::color_picker("titleColor", true).shrink(0.0),
                ],
            ),
            ui_v2::select(
                vec![
                    ui_option("normal", "正常 (normal)"),
                    ui_option("multiply", "正片叠底 (multiply)"),
                    ui_option("screen", "滤色 (screen)"),
                    ui_option("overlay", "叠加 (overlay)"),
                    ui_option("darken", "变暗 (darken)"),
                    ui_option("lighten", "变亮 (lighten)"),
                    ui_option("softlight", "柔光 (softlight)"),
                    ui_option("hardlight", "强光 (hardlight)"),
                    ui_option("difference", "差值 (difference)"),
                ],
                "blendMode",
            ),
            ui_v2::divider(false),
            ui_v2::text_variant("平铺水印", "section"),
            ui_v2::toggle("开启平铺水印", "tileWatermark"),
            ui_v2::text_input("水印文字", "watermarkText")
                .visible(PluginUiV2Binding::path("tileWatermark")),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("平铺间距", "muted").grow(1.0),
                    ui_v2::number_input(80.0, 600.0, 10.0, "tileSpacing")
                        .suffix("px")
                        .width(104.0),
                ],
            )
            .visible(PluginUiV2Binding::path("tileWatermark")),
            ui_v2::divider(false),
            ui_v2::segmented_stretch(
                vec![
                    ui_option("jpg", "JPG"),
                    ui_option("png", "PNG"),
                    ui_option("webp", "WebP"),
                ],
                "format",
            ),
        ],
    )
    .padding("12")])
    .row(0);

    let export_footer = ui_v2::pane_footer(vec![
        ui_v2::button("导出高清封面", "primary", "export_cover")
            .id("export_cover_btn")
            .align_h("stretch")
            .bind(
                "label",
                PluginUiV2Binding::expr("isBusy ? '合成中…' : '导出高清封面'"),
            )
            .enabled(PluginUiV2Binding::path("isBusy").not())
            .local_on(
                "click",
                vec![
                    PluginLocalAction::set("isBusy", json!(true)),
                    PluginLocalAction::set("statusText", json!("正在合成高清封面…")),
                ],
            ),
    ])
    .padding("12,10")
    .row(1);

    let right_pane = ui_v2::pane(vec![ui_v2::grid(None, Some("*,Auto"), vec![right_scroll, export_footer])]);

    ui_v2::workspace_split(&["292", "*", "300"], &[230.0, 360.0, 250.0], vec![left_pane, center_pane, right_pane])
}

fn state_from_event(req: &PluginSurfaceV2EventRequest) -> StudioState {
    let mut s = load_state();
    if let Some(v) = req.data_str("selectedId") { s.selected_id = v.to_string(); }
    if let Some(v) = req.data_str("query") { s.query = v.to_string(); }
    if let Some(v) = req.data_str("headline") { s.headline = v.to_string(); }
    if let Some(v) = req.data_str("subtitle") { s.subtitle = v.to_string(); }
    if let Some(v) = req.data_str("badgeText") { s.badge_text = v.to_string(); }
    if let Some(v) = req.data_str("accentColor") { s.accent_color = v.to_string(); }
    if let Some(v) = req.data_str("titleColor") { s.title_color = v.to_string(); }
    if let Some(v) = req.data_str("blendMode") { s.blend_mode = v.to_string(); }
    if let Some(v) = req.data_f64("badgeX") { s.badge_x = v.clamp(0.05, 0.95); }
    if let Some(v) = req.data_f64("badgeY") { s.badge_y = v.clamp(0.05, 0.95); }
    if let Some(v) = req.data_f64("badgeRotation") { s.badge_rotation = v.clamp(-45.0, 45.0); }
    if let Some(v) = req.data_str("watermarkText") { s.watermark_text = v.to_string(); }
    if let Some(v) = req.data_bool("tileWatermark") { s.tile_watermark = v; }
    if let Some(v) = req.data_f64("tileSpacing") { s.tile_spacing = v.round().clamp(80.0, 600.0) as i32; }
    if let Some(v) = req.data_f64("titleSize") { s.title_size = v.round().clamp(32.0, 128.0) as i32; }
    if let Some(v) = req.data_f64("cornerRadius") { s.corner_radius = v.round().clamp(0.0, 80.0) as i32; }
    if let Some(v) = req.data_str("format") { s.format = v.to_string(); }
    s
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("statusText", json!(format!("导出失败：{err}")))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    let mut state = state_from_event(req);
    match req.action_id.as_str() {
        "search_templates" => {
            state.query = req.payload_str("value").unwrap_or(&state.query).to_string();
            save_state(&state);
            Ok(SurfaceV2Patch::new()
                .set("templateItems", json!(template_items(&state.query)))
                .build())
        }
        "select_template" => {
            if let Some(id) = req.payload_str("itemId").or_else(|| req.payload_str("id")) {
                state.selected_id = id.to_string();
                let tpl = find_template(&state.selected_id);
                state.accent_color = tpl.accent.to_string();
                state.title_color = tpl.title_color.to_string();
                save_state(&state);
                let photo_path = req.invocation.files.first().map(|f| f.effective_path()).unwrap_or("");
                return Ok(SurfaceV2Patch::new()
                    .set("selectedId", json!(state.selected_id))
                    .set("selectedName", json!(tpl.name))
                    .set("accentColor", json!(state.accent_color))
                    .set("titleColor", json!(state.title_color))
                    .set("statusText", json!(format!("{} ({}×{}) · 可直接拖拽画布定位角标", tpl.name, tpl.width, tpl.height)))
                    .replace_node(
                        "cover_live_canvas",
                        ui_v2::canvas(
                            tpl.width,
                            tpl.height,
                            "#FF0F172A",
                            build_live_canvas_layers(tpl, photo_path),
                        )
                        .id("cover_live_canvas")
                        .checkerboard(true)
                        .bind_x("badgeX")
                        .bind_y("badgeY")
                        .on("pointerDrag", "update_badge_pos")
                        .grow(1.0),
                    )
                    .build());
            }
            Ok(PluginSurfaceV2Update::default())
        }
        "update_badge_pos" => {
            if let Some(x) = req.payload_f64("x") {
                state.badge_x = x.clamp(0.05, 0.95);
            }
            if let Some(y) = req.payload_f64("y") {
                state.badge_y = y.clamp(0.05, 0.95);
            }
            save_state(&state);
            Ok(SurfaceV2Patch::new()
                .set("badgeX", json!(state.badge_x))
                .set("badgeY", json!(state.badge_y))
                .build())
        }
        "export_cover" => {
            save_state(&state);
            let res = render_final_cover(&req.invocation, &state)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("statusText", json!("封面导出完成"))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn render_final_cover(inv: &PluginInvocation, state: &StudioState) -> Result<PluginResult, String> {
    let file = inv.files.first().ok_or("未选中封面底图")?;
    let name = file.display_name();
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
    let tpl = find_template(&state.selected_id);
    let fmt = match state.format.as_str() {
        "png" => "png",
        "webp" => "webp",
        _ => "jpg",
    };
    let out_path = format!("/work/cover_{}.{fmt}", tpl.id);
    let payload = build_cover_canvas(tpl, file.effective_path(), state, fmt, &out_path);
    host::canvas_render_typed(&payload)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_inv() -> PluginInvocation {
        PluginInvocation {
            invocation_id: "1".into(),
            command_id: "open-studio".into(),
            files: vec![PluginFile {
                path: "/in/0/photo.jpg".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/photo.jpg".into()),
                file_name: Some("photo.jpg".into()),
            }],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        }
    }

    #[test]
    fn builds_live_and_export_canvas_for_all_templates() {
        let state = StudioState {
            tile_watermark: true,
            ..Default::default()
        };
        for t in TEMPLATES {
            let live = build_live_canvas_layers(t, "/in/0/photo.jpg");
            let live_json = serde_json::to_string(&live).unwrap();
            assert!(live_json.contains("$bind"));
            assert!(live_json.contains("$expr"));
            assert!(live_json.contains("rotation"));
            assert!(live_json.contains("anchor"));
            assert!(live_json.contains("blendMode"));
            assert!(live_json.contains("spacingX"));
            assert!(live.iter().filter_map(|l| l.get("tile")).all(|t| t.is_object()));

            let v = build_cover_canvas(t, "/in/0/photo.jpg", &state, "jpg", "/work/out.jpg");
            assert_eq!(v["width"], t.width);
            assert_eq!(v["height"], t.height);
            let layers = v["layers"].as_array().unwrap();
            assert!(layers.len() >= 5);
            assert!(layers.iter().filter_map(|l| l.get("tile")).all(|tile| tile.is_object()));
        }
    }

    #[test]
    fn studio_surface_v2_exposes_canvas_color_picker_and_patch_nodes() {
        let surface = build_studio_surface(&sample_inv(), &StudioState::default());
        assert!(validate_surface_v2(&surface).is_empty(), "issues: {:?}", validate_surface_v2(&surface));
        assert_eq!(surface.a2_ui_version, 2);
        let tree_json = serde_json::to_string(&surface.root).unwrap();
        assert!(tree_json.contains("\"canvas\""));
        assert!(tree_json.contains("bindX"));
        assert!(tree_json.contains("color_picker"));
        assert!(tree_json.contains("number_input"));

        let upd = mock_host::with_mock(
            |op, _| match op {
                "storage.get" => Ok(json!({ "value": null })),
                "storage.set" => Ok(json!({})),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                handle_surface_event_safe(&PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: sample_inv(),
                    surface_id: "cover-studio-v2".into(),
                    action_id: "select_template".into(),
                    node_id: None,
                    event_type: Some("click".into()),
                    payload: Some(BTreeMap::from([("itemId".into(), json!("cinema_dark"))])),
                    data_model: None,
                    form_values: None,
                })
            },
        );
        let patches = upd.patch_nodes.expect("patch_nodes");
        assert_eq!(patches[0].op, "replace");
        assert_eq!(patches[0].target_id, "cover_live_canvas");

        let drag_upd = mock_host::with_mock(
            |op, _| match op {
                "storage.get" => Ok(json!({ "value": null })),
                "storage.set" => Ok(json!({})),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                handle_surface_event_safe(&PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: sample_inv(),
                    surface_id: "cover-studio-v2".into(),
                    action_id: "update_badge_pos".into(),
                    node_id: Some("cover_live_canvas".into()),
                    event_type: Some("pointerDrag".into()),
                    payload: Some(BTreeMap::from([("x".into(), json!(0.65)), ("y".into(), json!(0.32))])),
                    data_model: None,
                    form_values: None,
                })
            },
        );
        let dp = drag_upd.patch_data.unwrap();
        assert_eq!(dp["badgeX"], json!(0.65));
        assert_eq!(dp["badgeY"], json!(0.32));
    }
}
