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
    match inv.command_id.as_str() {
        "slice-grid" => Ok(PluginPreparation {
            form: Some(PluginFormSchema {
                title: "社交图片切图".into(),
                subtitle: Some("将图片精准切分为多张连续小图，自动整理到独立子文件夹。".into()),
                submit_label: Some("开始切图".into()),
                fields: vec![
                    PluginFormField {
                        id: "mode".into(),
                        field_type: "segmented".into(),
                        label: "切分规格".into(),
                        default: Some(json!("3x3")),
                        options: Some(vec![
                            PluginSelectOption { value: "3x3".into(), label: "九宫格 (3×3)".into(), description: None },
                            PluginSelectOption { value: "2x2".into(), label: "四宫格 (2×2)".into(), description: None },
                            PluginSelectOption { value: "3x1".into(), label: "横幅三连图 (3×1)".into(), description: None },
                        ]),
                        ..Default::default()
                    },
                    PluginFormField {
                        id: "format".into(),
                        field_type: "segmented".into(),
                        label: "输出格式".into(),
                        default: Some(json!("jpg")),
                        options: Some(vec![
                            PluginSelectOption { value: "jpg".into(), label: "JPG".into(), description: None },
                            PluginSelectOption { value: "png".into(), label: "PNG".into(), description: None },
                        ]),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        }),
        "contact-sheet" => Ok(PluginPreparation {
            form: Some(PluginFormSchema {
                title: "生成复古胶片联系表".into(),
                subtitle: Some(format!("已选中 {} 张照片，自动读取 EXIF 参数排成胶片底片墙。", inv.files.len())),
                submit_label: Some("合成联系表".into()),
                fields: vec![
                    PluginFormField { id: "sheetTitle".into(), field_type: "text".into(), label: "底片眉题".into(), default: Some(json!("KODAK PORTRA 400 · CONTACT SHEET")), ..Default::default() },
                    PluginFormField { id: "columns".into(), field_type: "number".into(), label: "每行列数".into(), default: Some(json!(2)), min: Some(2.0), max: Some(6.0), step: Some(1.0), ..Default::default() },
                    PluginFormField { id: "showExif".into(), field_type: "toggle".into(), label: "底部标注相机 EXIF 参数".into(), default: Some(json!(true)), ..Default::default() },
                    PluginFormField { id: "darkFilm".into(), field_type: "toggle".into(), label: "暗黑复古胶片底色与齿孔".into(), default: Some(json!(true)), ..Default::default() },
                ],
                ..Default::default()
            }),
            ..Default::default()
        }),
        other => Err(format!("未知命令：{other}")),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    match inv.command_id.as_str() {
        "slice-grid" => execute_slice(inv),
        "contact-sheet" => execute_contact_sheet(inv),
        other => Err(format!("未知命令：{other}")),
    }
}

pub fn compute_tiles(img_w: i32, img_h: i32, cols: i32, rows: i32) -> Vec<(i32, i32, i32, i32)> {
    let mut tiles = Vec::new();
    let tw = (img_w / cols).max(1);
    let th = (img_h / rows).max(1);
    for r in 0..rows {
        for c in 0..cols {
            let x = c * tw;
            let y = r * th;
            let w = if c == cols - 1 { img_w - x } else { tw };
            let h = if r == rows - 1 { img_h - y } else { th };
            tiles.push((x, y, w.max(1), h.max(1)));
        }
    }
    tiles
}

fn execute_slice(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let mode = inv.param_str("mode").unwrap_or("3x3");
    let format = inv.param_str("format").unwrap_or("jpg");
    let (cols, rows) = match mode {
        "2x2" => (2, 2),
        "3x1" => (3, 1),
        _ => (3, 3),
    };

    let mut outputs = Vec::new();
    for (fidx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        let vpath = file.effective_path();
        let info = host::image_info_typed(vpath)?;
        let tiles = compute_tiles(info.width, info.height, cols, rows);
        let subdir = format!("{stem}_{mode}");

        for (tidx, (x, y, w, h)) in tiles.iter().enumerate() {
            report_progress(&PluginProgress {
                message: format!("切分 {name} ({}/{})", tidx + 1, tiles.len()),
                percent: Some(((tidx + 1) as f64) * 100.0 / (tiles.len() as f64)),
                show_in_task_panel: true,
                task_title: Some("社交图片切图".into()),
            });
            let out_path = format!("/work/slice_{fidx}_{tidx}.{format}");
            host::canvas_render(&json!({
                "width": info.width,
                "height": info.height,
                "backgroundColor": "#FFFFFFFF",
                "format": format,
                "quality": 95,
                "output": out_path,
                "crop": { "x": x, "y": y, "width": w, "height": h },
                "layers": [{
                    "type": "image",
                    "path": vpath,
                    "x": 0, "y": 0, "width": info.width, "height": info.height,
                    "fit": "fill"
                }]
            }))?;
            outputs.push(PluginOutput {
                path: out_path,
                suggested_name: format!("{stem}_{:02}.{format}", tidx + 1),
                source_path: Some(file.path.clone()),
                subdirectory: Some(subdir.clone()),
            });
        }
    }

    Ok(PluginResult {
        notification: Some(format!("切图完成，共生成 {} 张分片", outputs.len())),
        outputs,
        ..Default::default()
    })
}

pub fn format_exif_line(exif: &ExifInfo) -> String {
    let mut parts = Vec::new();
    if let Some(m) = &exif.model {
        parts.push(m.trim().to_string());
    } else if let Some(mk) = &exif.make {
        parts.push(mk.trim().to_string());
    }
    if let Some(fl) = &exif.focal_length {
        parts.push(if fl.contains("mm") { fl.clone() } else { format!("{fl}mm") });
    }
    if let Some(f) = &exif.f_number {
        parts.push(if f.starts_with('f') || f.starts_with('F') { f.clone() } else { format!("f/{f}") });
    }
    if let Some(exp) = &exif.exposure_time {
        parts.push(if exp.ends_with('s') { exp.clone() } else { format!("{exp}s") });
    }
    if let Some(iso) = &exif.iso {
        parts.push(format!("ISO {iso}"));
    }
    if parts.is_empty() {
        format!("{}×{}", exif.width, exif.height)
    } else {
        parts.join(" · ")
    }
}

fn execute_contact_sheet(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let cols = inv.param_i64("columns").unwrap_or(2).clamp(2, 6) as i32;
    let title = inv.param_str("sheetTitle").filter(|s| !s.trim().is_empty()).unwrap_or("CONTACT SHEET");
    let show_exif = inv.param_bool("showExif").unwrap_or(true);
    let dark = inv.param_bool("darkFilm").unwrap_or(true);

    let count = inv.files.len() as i32;
    let rows = (count + cols - 1) / cols;
    let cell_w = 520;
    let img_h = 346;
    let caption_h = 56;
    let gap = 28;
    let margin_x = 56;
    let header_h = 96;
    let footer_h = 48;
    let cell_h = img_h + caption_h;
    let canvas_w = margin_x * 2 + cols * cell_w + (cols - 1) * gap;
    let canvas_h = header_h + rows * cell_h + (rows - 1) * gap + footer_h;

    let bg = if dark { "#FF141417" } else { "#FFF8F7F4" };
    let title_c = if dark { "#FFF59E0B" } else { "#FF1E293B" };
    let sub_c = if dark { "#FF9CA3AF" } else { "#FF64748B" };
    let hole_c = if dark { "#FF27272A" } else { "#FFE2E8F0" };

    let mut layers = vec![json!({
        "type": "rect",
        "x": 0, "y": 0, "width": canvas_w, "height": canvas_h,
        "color": bg
    })];

    // Film sprocket holes along top and bottom edge
    let mut sx = 24;
    while sx < canvas_w - 30 {
        layers.push(json!({ "type": "rect", "x": sx, "y": 14, "width": 26, "height": 14, "cornerRadius": 4, "color": hole_c }));
        layers.push(json!({ "type": "rect", "x": sx, "y": canvas_h - 28, "width": 26, "height": 14, "cornerRadius": 4, "color": hole_c }));
        sx += 52;
    }

    layers.push(json!({
        "type": "text",
        "text": title,
        "x": margin_x,
        "y": 46,
        "fontSize": 24,
        "fontWeight": "bold",
        "color": title_c,
        "letterSpacing": 2.0
    }));
    layers.push(json!({
        "type": "text",
        "text": format!("{} FRAMES", count),
        "x": canvas_w - margin_x,
        "y": 50,
        "align": "right",
        "fontSize": 18,
        "fontWeight": "semibold",
        "color": sub_c
    }));

    for (idx, file) in inv.files.iter().enumerate() {
        let r = (idx as i32) / cols;
        let c = (idx as i32) % cols;
        let cx = margin_x + c * (cell_w + gap);
        let cy = header_h + r * (cell_h + gap);
        let name = file.display_name();
        let vpath = file.effective_path();

        layers.push(json!({
            "type": "rect",
            "x": cx - 4, "y": cy - 4, "width": cell_w + 8, "height": img_h + 8,
            "cornerRadius": 6,
            "color": if dark { "#FF09090B" } else { "#FFFFFFFF" },
            "strokeColor": if dark { "#FF2E2E34" } else { "#FFCBD5E1" },
            "strokeWidth": 1.5
        }));
        layers.push(json!({
            "type": "image",
            "path": vpath,
            "x": cx, "y": cy, "width": cell_w, "height": img_h,
            "fit": "cover",
            "cornerRadius": 4
        }));

        let frame_label = format!("#{:02}  {}", idx + 1, name);
        layers.push(json!({
            "type": "text",
            "text": frame_label,
            "x": cx,
            "y": cy + img_h + 10,
            "fontSize": 15,
            "fontWeight": "semibold",
            "color": title_c,
            "maxWidth": cell_w
        }));

        if show_exif {
            let exif_str = host::exif_read_typed(vpath)
                .map(|e| format_exif_line(&e))
                .unwrap_or_else(|_| "EXIF N/A".into());
            layers.push(json!({
                "type": "text",
                "text": exif_str,
                "x": cx,
                "y": cy + img_h + 32,
                "fontSize": 13,
                "color": sub_c,
                "maxWidth": cell_w
            }));
        }
    }

    let out_path = "/work/contact_sheet.jpg";
    host::canvas_render(&json!({
        "width": canvas_w,
        "height": canvas_h,
        "backgroundColor": bg,
        "format": "jpg",
        "quality": 94,
        "output": out_path,
        "layers": layers
    }))?;

    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path.into(),
            suggested_name: format!("contact_sheet_{count}p.jpg"),
            source_path: inv.files.first().map(|f| f.path.clone()),
            subdirectory: None,
        }],
        notification: Some(format!("已合成 {} 张照片的复古胶片联系表", count)),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_grid_covers_entire_image() {
        let tiles = compute_tiles(901, 601, 3, 3);
        assert_eq!(tiles.len(), 9);
        assert_eq!(tiles[0], (0, 0, 300, 200));
        assert_eq!(tiles[8], (600, 400, 301, 201));
    }

    #[test]
    fn exif_formatter_joins_camera_fields() {
        let exif = ExifInfo {
            model: Some("ILCE-7M4".into()),
            focal_length: Some("35".into()),
            f_number: Some("1.4".into()),
            exposure_time: Some("1/250".into()),
            iso: Some("400".into()),
            ..Default::default()
        };
        assert_eq!(format_exif_line(&exif), "ILCE-7M4 · 35mm · f/1.4 · 1/250s · ISO 400");
    }
}
