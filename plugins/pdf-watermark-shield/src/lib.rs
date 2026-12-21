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
            title: "PDF 防泄密满屏水印".into(),
            subtitle: Some(format!("已选中 {} 份 PDF，将逐页铺满斜向防盗水印并重新打包为 PDF。", inv.files.len())),
            submit_label: Some("生成水印 PDF".into()),
            fields: vec![
                PluginFormField { id: "text".into(), field_type: "text".into(), label: "水印文字".into(), default: Some(json!("仅供审核参考 · 禁止转发")), required: true, ..Default::default() },
                PluginFormField {
                    id: "density".into(),
                    field_type: "segmented".into(),
                    label: "铺满密度".into(),
                    default: Some(json!("normal")),
                    options: Some(vec![
                        PluginSelectOption { value: "sparse".into(), label: "稀疏".into(), description: None },
                        PluginSelectOption { value: "normal".into(), label: "适中".into(), description: None },
                        PluginSelectOption { value: "dense".into(), label: "密集".into(), description: None },
                    ]),
                    ..Default::default()
                },
                PluginFormField {
                    id: "color".into(),
                    field_type: "segmented".into(),
                    label: "水印颜色".into(),
                    default: Some(json!("red")),
                    options: Some(vec![
                        PluginSelectOption { value: "red".into(), label: "警戒红".into(), description: None },
                        PluginSelectOption { value: "gray".into(), label: "商务灰".into(), description: None },
                        PluginSelectOption { value: "blue".into(), label: "科技蓝".into(), description: None },
                        PluginSelectOption { value: "dark".into(), label: "深炭黑".into(), description: None },
                    ]),
                    ..Default::default()
                },
                PluginFormField { id: "opacity".into(), field_type: "number".into(), label: "不透明度".into(), default: Some(json!(22)), min: Some(5.0), max: Some(80.0), step: Some(1.0), suffix: Some("%".into()), ..Default::default() },
                PluginFormField { id: "angle".into(), field_type: "number".into(), label: "倾斜角度".into(), default: Some(json!(-30)), min: Some(-60.0), max: Some(60.0), step: Some(5.0), suffix: Some("°".into()), ..Default::default() },
                PluginFormField { id: "dpi".into(), field_type: "number".into(), label: "渲染清晰度".into(), default: Some(json!(150)), min: Some(96.0), max: Some(300.0), step: Some(24.0), suffix: Some("DPI".into()), ..Default::default() },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn watermark_rgb_hex(color: &str) -> &'static str {
    match color {
        "gray" => "64748B",
        "blue" => "2563EB",
        "dark" => "111827",
        _ => "DC2626",
    }
}

pub fn watermark_argb_tint(color: &str, opacity_pct: i32) -> String {
    let alpha = ((opacity_pct.clamp(5, 85) as f64 / 100.0) * 255.0).round() as u8;
    format!("#{alpha:02X}{}", watermark_rgb_hex(color))
}

pub fn build_watermark_svg(w: i32, h: i32, text: &str, angle: i32, density: &str, color: &str) -> String {
    let rgb = watermark_rgb_hex(color);
    let (step_x, step_y, font_size) = match density {
        "sparse" => ((w / 2).max(320), (h / 3).max(260), (w / 24).clamp(20, 48)),
        "dense" => ((w / 4).max(200), (h / 6).max(150), (w / 34).clamp(16, 36)),
        _ => ((w / 3).max(260), (h / 4).max(200), (w / 28).clamp(18, 42)),
    };
    let escaped = xml_escape(text);
    let mut nodes = String::new();
    let mut y = -h / 2;
    let mut row = 0;
    while y < h + h / 2 {
        let x_offset = if row % 2 == 0 { 0 } else { step_x / 2 };
        let mut x = -w / 2 + x_offset;
        while x < w + w / 2 {
            nodes.push_str(&format!(
                "<text x='{x}' y='{y}' font-family='PingFang SC, Microsoft YaHei UI, Helvetica Neue, Segoe UI, sans-serif' font-size='{font_size}' font-weight='600' fill='#{rgb}' fill-opacity='1' text-anchor='middle' transform='rotate({angle} {x} {y})'>{escaped}</text>"
            ));
            x += step_x;
        }
        y += step_y;
        row += 1;
    }
    format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}' viewBox='0 0 {w} {h}'>{nodes}</svg>")
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let text = inv.param_str("text").filter(|s| !s.trim().is_empty()).unwrap_or("仅供审核参考 · 禁止转发");
    let density = inv.param_str("density").unwrap_or("normal");
    let color = inv.param_str("color").unwrap_or("red");
    let opacity = inv.param_i64("opacity").unwrap_or(22).clamp(5, 80) as i32;
    let angle = inv.param_i64("angle").unwrap_or(-30).clamp(-60, 60) as i32;
    let dpi = inv.param_i64("dpi").unwrap_or(150).clamp(96, 300) as i32;
    let tint_color = watermark_argb_tint(color, opacity);

    let mut outputs = Vec::new();
    for (fidx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        report_progress(&PluginProgress {
            message: format!("正在拆页栅格化 {name}…"),
            percent: Some(20.0),
            show_in_task_panel: true,
            task_title: Some("PDF 防泄密水印".into()),
        });

        let to_img = host::pdf_op(
            "pdf.toImages",
            &json!({
                "input": file.effective_path(),
                "format": "PdfToPng",
                "workSubdir": format!("pdf_pages_{fidx}"),
                "options": { "pdfDpi": dpi }
            }),
        )?;

        let mut page_paths: Vec<String> = to_img
            .get("outputFiles")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.get("path").and_then(|p| p.as_str()).map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        if page_paths.is_empty() {
            if let Some(single) = to_img.get("outputPath").and_then(|v| v.as_str()) {
                page_paths.push(single.to_string());
            }
        }
        if page_paths.is_empty() {
            return Err(format!("未能从 {name} 导出页面图像。"));
        }

        let mut stamped_pages = Vec::new();
        for (pidx, page_path) in page_paths.iter().enumerate() {
            report_progress(&PluginProgress {
                message: format!("{name}：正在铺设第 {}/{} 页水印…", pidx + 1, page_paths.len()),
                percent: Some(25.0 + 60.0 * ((pidx + 1) as f64) / (page_paths.len() as f64)),
                show_in_task_panel: true,
                task_title: Some("PDF 防泄密水印".into()),
            });
            let info = host::image_info_typed(page_path)?;
            let svg = build_watermark_svg(info.width, info.height, text, angle, density, color);
            let out_page = format!("/work/stamped_{fidx}_{pidx:03}.jpg");
            host::canvas_render(&json!({
                "width": info.width,
                "height": info.height,
                "backgroundColor": "#FFFFFFFF",
                "format": "jpg",
                "quality": 92,
                "output": out_page,
                "layers": [
                    { "type": "image", "path": page_path, "x": 0, "y": 0, "width": info.width, "height": info.height, "fit": "fill" },
                    { "type": "svg", "svgText": svg, "x": 0, "y": 0, "width": info.width, "height": info.height, "tintColor": tint_color }
                ]
            }))?;
            stamped_pages.push(out_page);
        }

        report_progress(&PluginProgress {
            message: format!("正在合并水印 PDF：{name}…"),
            percent: Some(92.0),
            show_in_task_panel: true,
            task_title: Some("PDF 防泄密水印".into()),
        });
        let merged = host::pdf_op(
            "pdf.fromImages",
            &json!({
                "inputs": stamped_pages,
                "workSubdir": format!("pdf_out_{fidx}"),
                "options": { "pdfPageLayout": "fit-image" }
            }),
        )?;
        let final_pdf = merged
            .get("outputPath")
            .and_then(|v| v.as_str())
            .ok_or("合并水印 PDF 失败")?
            .to_string();

        outputs.push(PluginOutput {
            path: final_pdf,
            suggested_name: format!("{stem}_watermarked.pdf"),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
    }

    Ok(PluginResult {
        notification: Some(format!("已为 {} 份 PDF 铺满防盗水印", outputs.len())),
        outputs,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watermark_svg_escapes_and_rotates() {
        let svg = build_watermark_svg(1200, 1600, "A & B <内部>", -30, "normal", "red");
        assert!(svg.contains("A &amp; B &lt;内部&gt;"));
        assert!(svg.contains("rotate(-30"));
        assert_eq!(watermark_argb_tint("red", 22), "#38DC2626");
        assert_eq!(watermark_argb_tint("gray", 10), "#1A64748B");
    }
}
