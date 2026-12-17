use macexplorer_plugin_sdk::*;
use serde_json::json;

export_plugin!(handle);

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let inv: PluginInvocation =
        serde_json::from_slice(req_bytes).map_err(|e| format!("无效调用请求：{e}"))?;
    match action {
        "prepare" => serde_json::to_vec(&prepare(&inv)?).map_err(|e| e.to_string()),
        "execute" => serde_json::to_vec(&execute(&inv)?).map_err(|e| e.to_string()),
        _ => Err(format!("不支持的动作：{action}")),
    }
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    Ok(PluginPreparation {
        form: Some(PluginFormSchema {
            title: "截图精装美化".into(),
            subtitle: Some(format!("已选中 {} 张图片，将合成高颜值圆角阴影分享图。", inv.files.len())),
            submit_label: Some("生成精装图".into()),
            fields: vec![
                PluginFormField {
                    id: "theme".into(),
                    field_type: "select".into(),
                    label: "渐变背景风格".into(),
                    default: Some(json!("sunset")),
                    options: Some(vec![
                        PluginSelectOption { value: "sunset".into(), label: "日落绯红（粉紫渐变）".into(), description: None },
                        PluginSelectOption { value: "ocean".into(), label: "极光深海（青蓝渐变）".into(), description: None },
                        PluginSelectOption { value: "emerald".into(), label: "翡翠薄荷（清新青绿）".into(), description: None },
                        PluginSelectOption { value: "midnight".into(), label: "午夜星河（暗黑质感）".into(), description: None },
                        PluginSelectOption { value: "peach".into(), label: "蜜桃奶油（柔和暖橙）".into(), description: None },
                        PluginSelectOption { value: "minimal".into(), label: "极简雾灰（苹果官网风）".into(), description: None },
                    ]),
                    ..Default::default()
                },
                PluginFormField {
                    id: "padding".into(),
                    field_type: "number".into(),
                    label: "外边距留白".into(),
                    default: Some(json!(84)),
                    min: Some(20.0),
                    max: Some(260.0),
                    step: Some(4.0),
                    suffix: Some("px".into()),
                    ..Default::default()
                },
                PluginFormField {
                    id: "cornerRadius".into(),
                    field_type: "number".into(),
                    label: "窗口圆角".into(),
                    default: Some(json!(18)),
                    min: Some(0.0),
                    max: Some(48.0),
                    step: Some(2.0),
                    suffix: Some("px".into()),
                    ..Default::default()
                },
                PluginFormField {
                    id: "windowChrome".into(),
                    field_type: "toggle".into(),
                    label: "添加 macOS 红黄绿窗口标题栏".into(),
                    default: Some(json!(true)),
                    ..Default::default()
                },
                PluginFormField {
                    id: "watermark".into(),
                    field_type: "text".into(),
                    label: "底部签名水印（可选）".into(),
                    placeholder: Some("例如：Captured with Mac Explorer".into()),
                    ..Default::default()
                },
                PluginFormField {
                    id: "format".into(),
                    field_type: "segmented".into(),
                    label: "导出格式".into(),
                    default: Some(json!("png")),
                    options: Some(vec![
                        PluginSelectOption { value: "png".into(), label: "PNG".into(), description: None },
                        PluginSelectOption { value: "jpg".into(), label: "JPG".into(), description: None },
                        PluginSelectOption { value: "webp".into(), label: "WebP".into(), description: None },
                    ]),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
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

    // Window outer shell with drop shadow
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

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let theme = inv.param_str("theme").unwrap_or("sunset");
    let padding = inv.param_i64("padding").unwrap_or(84).clamp(20, 260) as i32;
    let radius = inv.param_i64("cornerRadius").unwrap_or(18).clamp(0, 48) as i32;
    let chrome = inv.param_bool("windowChrome").unwrap_or(true);
    let watermark = inv.param_str("watermark").unwrap_or("");
    let format = inv.param_str("format").unwrap_or("png");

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
        let out_path = format!("/work/shot_{idx}.{format}");
        let payload = build_canvas_payload(
            vpath, info.width, info.height, theme, padding, radius, chrome, watermark, &name, format, &out_path,
        );
        host::canvas_render(&payload)?;
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{stem}_beautified.{format}"),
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
}
