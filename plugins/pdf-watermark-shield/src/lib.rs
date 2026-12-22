use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

export_plugin!(handle);

const CANVAS_NODE_ID: &str = "pdf_live_canvas";
const DEFAULT_WATERMARK_TEXT: &str = "仅供审核参考 · 禁止转发";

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

pub fn normalize_color_hex(color: &str) -> String {
    let trimmed = color.trim();
    if trimmed.starts_with('#') {
        let hex = &trimmed[1..];
        if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return format!("#{}", hex.to_ascii_uppercase());
        }
        if hex.len() == 8 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return format!("#{}", hex[2..].to_ascii_uppercase());
        }
    }
    format!("#{}", watermark_rgb_hex(trimmed))
}

pub fn watermark_argb_tint(color: &str, opacity_pct: i32) -> String {
    let alpha = ((opacity_pct.clamp(5, 85) as f64 / 100.0) * 255.0).round() as u8;
    let rgb = &normalize_color_hex(color)[1..];
    format!("#{alpha:02X}{rgb}")
}

pub fn build_watermark_svg(w: i32, h: i32, text: &str, angle: i32, density: &str, color: &str) -> String {
    let rgb = &normalize_color_hex(color)[1..];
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

pub fn build_watermark_tile_layer(
    w: i32,
    h: i32,
    text_val: Value,
    color_val: Value,
    opacity_val: Value,
    rotation_val: Value,
    density: &str,
) -> Value {
    let (step_x, step_y, font_size) = match density {
        "sparse" => ((w as f64 / 2.0).max(320.0), (h as f64 / 3.0).max(260.0), (w / 24).clamp(20, 48)),
        "dense" => ((w as f64 / 4.0).max(200.0), (h as f64 / 6.0).max(150.0), (w / 34).clamp(16, 36)),
        _ => ((w as f64 / 3.0).max(260.0), (h as f64 / 4.0).max(200.0), (w / 28).clamp(18, 42)),
    };
    json!({
        "type": "text",
        "text": text_val,
        "x": w / 2,
        "y": h / 2,
        "align": "center",
        "anchor": "center",
        "fontSize": font_size,
        "fontWeight": "semibold",
        "color": color_val,
        "opacity": opacity_val,
        "rotation": rotation_val,
        // Omit tile.angle so the renderer inherits layer.rotation (zero-IPC live rotation binding).
        "tile": ui_v2::canvas_tile(step_x, step_y, Some(step_x * 0.5), Some(0.0), None)
    })
}

fn render_first_page_preview(inv: &PluginInvocation) -> (String, i32, i32) {
    let Some(file) = inv.files.first() else {
        return (String::new(), 1240, 1754);
    };
    let Ok(to_img) = host::pdf_op(
        "pdf.toImages",
        &json!({
            "input": file.effective_path(),
            "format": "PdfToPng",
            "workSubdir": "preview_pages",
            "options": { "pdfDpi": 96 }
        }),
    ) else {
        return (String::new(), 1240, 1754);
    };

    let first_path = to_img
        .get("outputFiles")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("path"))
        .and_then(|p| p.as_str())
        .or_else(|| to_img.get("outputPath").and_then(|v| v.as_str()))
        .map(|s| s.to_string())
        .unwrap_or_default();

    if first_path.is_empty() {
        return (String::new(), 1240, 1754);
    }
    let info = host::image_info_typed(&first_path).unwrap_or(ImageInfo {
        width: 1240,
        height: 1754,
    });
    (first_path, info.width.max(1), info.height.max(1))
}

fn build_live_canvas_node(preview_path: &str, w: i32, h: i32, density: &str) -> PluginUiV2Node {
    let mut layers = vec![json!({
        "type": "rect",
        "x": 0, "y": 0, "width": w, "height": h,
        "color": "#FFFFFFFF",
        "strokeColor": "#FFCBD5E1",
        "strokeWidth": 2.0
    })];
    if !preview_path.is_empty() {
        layers.push(json!({
            "type": "image",
            "path": preview_path,
            "x": 0, "y": 0, "width": w, "height": h,
            "fit": "contain"
        }));
    } else {
        // Subtle blank A4 mockup lines when preview rasterization is unavailable
        layers.push(json!({
            "type": "rect",
            "x": 96, "y": 110, "width": (w - 192).max(120), "height": 42,
            "cornerRadius": 6, "color": "#FFE2E8F0"
        }));
        for i in 0..8 {
            let lw = if i % 3 == 2 { w * 5 / 9 } else { w - 192 };
            layers.push(json!({
                "type": "rect",
                "x": 96, "y": 196 + i * 68, "width": lw.max(100), "height": 20,
                "cornerRadius": 4, "color": "#FFF1F5F9"
            }));
        }
    }

    // Crisp paper edge drawn above the rasterized page so white PDFs stay distinct in Light mode.
    layers.push(json!({
        "type": "rect",
        "x": 1, "y": 1, "width": (w - 2).max(1), "height": (h - 2).max(1),
        "color": "#00000000",
        "strokeColor": "#FFCBD5E1",
        "strokeWidth": 2.0
    }));

    layers.push(build_watermark_tile_layer(
        w,
        h,
        json!({ "$bind": "text" }),
        json!({ "$bind": "color" }),
        json!({ "$expr": "opacity / 100" }),
        json!({ "$bind": "angle" }),
        density,
    ));

    ui_v2::canvas(w, h, "#FFFFFFFF", layers)
        .id(CANVAS_NODE_ID)
        .checkerboard(true)
        .grow(1.0)
}

#[derive(Clone)]
struct WatermarkOptions {
    text: String,
    density: String,
    color: String,
    opacity: i32,
    angle: i32,
    dpi: i32,
}

impl Default for WatermarkOptions {
    fn default() -> Self {
        Self {
            text: DEFAULT_WATERMARK_TEXT.into(),
            density: "normal".into(),
            color: "#DC2626".into(),
            opacity: 22,
            angle: -30,
            dpi: 150,
        }
    }
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let opts = WatermarkOptions::default();
    let (preview_path, pw, ph) = render_first_page_preview(inv);
    let total = inv.files.len().max(1);

    let mut dm = BTreeMap::new();
    dm.insert("text".into(), json!(opts.text));
    dm.insert("density".into(), json!(opts.density));
    dm.insert("color".into(), json!(opts.color));
    dm.insert("opacity".into(), json!(opts.opacity));
    dm.insert("angle".into(), json!(opts.angle));
    dm.insert("dpi".into(), json!(opts.dpi));
    dm.insert("previewPath".into(), json!(preview_path));
    dm.insert("previewW".into(), json!(pw));
    dm.insert("previewH".into(), json!(ph));
    dm.insert("fileCount".into(), json!(total));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("已选中 {total} 份 PDF · 文字/颜色/透明度/角度实时预览")));

    let preview_pane = ui_v2::pane(vec![ui_v2::flex_col(
        8.0,
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("第 1 页实时水印预览", "section").grow(1.0),
                    ui_v2::badge("", "neutral")
                        .shrink(0.0)
                        .bind("text", PluginUiV2Binding::expr("concat(string(angle), '° · ', string(opacity), '%')")),
                ],
            )])
            .padding("12,8"),
            build_live_canvas_node(&preview_path, pw, ph, &opts.density),
        ],
    )
    .padding("10")]);

    let color_presets = ui_v2::flex_row(
        6.0,
        vec![
            ui_v2::local_button("警戒红", "secondary", vec![PluginLocalAction::set("color", json!("#DC2626"))]).grow(1.0),
            ui_v2::local_button("商务灰", "secondary", vec![PluginLocalAction::set("color", json!("#64748B"))]).grow(1.0),
            ui_v2::local_button("科技蓝", "secondary", vec![PluginLocalAction::set("color", json!("#2563EB"))]).grow(1.0),
            ui_v2::local_button("深炭黑", "secondary", vec![PluginLocalAction::set("color", json!("#111827"))]).grow(1.0),
        ],
    );

    let controls_scroll = ui_v2::scroll(vec![ui_v2::flex_col(
        10.0,
        vec![
            ui_v2::text_variant("水印内容与密度", "section"),
            ui_v2::text_input("输入水印文字…", "text"),
            ui_v2::segmented_stretch(
                vec![
                    json!({ "value": "sparse", "label": "稀疏" }),
                    json!({ "value": "normal", "label": "适中" }),
                    json!({ "value": "dense", "label": "密集" }),
                ],
                "density",
            )
            .on("change", "refresh_preview"),
            ui_v2::divider(false),
            ui_v2::text_variant("颜色与样式", "section"),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("水印颜色", "muted").grow(1.0),
                    ui_v2::color_picker("color", false).shrink(0.0),
                ],
            ),
            color_presets,
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("不透明度", "muted").grow(1.0),
                    ui_v2::number_input(5.0, 80.0, 1.0, "opacity")
                        .suffix("%")
                        .width(108.0),
                ],
            ),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("倾斜角度", "muted").grow(1.0),
                    ui_v2::number_input(-60.0, 60.0, 5.0, "angle")
                        .suffix("°")
                        .width(108.0),
                ],
            ),
            ui_v2::divider(false),
            ui_v2::text_variant("输出清晰度", "section"),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("渲染 DPI", "muted").grow(1.0),
                    ui_v2::number_input(96.0, 300.0, 24.0, "dpi")
                        .suffix("DPI")
                        .width(108.0),
                ],
            ),
        ],
    )
    .padding("12")])
    .grow(1.0);

    let export_btn = ui_v2::button("生成水印 PDF", "primary", "export_pdf")
        .bind(
            "label",
            PluginUiV2Binding::expr(
                "isBusy ? '正在生成 PDF…' : (fileCount > 1 ? concat('批量生成 ', string(fileCount), ' 份 PDF') : '生成水印 PDF')",
            ),
        )
        .bind("enabled", PluginUiV2Binding::path("isBusy").not())
        .local_on(
            "click",
            vec![
                PluginLocalAction::set("isBusy", json!(true)),
                PluginLocalAction::set("statusText", json!("正在逐页合成防盗水印 PDF…")),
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

    let schema = PluginSurfaceV2Schema::new("pdf-watermark-studio", "PDF 防泄密满屏水印")
        .subtitle(format!("{} 份 PDF · 实时平铺水印", inv.files.len()))
        .icon("pdf")
        .presentation("dialog")
        .size(1020, 700)
        .min_size(760, 540)
        .resizable(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "text",
            "density",
            "color",
            "opacity",
            "angle",
            "dpi",
            "previewPath",
            "previewW",
            "previewH",
            "isBusy",
        ])
        .root(ui_v2::workspace_split(&["*", "304"], &[380.0, 268.0], vec![preview_pane, right_pane]));

    Ok(PluginPreparation::with_surface_v2(schema))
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
    let density = req.data_str("density").unwrap_or("normal");
    match req.action_id.as_str() {
        "refresh_preview" => {
            let preview_path = req.data_str("previewPath").unwrap_or("");
            let pw = req.data_f64("previewW").unwrap_or(1240.0).round().max(1.0) as i32;
            let ph = req.data_f64("previewH").unwrap_or(1754.0).round().max(1.0) as i32;
            let node = build_live_canvas_node(preview_path, pw, ph, density);
            Ok(SurfaceV2Patch::new()
                .replace_node(CANVAS_NODE_ID, node)
                .build())
        }
        "export_pdf" => {
            let text = req
                .data_str("text")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(DEFAULT_WATERMARK_TEXT);
            let opts = WatermarkOptions {
                text: text.to_string(),
                density: density.to_string(),
                color: normalize_color_hex(req.data_str("color").unwrap_or("#DC2626")),
                opacity: req.data_f64("opacity").unwrap_or(22.0).round().clamp(5.0, 80.0) as i32,
                angle: req.data_f64("angle").unwrap_or(-30.0).round().clamp(-60.0, 60.0) as i32,
                dpi: req.data_f64("dpi").unwrap_or(150.0).round().clamp(96.0, 300.0) as i32,
            };
            let res = render_watermarked_pdfs(&req.invocation, &opts)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("statusText", json!(format!("已为 {} 份 PDF 铺满防盗水印", res.outputs.len())))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let opts = WatermarkOptions {
        text: inv
            .param_str("text")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_WATERMARK_TEXT)
            .to_string(),
        density: inv.param_str("density").unwrap_or("normal").to_string(),
        color: normalize_color_hex(inv.param_str("color").unwrap_or("red")),
        opacity: inv.param_i64("opacity").unwrap_or(22).clamp(5, 80) as i32,
        angle: inv.param_i64("angle").unwrap_or(-30).clamp(-60, 60) as i32,
        dpi: inv.param_i64("dpi").unwrap_or(150).clamp(96, 300) as i32,
    };
    render_watermarked_pdfs(inv, &opts)
}

fn render_watermarked_pdfs(inv: &PluginInvocation, opts: &WatermarkOptions) -> Result<PluginResult, String> {
    let color_hex = normalize_color_hex(&opts.color);
    let opacity_f = (opts.opacity.clamp(5, 80) as f64) / 100.0;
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
                "options": { "pdfDpi": opts.dpi }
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
            let out_page = format!("/work/stamped_{fidx}_{pidx:03}.jpg");
            let tile_layer = build_watermark_tile_layer(
                info.width,
                info.height,
                json!(opts.text),
                json!(color_hex),
                json!(opacity_f),
                json!(opts.angle),
                &opts.density,
            );
            host::canvas_render_typed(&json!({
                "width": info.width,
                "height": info.height,
                "backgroundColor": "#FFFFFFFF",
                "format": "jpg",
                "quality": 92,
                "output": out_page,
                "layers": [
                    { "type": "image", "path": page_path, "x": 0, "y": 0, "width": info.width, "height": info.height, "fit": "fill" },
                    tile_layer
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
        assert_eq!(normalize_color_hex("blue"), "#2563EB");
        assert_eq!(normalize_color_hex("#ff00aa"), "#FF00AA");
    }

    #[test]
    fn surface_v2_uses_tile_object_and_color_picker() {
        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "watermark-pdf".into(),
            files: vec![PluginFile {
                path: "/in/0/contract.pdf".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/contract.pdf".into()),
                file_name: Some("contract.pdf".into()),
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
        assert!(tree_json.contains("\"color_picker\""));
        assert!(tree_json.contains("\"spacingX\""));
        assert!(tree_json.contains("\"$bind\":\"text\""));
        assert!(tree_json.contains("\"$bind\":\"angle\""));
        assert!(tree_json.contains("\"$bind\":\"color\""));
    }
}
