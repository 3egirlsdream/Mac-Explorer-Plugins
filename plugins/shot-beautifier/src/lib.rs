use macexplorer_plugin_sdk::*;
use serde_json::json;
use std::collections::BTreeMap;

export_plugin!(handle);

const CANVAS_NODE_ID: &str = "shot_live_canvas";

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

pub fn theme_colors(theme: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    // (start, end, bar_bg, text_color)
    match theme {
        "ocean" => ("#FF0EA5E9", "#FF1E3A8A", "#FF1E293B", "#E6FFFFFF"),
        "emerald" => ("#FF10B981", "#FF0F766E", "#FF0F172A", "#E6FFFFFF"),
        "midnight" => ("#FF1E1B4B", "#FF0F172A", "#FF18181B", "#CCFFFFFF"),
        "peach" => ("#FFFB7185", "#FFF59E0B", "#FFF8FAFC", "#FF1E293B"),
        "minimal" => ("#FFF1F5F9", "#FFE2E8F0", "#FFFFFFFF", "#FF475569"),
        _ => ("#FFEC4899", "#FF6366F1", "#FF1E1E2E", "#E6FFFFFF"),
    }
}

fn normalize_format(fmt: &str) -> &'static str {
    match fmt {
        "jpg" | "jpeg" => "jpg",
        "webp" => "webp",
        _ => "png",
    }
}

#[derive(Clone)]
struct BeautifyOptions {
    theme: String,
    padding: i32,
    radius: i32,
    chrome: bool,
    watermark: String,
    format: String,
    preview_index: usize,
}

impl Default for BeautifyOptions {
    fn default() -> Self {
        Self {
            theme: "sunset".into(),
            padding: 84,
            radius: 18,
            chrome: true,
            watermark: String::new(),
            format: "png".into(),
            preview_index: 0,
        }
    }
}

pub fn build_canvas_payload(
    image_path: &str,
    img_w: i32,
    img_h: i32,
    theme: &str,
    padding: i32,
    radius: i32,
    chrome: bool,
    watermark: &str,
    title_label: &str,
    format: &str,
    out_path: &str,
) -> serde_json::Value {
    let (start_c, end_c, bar_bg, text_c) = theme_colors(theme);
    let bar_h = if chrome { 42 } else { 0 };
    let footer_h = if watermark.trim().is_empty() { 0 } else { 32 };
    let canvas_w = (img_w + padding * 2).min(16384);
    let canvas_h = (img_h + bar_h + padding * 2 + footer_h).min(16384);

    let card_x = padding;
    let card_y = padding;
    let card_w = img_w;
    let card_h = img_h + bar_h;

    let mut layers = vec![json!({
        "type": "gradient",
        "x": 0, "y": 0, "width": canvas_w, "height": canvas_h,
        "startColor": start_c, "endColor": end_c,
        "direction": "vertical"
    })];

    layers.push(json!({
        "type": "rect",
        "x": card_x, "y": card_y, "width": card_w, "height": card_h,
        "cornerRadius": radius,
        "color": bar_bg,
        "strokeColor": "#33FFFFFF",
        "strokeWidth": 1.5,
        "shadow": { "dx": 0, "dy": 22, "blur": 44, "color": "#66000000", "only": false }
    }));

    if chrome {
        let dots_svg = "<svg xmlns='http://www.w3.org/2000/svg' width='68' height='16' viewBox='0 0 68 16'>\
            <circle cx='8' cy='8' r='6' fill='#FF5F56'/>\
            <circle cx='28' cy='8' r='6' fill='#FFBD2E'/>\
            <circle cx='48' cy='8' r='6' fill='#27C93F'/>\
            </svg>";
        layers.push(json!({
            "type": "svg",
            "svgText": dots_svg,
            "x": card_x + 16, "y": card_y + 13, "width": 68, "height": 16
        }));
        let title_color = if bar_bg == "#FFFFFFFF" || bar_bg == "#FFF8FAFC" { "#FF64748B" } else { "#B3FFFFFF" };
        layers.push(json!({
            "type": "text",
            "text": title_label,
            "x": card_x + card_w / 2,
            "y": card_y + 12,
            "align": "center",
            "fontSize": 15,
            "fontWeight": "medium",
            "color": title_color,
            "maxWidth": (card_w - 180).max(80)
        }));
    }

    layers.push(json!({
        "type": "image",
        "path": image_path,
        "x": card_x,
        "y": card_y + bar_h,
        "width": img_w,
        "height": img_h,
        "fit": "fill",
        "cornerRadius": if chrome { (radius - 4).max(0) } else { radius }
    }));

    if !watermark.trim().is_empty() {
        layers.push(json!({
            "type": "text",
            "text": watermark.trim(),
            "x": canvas_w - padding,
            "y": card_y + card_h + 18,
            "align": "right",
            "fontSize": 18,
            "fontWeight": "medium",
            "color": text_c,
            "maxWidth": card_w
        }));
    }

    json!({
        "width": canvas_w,
        "height": canvas_h,
        "backgroundColor": start_c,
        "format": format,
        "quality": 95,
        "output": out_path,
        "layers": layers
    })
}

fn build_live_canvas_node(
    inv: &PluginInvocation,
    opts: &BeautifyOptions,
) -> (PluginUiV2Node, String, i32, i32) {
    let file = inv.files.get(opts.preview_index).or_else(|| inv.files.first());
    let (image_path, title_label, img_w, img_h) = match file {
        Some(f) => {
            let info = host::image_info_typed(f.effective_path()).unwrap_or(ImageInfo {
                width: 1200,
                height: 750,
            });
            (f.effective_path().to_string(), f.display_name(), info.width.max(1), info.height.max(1))
        }
        None => ("".into(), "screenshot.png".into(), 1200, 750),
    };

    let (start_c, end_c, bar_bg, text_c) = theme_colors(&opts.theme);
    let bar_h = if opts.chrome { 42 } else { 0 };
    let footer_h = 36;
    let pad = opts.padding.clamp(20, 260);
    let canvas_w = (img_w + pad * 2).min(16384);
    let canvas_h = (img_h + bar_h + pad * 2 + footer_h).min(16384);
    let card_x = pad;
    let card_y = pad;
    let card_w = img_w;
    let card_h = img_h + bar_h;

    let mut layers = vec![
        json!({
            "type": "gradient",
            "x": 0, "y": 0, "width": canvas_w, "height": canvas_h,
            "startColor": start_c, "endColor": end_c,
            "direction": "vertical"
        }),
        json!({
            "type": "rect",
            "x": card_x, "y": card_y, "width": card_w, "height": card_h,
            "cornerRadius": { "$bind": "cornerRadius" },
            "color": bar_bg,
            "strokeColor": "#33FFFFFF",
            "strokeWidth": 1.5,
            "shadow": { "dx": 0, "dy": 22, "blur": 44, "color": "#66000000", "only": false }
        }),
    ];

    if opts.chrome {
        let dots_svg = "<svg xmlns='http://www.w3.org/2000/svg' width='68' height='16' viewBox='0 0 68 16'>\
            <circle cx='8' cy='8' r='6' fill='#FF5F56'/>\
            <circle cx='28' cy='8' r='6' fill='#FFBD2E'/>\
            <circle cx='48' cy='8' r='6' fill='#27C93F'/>\
            </svg>";
        layers.push(json!({
            "type": "svg",
            "svgText": dots_svg,
            "x": card_x + 16, "y": card_y + 13, "width": 68, "height": 16
        }));
        let title_color = if bar_bg == "#FFFFFFFF" || bar_bg == "#FFF8FAFC" { "#FF64748B" } else { "#B3FFFFFF" };
        layers.push(json!({
            "type": "text",
            "text": title_label,
            "x": card_x + card_w / 2,
            "y": card_y + 12,
            "align": "center",
            "fontSize": 15,
            "fontWeight": "medium",
            "color": title_color,
            "maxWidth": (card_w - 180).max(80)
        }));
    }

    if !image_path.is_empty() {
        layers.push(json!({
            "type": "image",
            "path": image_path,
            "x": card_x,
            "y": card_y + bar_h,
            "width": img_w,
            "height": img_h,
            "fit": "fill",
            "cornerRadius": if opts.chrome {
                json!({ "$expr": "max(0, cornerRadius - 4)" })
            } else {
                json!({ "$bind": "cornerRadius" })
            }
        }));
    }

    // Zero-IPC live signature watermark binding
    layers.push(json!({
        "type": "text",
        "text": { "$bind": "watermark" },
        "x": canvas_w - pad,
        "y": card_y + card_h + 18,
        "align": "right",
        "fontSize": 18,
        "fontWeight": "medium",
        "color": text_c,
        "maxWidth": card_w
    }));

    let node = ui_v2::canvas(canvas_w, canvas_h, start_c, layers)
        .id(CANVAS_NODE_ID)
        .checkerboard(true)
        .grow(1.0);
    (node, title_label, canvas_w, canvas_h)
}

fn opts_from_event(req: &PluginSurfaceV2EventRequest) -> BeautifyOptions {
    let max_idx = req.invocation.files.len().saturating_sub(1);
    BeautifyOptions {
        theme: req.data_str("theme").unwrap_or("sunset").to_string(),
        padding: req.data_f64("padding").unwrap_or(84.0).round().clamp(20.0, 260.0) as i32,
        radius: req.data_f64("cornerRadius").unwrap_or(18.0).round().clamp(0.0, 48.0) as i32,
        chrome: req.data_bool("windowChrome").unwrap_or(true),
        watermark: req.data_str("watermark").unwrap_or("").to_string(),
        format: normalize_format(req.data_str("format").unwrap_or("png")).to_string(),
        preview_index: (req.data_f64("previewIndex").unwrap_or(0.0).round().max(0.0) as usize).min(max_idx),
    }
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let opts = BeautifyOptions::default();
    let (canvas_node, active_name, w, h) = build_live_canvas_node(inv, &opts);
    let total = inv.files.len().max(1);

    let mut dm = BTreeMap::new();
    dm.insert("theme".into(), json!(opts.theme));
    dm.insert("padding".into(), json!(opts.padding));
    dm.insert("cornerRadius".into(), json!(opts.radius));
    dm.insert("windowChrome".into(), json!(opts.chrome));
    dm.insert("watermark".into(), json!(opts.watermark));
    dm.insert("format".into(), json!(opts.format));
    dm.insert("previewIndex".into(), json!(0));
    dm.insert("fileCount".into(), json!(total));
    dm.insert("activeFile".into(), json!(active_name));
    dm.insert("dimText".into(), json!(format!("{w}×{h}")));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("已选中 {total} 张图片 · 水印文字与圆角实时生效")));

    let mut header_children = vec![ui_v2::text_variant("实时精装预览", "section").grow(1.0)];
    if total > 1 {
        header_children.push(
            ui_v2::button("上一张", "ghost", "prev_file")
                .bind("enabled", PluginUiV2Binding::gt("previewIndex", 0.0)),
        );
        header_children.push(
            ui_v2::badge("", "neutral")
                .shrink(0.0)
                .bind("text", PluginUiV2Binding::expr("concat(string(previewIndex + 1), '/', string(fileCount))")),
        );
        header_children.push(
            ui_v2::button("下一张", "ghost", "next_file")
                .bind("enabled", PluginUiV2Binding::expr("previewIndex + 1 < fileCount")),
        );
    }
    header_children.push(
        ui_v2::badge("", "neutral")
            .shrink(0.0)
            .bind("text", PluginUiV2Binding::path("dimText")),
    );

    let preview_pane = ui_v2::pane(vec![ui_v2::flex_col(
        8.0,
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(8.0, header_children)]).padding("12,8"),
            canvas_node,
        ],
    )
    .padding("10")]);

    let controls_scroll = ui_v2::scroll(vec![ui_v2::flex_col(
        10.0,
        vec![
            ui_v2::text_variant("背景风格", "section"),
            ui_v2::select(
                vec![
                    json!({ "value": "sunset", "label": "日落绯红（粉紫渐变）" }),
                    json!({ "value": "ocean", "label": "极光深海（青蓝渐变）" }),
                    json!({ "value": "emerald", "label": "翡翠薄荷（清新青绿）" }),
                    json!({ "value": "midnight", "label": "午夜星河（暗黑质感）" }),
                    json!({ "value": "peach", "label": "蜜桃奶油（柔和暖橙）" }),
                    json!({ "value": "minimal", "label": "极简雾灰（苹果官网风）" }),
                ],
                "theme",
            )
            .on("change", "refresh_preview"),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("外边距留白", "muted").grow(1.0),
                    ui_v2::number_input(20.0, 260.0, 4.0, "padding")
                        .suffix("px")
                        .width(108.0)
                        .on("change", "refresh_preview"),
                ],
            ),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("窗口圆角", "muted").grow(1.0),
                    ui_v2::number_input(0.0, 48.0, 2.0, "cornerRadius")
                        .suffix("px")
                        .width(108.0),
                ],
            ),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("窗口标题栏", "muted").grow(1.0),
                    ui_v2::toggle("", "windowChrome")
                        .shrink(0.0)
                        .on("change", "refresh_preview"),
                ],
            ),
            ui_v2::divider(false),
            ui_v2::text_variant("底部签名水印", "section"),
            ui_v2::text_input("例如：Captured with Mac Explorer", "watermark"),
            ui_v2::divider(false),
            ui_v2::text_variant("导出格式", "section"),
            ui_v2::segmented_stretch(
                vec![
                    json!({ "value": "png", "label": "PNG" }),
                    json!({ "value": "jpg", "label": "JPG" }),
                    json!({ "value": "webp", "label": "WebP" }),
                ],
                "format",
            ),
        ],
    )
    .padding("12")])
    .grow(1.0);

    let export_btn = ui_v2::button("生成精装图", "primary", "export_shots")
        .bind(
            "label",
            PluginUiV2Binding::expr(
                "isBusy ? '正在合成…' : (fileCount > 1 ? concat('批量生成 ', string(fileCount), ' 张') : '生成精装图')",
            ),
        )
        .bind("enabled", PluginUiV2Binding::path("isBusy").not())
        .local_on(
            "click",
            vec![
                PluginLocalAction::set("isBusy", json!(true)),
                PluginLocalAction::set("statusText", json!("正在合成精装图片…")),
            ],
        )
        .align_h("stretch");

    let right_pane = ui_v2::pane(vec![ui_v2::flex_col(
        0.0,
        vec![
            controls_scroll,
            ui_v2::pane_footer(vec![export_btn]).padding("12,10"),
        ],
    )]);

    let schema = PluginSurfaceV2Schema::new("shot-beautifier-studio", "截图精装美化器")
        .subtitle(format!("{} 张图片 · 实时画布", inv.files.len()))
        .icon("image")
        .presentation("dialog")
        .size(1020, 680)
        .min_size(760, 520)
        .resizable(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "theme",
            "padding",
            "cornerRadius",
            "windowChrome",
            "watermark",
            "format",
            "previewIndex",
            "isBusy",
        ])
        .root(ui_v2::workspace_split(&["*", "300"], &[380.0, 260.0], vec![preview_pane, right_pane]));

    Ok(PluginPreparation::with_surface_v2(schema))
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
    let mut opts = opts_from_event(req);
    match req.action_id.as_str() {
        "prev_file" => {
            opts.preview_index = opts.preview_index.saturating_sub(1);
            let (node, name, w, h) = build_live_canvas_node(&req.invocation, &opts);
            Ok(SurfaceV2Patch::new()
                .set("previewIndex", json!(opts.preview_index))
                .set("activeFile", json!(name))
                .set("dimText", json!(format!("{w}×{h}")))
                .replace_node(CANVAS_NODE_ID, node)
                .build())
        }
        "next_file" => {
            let max_idx = req.invocation.files.len().saturating_sub(1);
            opts.preview_index = (opts.preview_index + 1).min(max_idx);
            let (node, name, w, h) = build_live_canvas_node(&req.invocation, &opts);
            Ok(SurfaceV2Patch::new()
                .set("previewIndex", json!(opts.preview_index))
                .set("activeFile", json!(name))
                .set("dimText", json!(format!("{w}×{h}")))
                .replace_node(CANVAS_NODE_ID, node)
                .build())
        }
        "refresh_preview" => {
            let (node, name, w, h) = build_live_canvas_node(&req.invocation, &opts);
            Ok(SurfaceV2Patch::new()
                .set("activeFile", json!(name))
                .set("dimText", json!(format!("{w}×{h}")))
                .replace_node(CANVAS_NODE_ID, node)
                .build())
        }
        "export_shots" => {
            let res = render_beautified(&req.invocation, &opts)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("statusText", json!(format!("已精装美化 {} 张图片", res.outputs.len())))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let opts = BeautifyOptions {
        theme: inv.param_str("theme").unwrap_or("sunset").to_string(),
        padding: inv.param_i64("padding").unwrap_or(84).clamp(20, 260) as i32,
        radius: inv.param_i64("cornerRadius").unwrap_or(18).clamp(0, 48) as i32,
        chrome: inv.param_bool("windowChrome").unwrap_or(true),
        watermark: inv.param_str("watermark").unwrap_or("").to_string(),
        format: normalize_format(inv.param_str("format").unwrap_or("png")).to_string(),
        preview_index: 0,
    };
    render_beautified(inv, &opts)
}

fn render_beautified(inv: &PluginInvocation, opts: &BeautifyOptions) -> Result<PluginResult, String> {
    let fmt = normalize_format(&opts.format);
    let mut outputs = Vec::new();
    let total = inv.files.len();
    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        report_progress(&PluginProgress {
            message: format!("正在精装美化：{name}"),
            percent: Some((idx as f64) * 100.0 / (total.max(1) as f64)),
            show_in_task_panel: total > 1,
            task_title: Some("截图精装美化".into()),
        });
        let vpath = file.effective_path();
        let info = host::image_info_typed(vpath)?;
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        let out_path = format!("/work/shot_{idx}.{fmt}");
        let payload = build_canvas_payload(
            vpath,
            info.width,
            info.height,
            &opts.theme,
            opts.padding,
            opts.radius,
            opts.chrome,
            &opts.watermark,
            &name,
            fmt,
            &out_path,
        );
        host::canvas_render_typed(&payload)?;
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{stem}_beautified.{fmt}"),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
    }

    Ok(PluginResult {
        outputs,
        notification: Some(format!("已精装美化 {} 张图片", total)),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_canvas_spec_with_chrome_and_watermark() {
        let v = build_canvas_payload(
            "/in/0/demo.png", 800, 500, "sunset", 80, 18, true, "Mac Explorer", "demo.png", "png", "/work/out.png",
        );
        assert_eq!(v["width"], 960);
        assert_eq!(v["height"], 500 + 42 + 160 + 32);
        assert_eq!(v["layers"].as_array().unwrap().len(), 6);
    }

    #[test]
    fn surface_v2_schema_is_valid_with_live_bindings() {
        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "beautify".into(),
            files: vec![PluginFile {
                path: "/in/0/demo.png".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/demo.png".into()),
                file_name: Some("demo.png".into()),
            }],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        };
        let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
        let issues = validate_surface_v2(&s);
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(s.a2_ui_version, 2);
        let tree_json = serde_json::to_string(&s.root).unwrap();
        assert!(tree_json.contains("\"$bind\":\"watermark\""));
        assert!(tree_json.contains("\"$bind\":\"cornerRadius\""));
    }
}
