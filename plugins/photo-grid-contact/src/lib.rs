use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

export_plugin!(handle);

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "prepare" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| format!("无效调用请求：{e}"))?;
            serde_json::to_vec(&prepare(&inv)?).map_err(|e| e.to_string())
        }
        "surface_event" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| format!("无效 A2UI v2 事件：{e}"))?;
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

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    match inv.command_id.as_str() {
        "slice-grid" => Ok(PluginPreparation::with_surface_v2(build_slice_surface(inv))),
        "contact-sheet" => Ok(PluginPreparation::with_surface_v2(build_contact_surface(inv))),
        other => Err(format!("未知命令：{other}")),
    }
}

fn build_slice_surface(inv: &PluginInvocation) -> PluginSurfaceV2Schema {
    let first_path = inv.files.first().map(|f| f.effective_path()).unwrap_or("");
    let info = if first_path.is_empty() {
        ImageInfo { width: 1200, height: 1200 }
    } else {
        host::image_info_typed(first_path).unwrap_or(ImageInfo { width: 1200, height: 1200 })
    };
    let w = info.width.clamp(1, 2048);
    let h = info.height.clamp(1, 2048);

    let mut dm = BTreeMap::new();
    dm.insert("mode".into(), json!("3x3"));
    dm.insert("format".into(), json!("jpg"));
    dm.insert("quality".into(), json!(95));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("已选中 {} 张图片", inv.files.len())));

    let preview_layers = vec![
        json!({ "type": "image", "path": first_path, "x": 0, "y": 0, "width": w, "height": h, "fit": "contain" }),
        json!({
            "type": "line", "x1": w / 3, "y1": 0, "x2": w / 3, "y2": h,
            "strokeWidth": 3, "color": "#CCFFFFFF",
            "opacity": { "$expr": "mode == '2x2' ? 0 : 1" }
        }),
        json!({
            "type": "line", "x1": w * 2 / 3, "y1": 0, "x2": w * 2 / 3, "y2": h,
            "strokeWidth": 3, "color": "#CCFFFFFF",
            "opacity": { "$expr": "mode == '2x2' ? 0 : 1" }
        }),
        json!({
            "type": "line", "x1": w / 2, "y1": 0, "x2": w / 2, "y2": h,
            "strokeWidth": 3, "color": "#CCFFFFFF",
            "opacity": { "$expr": "mode == '2x2' ? 1 : 0" }
        }),
        json!({
            "type": "line", "x1": 0, "y1": h / 3, "x2": w, "y2": h / 3,
            "strokeWidth": 3, "color": "#CCFFFFFF",
            "opacity": { "$expr": "mode == '3x3' ? 1 : 0" }
        }),
        json!({
            "type": "line", "x1": 0, "y1": h * 2 / 3, "x2": w, "y2": h * 2 / 3,
            "strokeWidth": 3, "color": "#CCFFFFFF",
            "opacity": { "$expr": "mode == '3x3' ? 1 : 0" }
        }),
        json!({
            "type": "line", "x1": 0, "y1": h / 2, "x2": w, "y2": h / 2,
            "strokeWidth": 3, "color": "#CCFFFFFF",
            "opacity": { "$expr": "mode == '2x2' ? 1 : 0" }
        }),
    ];

    let root = ui_v2::flex_col(
        10.0,
        vec![
            ui_v2::flex_row(
                10.0,
                vec![
                    ui_v2::segmented(
                        vec![
                            ui_option("3x3", "九宫格 (3×3)"),
                            ui_option("2x2", "四宫格 (2×2)"),
                            ui_option("3x1", "三连图 (3×1)"),
                        ],
                        "mode",
                    )
                    .shrink(0.0),
                    ui_v2::segmented(
                        vec![ui_option("jpg", "JPG"), ui_option("png", "PNG")],
                        "format",
                    )
                    .shrink(0.0),
                    ui_v2::number_input(50.0, 100.0, 1.0, "quality")
                        .suffix("%")
                        .width(96.0)
                        .shrink(0.0),
                    ui_v2::spacer(4.0, 1.0).grow(1.0),
                    ui_v2::button("开始切图", "primary", "run_slice")
                        .id("run_slice_btn")
                        .shrink(0.0)
                        .bind("label", PluginUiV2Binding::expr("isBusy ? '切图中…' : '开始切图'"))
                        .enabled(PluginUiV2Binding::path("isBusy").not())
                        .local_on(
                            "click",
                            vec![
                                PluginLocalAction::set("isBusy", json!(true)),
                                PluginLocalAction::set("statusText", json!("正在切分图片…")),
                            ],
                        ),
                ],
            ),
            ui_v2::canvas(w, h, "#FF18181B", preview_layers)
                .id("slice_preview_canvas")
                .grow(1.0),
        ],
    );

    PluginSurfaceV2Schema::new("slice-grid-v2", "社交图片切图")
        .subtitle("实时预览切分辅助线，结果自动整理到独立子文件夹。")
        .icon("image")
        .presentation("dialog")
        .size(780, 600)
        .min_size(580, 440)
        .resizable(true)
        .content_padding("14")
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&["mode", "format", "quality", "isBusy"])
        .root(root)
}

fn build_contact_surface(inv: &PluginInvocation) -> PluginSurfaceV2Schema {
    let frames: Vec<Value> = inv
        .files
        .iter()
        .enumerate()
        .map(|(idx, f)| {
            let vpath = f.effective_path();
            let exif_str = host::exif_read_typed(vpath)
                .map(|e| format_exif_line(&e))
                .unwrap_or_else(|_| "EXIF N/A".into());
            json!({
                "id": format!("frame_{idx}"),
                "path": vpath,
                "name": f.display_name(),
                "exif": exif_str
            })
        })
        .collect();

    let mut dm = BTreeMap::new();
    dm.insert("sheetTitle".into(), json!("KODAK PORTRA 400 · CONTACT SHEET"));
    dm.insert("columns".into(), json!(3));
    dm.insert("showExif".into(), json!(true));
    dm.insert("darkFilm".into(), json!(true));
    dm.insert("frames".into(), json!(frames));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("已加载 {} 张照片", inv.files.len())));

    let frame_card = ui_v2::card(
        "6",
        vec![ui_v2::flex_col(
            4.0,
            vec![
                ui_v2::image("cover")
                    .height(112.0)
                    .radius(4.0)
                    .bind("path", PluginUiV2Binding::path("$item.path")),
                ui_v2::flex_row(
                    4.0,
                    vec![
                        ui_v2::badge("", "neutral")
                            .shrink(0.0)
                            .bind("text", PluginUiV2Binding::expr("concat('#', string($index + 1), '/', string($count))")),
                        ui_v2::text("")
                            .grow(1.0)
                            .bind("text", PluginUiV2Binding::path("$item.name")),
                    ],
                ),
                ui_v2::text_variant("", "caption")
                    .bind("text", PluginUiV2Binding::path("$item.exif"))
                    .visible(PluginUiV2Binding::path("$parent.showExif")),
            ],
        )],
    )
    .radius(8.0)
    .bg("SurfaceMutedBrush");

    let drop_hint = ui_v2::drop_zone(
        "拖入更多照片追加到胶片联系表（支持 JPG / PNG / WebP / HEIC）",
        &[".jpg", ".jpeg", ".png", ".webp", ".heic", ".heif"],
        "drop_photos",
    )
    .height(54.0);

    let grid = ui_v2::repeat("frames", "responsive_grid", frame_card)
        .key_field("id")
        .min_item_width(180.0)
        .gap(10.0)
        .scrollable(true)
        .empty_text("暂未选择照片")
        .grow(1.0);

    let controls = ui_v2::flex_row(
        10.0,
        vec![
            ui_v2::text_input("底片眉题", "sheetTitle").grow(1.0),
            ui_v2::flex_row(
                6.0,
                vec![
                    ui_v2::text_variant("列数", "muted").shrink(0.0),
                    ui_v2::number_input(2.0, 6.0, 1.0, "columns")
                        .width(82.0)
                        .shrink(0.0),
                ],
            ),
            ui_v2::toggle("EXIF", "showExif").shrink(0.0),
            ui_v2::toggle("暗黑胶片", "darkFilm").shrink(0.0),
            ui_v2::button("合成联系表", "primary", "run_contact_sheet")
                .id("run_contact_btn")
                .shrink(0.0)
                .bind("label", PluginUiV2Binding::expr("isBusy ? '合成中…' : '合成联系表'"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在合成复古胶片联系表…")),
                    ],
                ),
        ],
    );

    PluginSurfaceV2Schema::new("contact-sheet-v2", "复古胶片联系表")
        .subtitle("responsive_grid + repeat（$item/$index/$count/$parent）实时预览墙")
        .icon("image")
        .presentation("dialog")
        .size(920, 660)
        .min_size(680, 480)
        .resizable(true)
        .content_padding("14")
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&["sheetTitle", "columns", "showExif", "darkFilm", "frames", "isBusy"])
        .root(ui_v2::flex_col(10.0, vec![controls, drop_hint, grid]))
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
    match req.action_id.as_str() {
        "drop_photos" => {
            let mut frames = req.data_array("frames").map(|a| a.to_vec()).unwrap_or_default();
            let mut added = 0usize;
            if let Some(files) = req.payload_array("files") {
                for f in files {
                    if f.get("isDirectory").and_then(|v| v.as_bool()).unwrap_or(false) {
                        continue;
                    }
                    let Some(path) = f.get("path").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    let name = f.get("name").and_then(|v| v.as_str()).unwrap_or(path);
                    let lower = name.to_lowercase();
                    if ![".jpg", ".jpeg", ".png", ".webp", ".heic", ".heif"]
                        .iter()
                        .any(|ext| lower.ends_with(ext))
                    {
                        continue;
                    }
                    if frames.iter().any(|existing| existing.get("path").and_then(|v| v.as_str()) == Some(path)) {
                        continue;
                    }
                    let exif_str = host::exif_read_typed(path)
                        .map(|e| format_exif_line(&e))
                        .unwrap_or_else(|_| "EXIF N/A".into());
                    frames.push(json!({
                        "id": format!("frame_{}", frames.len()),
                        "path": path,
                        "name": name,
                        "exif": exif_str
                    }));
                    added += 1;
                }
            }
            if added == 0 {
                return Ok(SurfaceV2Patch::new()
                    .toast("未检测到可追加的新图片文件", "error")
                    .build());
            }
            let total = frames.len();
            Ok(SurfaceV2Patch::new()
                .set("frames", json!(frames))
                .set("statusText", json!(format!("已追加 {added} 张照片，共 {total} 张")))
                .toast(format!("已追加 {added} 张照片到胶片联系表"), "success")
                .build())
        }
        "run_slice" => {
            let mut params = req.invocation.parameters.clone().unwrap_or_default();
            if let Some(m) = req.data_str("mode") { params.insert("mode".into(), json!(m)); }
            if let Some(f) = req.data_str("format") { params.insert("format".into(), json!(f)); }
            if let Some(q) = req.data_f64("quality") { params.insert("quality".into(), json!(q.round() as i64)); }
            let mut inv = req.invocation.clone();
            inv.parameters = Some(params);
            let res = execute_slice(&inv)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("statusText", json!(format!("切图完成：{} 张", res.outputs.len())))
                .result(res, true)
                .build())
        }
        "run_contact_sheet" => {
            let mut params = req.invocation.parameters.clone().unwrap_or_default();
            if let Some(t) = req.data_str("sheetTitle") { params.insert("sheetTitle".into(), json!(t)); }
            if let Some(c) = req.data_f64("columns") { params.insert("columns".into(), json!(c.round() as i64)); }
            if let Some(e) = req.data_bool("showExif") { params.insert("showExif".into(), json!(e)); }
            if let Some(d) = req.data_bool("darkFilm") { params.insert("darkFilm".into(), json!(d)); }
            let mut inv = req.invocation.clone();
            inv.parameters = Some(params);
            let res = execute_contact_sheet(&inv)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("statusText", json!("胶片联系表已合成"))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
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
    let quality = inv.param_i64("quality").unwrap_or(95).clamp(50, 100) as i32;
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
            host::canvas_render_typed(&json!({
                "width": info.width,
                "height": info.height,
                "backgroundColor": "#FFFFFFFF",
                "format": format,
                "quality": quality,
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

    let mut sx = 24;
    while sx < canvas_w - 30 {
        layers.push(json!({ "type": "rect", "x": sx, "y": 14, "width": 26, "height": 14, "cornerRadius": 4, "color": hole_c }));
        layers.push(json!({ "type": "rect", "x": sx, "y": canvas_h - 28, "width": 26, "height": 14, "cornerRadius": 4, "color": hole_c }));
        sx += 52;
    }

    layers.push(json!({
        "type": "text", "text": title, "x": margin_x, "y": 46,
        "fontSize": 24, "fontWeight": "bold", "color": title_c, "letterSpacing": 2.0
    }));
    layers.push(json!({
        "type": "text", "text": format!("{} FRAMES", count), "x": canvas_w - margin_x, "y": 50,
        "align": "right", "fontSize": 18, "fontWeight": "semibold", "color": sub_c
    }));

    for (idx, file) in inv.files.iter().enumerate() {
        let r = (idx as i32) / cols;
        let c = (idx as i32) % cols;
        let cx = margin_x + c * (cell_w + gap);
        let cy = header_h + r * (cell_h + gap);
        let name = file.display_name();
        let vpath = file.effective_path();

        layers.push(json!({
            "type": "rect", "x": cx - 4, "y": cy - 4, "width": cell_w + 8, "height": img_h + 8,
            "cornerRadius": 6,
            "color": if dark { "#FF09090B" } else { "#FFFFFFFF" },
            "strokeColor": if dark { "#FF2E2E34" } else { "#FFCBD5E1" },
            "strokeWidth": 1.5
        }));
        layers.push(json!({
            "type": "image", "path": vpath, "x": cx, "y": cy, "width": cell_w, "height": img_h,
            "fit": "cover", "cornerRadius": 4
        }));

        let frame_label = format!("#{:02}  {}", idx + 1, name);
        layers.push(json!({
            "type": "text", "text": frame_label, "x": cx, "y": cy + img_h + 10,
            "fontSize": 15, "fontWeight": "semibold", "color": title_c, "maxWidth": cell_w
        }));

        if show_exif {
            let exif_str = host::exif_read_typed(vpath)
                .map(|e| format_exif_line(&e))
                .unwrap_or_else(|_| "EXIF N/A".into());
            layers.push(json!({
                "type": "text", "text": exif_str, "x": cx, "y": cy + img_h + 32,
                "fontSize": 13, "color": sub_c, "maxWidth": cell_w
            }));
        }
    }

    let out_path = "/work/contact_sheet.jpg";
    host::canvas_render_typed(&json!({
        "width": canvas_w, "height": canvas_h, "backgroundColor": bg,
        "format": "jpg", "quality": 94, "output": out_path, "layers": layers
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

    #[test]
    fn contact_surface_v2_uses_responsive_grid_repeat_parent_and_drop_zone() {
        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "contact-sheet".into(),
            files: vec![
                PluginFile { path: "/in/0/a.jpg".into(), source: "local".into(), is_directory: false, virtual_path: Some("/in/0/a.jpg".into()), file_name: Some("a.jpg".into()) },
                PluginFile { path: "/in/1/b.jpg".into(), source: "local".into(), is_directory: false, virtual_path: Some("/in/1/b.jpg".into()), file_name: Some("b.jpg".into()) },
            ],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        };
        let s = mock_host::with_mock(
            |op, _| match op {
                "exif.read" => Ok(json!({ "width": 4000, "height": 3000, "model": "X-T5", "iso": "200" })),
                _ => Err(format!("unexpected {op}")),
            },
            || build_contact_surface(&inv),
        );
        assert!(validate_surface_v2(&s).is_empty(), "issues: {:?}", validate_surface_v2(&s));
        assert_eq!(s.a2_ui_version, 2);
        let tree_json = serde_json::to_string(&s.root).unwrap();
        assert!(tree_json.contains("responsive_grid"));
        assert!(tree_json.contains("drop_zone"));
        assert!(tree_json.contains("$parent.showExif"));
        assert!(tree_json.contains("$index + 1"));

        let slice_surface = mock_host::with_mock(
            |op, _| match op {
                "image.info" => Ok(json!({ "width": 1200, "height": 1200 })),
                _ => Err(format!("unexpected {op}")),
            },
            || build_slice_surface(&inv),
        );
        assert!(validate_surface_v2(&slice_surface).is_empty(), "issues: {:?}", validate_surface_v2(&slice_surface));

        let drop_upd = mock_host::with_mock(
            |op, _| match op {
                "exif.read" => Ok(json!({ "width": 3000, "height": 2000, "model": "GR III" })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                handle_surface_event_safe(&PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: inv.clone(),
                    surface_id: "contact-sheet-v2".into(),
                    action_id: "drop_photos".into(),
                    node_id: None,
                    event_type: Some("drop".into()),
                    payload: Some(BTreeMap::from([(
                        "files".into(),
                        json!([
                            { "path": "/Users/demo/c.jpg", "name": "c.jpg", "isDirectory": false, "size": 2048 },
                            { "path": "/Users/demo/dir", "name": "dir", "isDirectory": true, "size": 0 }
                        ]),
                    )])),
                    data_model: Some(BTreeMap::from([(
                        "frames".into(),
                        json!([{ "id": "frame_0", "path": "/in/0/a.jpg", "name": "a.jpg", "exif": "X-T5" }]),
                    )])),
                    form_values: None,
                })
            },
        );
        let frames = drop_upd.patch_data.unwrap()["frames"].as_array().unwrap().clone();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1]["name"], "c.jpg");
    }
}
