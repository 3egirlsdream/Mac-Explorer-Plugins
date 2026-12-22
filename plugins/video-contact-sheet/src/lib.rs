use flate2::{write::ZlibEncoder, Compression};
use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;

export_plugin!(handle);

const SHEET_CANVAS_ID: &str = "video_sheet_canvas";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SheetOptions {
    cols: i32,
    rows: i32,
    max_sec: i64,
    dark: bool,
    show_timestamps: bool,
    corner_radius: i32,
    watermark_text: String,
    enable_watermark: bool,
    grayscale: bool,
    warmth: f64,
    contrast: f64,
    vignette: f64,
    flip_x: bool,
    radial_blur: bool,
}

impl Default for SheetOptions {
    fn default() -> Self {
        Self {
            cols: 3,
            rows: 3,
            max_sec: 20,
            dark: true,
            show_timestamps: true,
            corner_radius: 8,
            watermark_text: "Mac Explorer".into(),
            enable_watermark: false,
            grayscale: false,
            warmth: 0.0,
            contrast: 0.0,
            vignette: 0.0,
            flip_x: false,
            radial_blur: false,
        }
    }
}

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

pub fn encode_rgba_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((w as usize * 4 + 1) * h as usize);
    let stride = w as usize * 4;
    for y in 0..h as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(&raw).unwrap();
    let compressed = enc.finish().unwrap();

    fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut h = crc32fast::Hasher::new();
        h.update(tag);
        h.update(data);
        out.extend_from_slice(&h.finalize().to_be_bytes());
    }

    let mut png = Vec::from(&b"\x89PNG\r\n\x1a\n"[..]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &compressed);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

pub fn sample_indices(total: usize, target: usize) -> Vec<usize> {
    if total == 0 || target == 0 {
        return Vec::new();
    }
    if total == 1 {
        return vec![0; target];
    }
    (0..target)
        .map(|i| {
            let num = i * (total - 1);
            let den = (target - 1).max(1);
            (num / den).min(total - 1)
        })
        .collect()
}

fn cache_file(work_dir: &str, vidx: usize) -> String {
    format!("{}/v{vidx}_frames.json", work_dir.trim_end_matches('/'))
}

fn extract_frames_from_gif(gif_path: &str, work_dir: &str, count: usize, prefix: &str) -> Result<Vec<(String, String)>, String> {
    let file = File::open(gif_path).map_err(|e| format!("打开采样帧失败：{e}"))?;
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts.read_info(file).map_err(|e| format!("解码 GIF 失败：{e}"))?;
    let width = decoder.width() as u32;
    let height = decoder.height() as u32;
    let mut canvas = vec![0u8; (width * height * 4) as usize];
    let mut all_frames: Vec<(Vec<u8>, u64)> = Vec::new();
    let mut elapsed_cs: u64 = 0;

    while let Some(frame) = decoder.read_next_frame().map_err(|e| format!("读取帧失败：{e}"))? {
        let fx = frame.left as u32;
        let fy = frame.top as u32;
        let fw = frame.width as u32;
        let fh = frame.height as u32;
        for row in 0..fh {
            for col in 0..fw {
                let src_i = ((row * fw + col) * 4) as usize;
                let a = frame.buffer[src_i + 3];
                if a > 0 && fx + col < width && fy + row < height {
                    let dst_i = (((fy + row) * width + (fx + col)) * 4) as usize;
                    canvas[dst_i..dst_i + 4].copy_from_slice(&frame.buffer[src_i..src_i + 4]);
                }
            }
        }
        all_frames.push((canvas.clone(), elapsed_cs));
        elapsed_cs += (frame.delay as u64).max(10);
    }

    if all_frames.is_empty() {
        return Err("未解码到任何视频帧".into());
    }

    let picks = sample_indices(all_frames.len(), count);
    let mut out = Vec::new();
    for (slot, frame_idx) in picks.into_iter().enumerate() {
        let (ref rgba, cs) = all_frames[frame_idx];
        let secs = cs / 100;
        let ts = format!("{:02}:{:02}", secs / 60, secs % 60);
        let path = format!("{}/{prefix}_f{slot:02}.png", work_dir.trim_end_matches('/'));
        let png = encode_rgba_png(width, height, rgba);
        fs::write(&path, png).map_err(|e| e.to_string())?;
        out.push((path, ts));
    }
    Ok(out)
}

fn sample_video_frames(file: &PluginFile, work_dir: &str, vidx: usize, max_sec: i64, count: usize) -> (Vec<(String, String)>, Option<String>) {
    let name = file.display_name();
    match host::media_convert(&json!({
        "input": file.effective_path(),
        "format": "Gif",
        "workSubdir": format!("vid_gif_{vidx}"),
        "options": {
            "gifFps": 2,
            "gifMaxWidth": 420,
            "gifMaxSeconds": max_sec.clamp(4, 60)
        }
    })) {
        Ok(res) => {
            let gif_path = res.get("outputPath").and_then(|v| v.as_str()).unwrap_or("");
            match extract_frames_from_gif(gif_path, work_dir, count, &format!("v{vidx}")) {
                Ok(f) => {
                    let _ = fs::write(cache_file(work_dir, vidx), serde_json::to_string(&f).unwrap_or_default());
                    (f, None)
                }
                Err(e) => fallback_cover(file, work_dir, vidx, count, format!("{name} 多帧采样回退封面：{e}")),
            }
        }
        Err(e) => fallback_cover(file, work_dir, vidx, count, format!("{name} GIF 采样失败，改用封面帧：{e}")),
    }
}

fn fallback_cover(file: &PluginFile, work_dir: &str, vidx: usize, count: usize, reason: String) -> (Vec<(String, String)>, Option<String>) {
    if let Ok(cover) = host::media_convert(&json!({
        "input": file.effective_path(),
        "format": "VideoFramePng",
        "workSubdir": format!("vid_cover_{vidx}")
    })) {
        if let Some(cp) = cover.get("outputPath").and_then(|v| v.as_str()) {
            let f = vec![(cp.to_string(), "00:00".to_string()); count];
            let _ = fs::write(cache_file(work_dir, vidx), serde_json::to_string(&f).unwrap_or_default());
            return (f, Some(reason));
        }
    }
    (Vec::new(), Some(reason))
}

fn load_cached_frames(work_dir: &str, vidx: usize) -> Option<Vec<(String, String)>> {
    let raw = fs::read_to_string(cache_file(work_dir, vidx)).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn build_sheet_spec(title: &str, frames: &[(String, String)], opts: &SheetOptions) -> (i32, i32, &'static str, Vec<Value>) {
    let cols = opts.cols.clamp(2, 6);
    let rows = opts.rows.clamp(2, 6);
    let target = (cols * rows) as usize;
    let cell_w = 400;
    let cell_h = 225;
    let gap = 16;
    let margin = 36;
    let header_h = 74;
    let canvas_w = margin * 2 + cols * cell_w + (cols - 1) * gap;
    let canvas_h = header_h + rows * cell_h + (rows - 1) * gap + margin;
    let bg = if opts.dark { "#FF111318" } else { "#FFF8FAFC" };
    let fg = if opts.dark { "#FFF8FAFC" } else { "#FF0F172A" };
    let muted = if opts.dark { "#FF94A3B8" } else { "#FF64748B" };
    let placeholder_bg = if opts.dark { "#FF1E293B" } else { "#FFE2E8F0" };

    let mut layers = vec![
        json!({ "type": "rect", "x": 0, "y": 0, "width": canvas_w, "height": canvas_h, "color": bg }),
        json!({ "type": "text", "text": title, "x": margin, "y": 22, "fontSize": 22, "fontWeight": "bold", "color": fg, "maxWidth": canvas_w - margin * 2 - 220 }),
        json!({ "type": "text", "text": format!("{cols}×{rows} · {target} FRAMES"), "x": canvas_w - margin, "y": 26, "align": "right", "fontSize": 16, "fontWeight": "semibold", "color": muted }),
    ];

    let has_tone = opts.grayscale || opts.warmth.abs() > 0.01 || opts.contrast.abs() > 0.01 || opts.vignette > 0.01;
    let picks = if frames.is_empty() { Vec::new() } else { sample_indices(frames.len(), target) };

    for i in 0..target {
        let r = (i as i32) / cols;
        let c = (i as i32) % cols;
        let x = margin + c * (cell_w + gap);
        let y = header_h + r * (cell_h + gap);
        if let Some(&fi) = picks.get(i) {
            let (ref fpath, ref ts) = frames[fi];
            let mut img = json!({
                "type": "image",
                "path": fpath,
                "x": x, "y": y, "width": cell_w, "height": cell_h,
                "fit": "cover",
                "cornerRadius": opts.corner_radius.clamp(0, 24),
                "flipX": opts.flip_x,
            });
            if has_tone {
                img["tone"] = json!({
                    "grayscale": opts.grayscale,
                    "warmth": opts.warmth.clamp(-1.0, 1.0),
                    "contrast": opts.contrast.clamp(-1.0, 1.0),
                    "vignette": opts.vignette.clamp(0.0, 1.0),
                });
            }
            if opts.radial_blur {
                img["blurMask"] = json!({
                    "type": "radial",
                    "startOffset": 0.55,
                    "endOffset": 1.0,
                    "invert": false
                });
            }
            layers.push(img);
            if opts.show_timestamps {
                layers.push(json!({
                    "type": "rect", "x": x + cell_w - 72, "y": y + cell_h - 28, "width": 64, "height": 22,
                    "cornerRadius": 5, "color": "#B3000000"
                }));
                layers.push(json!({
                    "type": "text", "text": ts, "x": x + cell_w - 40, "y": y + cell_h - 24,
                    "align": "center", "fontSize": 13, "fontWeight": "semibold", "color": "#FFFFFFFF"
                }));
            }
        } else {
            layers.push(json!({
                "type": "rect", "x": x, "y": y, "width": cell_w, "height": cell_h,
                "cornerRadius": opts.corner_radius.clamp(0, 24), "color": placeholder_bg
            }));
            layers.push(json!({
                "type": "text", "text": format!("#{}", i + 1),
                "x": x + cell_w / 2, "y": y + cell_h / 2 - 8,
                "align": "center", "fontSize": 18, "fontWeight": "semibold", "color": muted
            }));
        }
    }

    if opts.enable_watermark && !opts.watermark_text.trim().is_empty() {
        layers.push(json!({
            "type": "text",
            "text": opts.watermark_text.trim(),
            "x": canvas_w / 2, "y": canvas_h / 2,
            "align": "center", "anchor": "center",
            "fontSize": 32, "fontWeight": "semibold",
            "color": if opts.dark { "#33FFFFFF" } else { "#2A0F172A" },
            "rotation": -22.0,
            "tile": ui_v2::canvas_tile(340.0, 220.0, Some(170.0), Some(0.0), Some(-22.0))
        }));
    }

    (canvas_w, canvas_h, bg, layers)
}

fn build_canvas_node(title: &str, frames: &[(String, String)], opts: &SheetOptions) -> PluginUiV2Node {
    let (w, h, bg, layers) = build_sheet_spec(title, frames, opts);
    ui_v2::canvas(w, h, bg, layers)
        .id(SHEET_CANVAS_ID)
        .grow(1.0)
}

fn opts_from_data(req: &PluginSurfaceV2EventRequest) -> SheetOptions {
    SheetOptions {
        cols: req.data_f64("cols").unwrap_or(3.0).round().clamp(2.0, 6.0) as i32,
        rows: req.data_f64("rows").unwrap_or(3.0).round().clamp(2.0, 6.0) as i32,
        max_sec: req.data_f64("maxSeconds").unwrap_or(20.0).round().clamp(4.0, 60.0) as i64,
        dark: req.data_str("theme").unwrap_or("dark") == "dark",
        show_timestamps: req.data_bool("showTimestamps").unwrap_or(true),
        corner_radius: req.data_f64("cornerRadius").unwrap_or(8.0).round().clamp(0.0, 24.0) as i32,
        watermark_text: req.data_str("watermarkText").unwrap_or("Mac Explorer").to_string(),
        enable_watermark: req.data_bool("enableWatermark").unwrap_or(false),
        grayscale: req.data_bool("grayscale").unwrap_or(false),
        warmth: req.data_f64("warmth").unwrap_or(0.0) / 100.0,
        contrast: req.data_f64("contrast").unwrap_or(0.0) / 100.0,
        vignette: req.data_f64("vignette").unwrap_or(0.0) / 100.0,
        flip_x: req.data_bool("flipX").unwrap_or(false),
        radial_blur: req.data_bool("radialBlur").unwrap_or(false),
    }
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let first = inv.files.first().ok_or("未选择视频文件")?;
    let opts = SheetOptions::default();
    let (frames, warn) = sample_video_frames(first, &inv.work_directory, 0, opts.max_sec, 16);

    let mut dm = BTreeMap::new();
    dm.insert("currentIdx".into(), json!(0));
    dm.insert("fileCount".into(), json!(inv.files.len()));
    dm.insert("currentName".into(), json!(first.display_name()));
    dm.insert("cols".into(), json!(opts.cols));
    dm.insert("rows".into(), json!(opts.rows));
    dm.insert("maxSeconds".into(), json!(opts.max_sec));
    dm.insert("theme".into(), json!("dark"));
    dm.insert("showTimestamps".into(), json!(true));
    dm.insert("cornerRadius".into(), json!(opts.corner_radius));
    dm.insert("watermarkText".into(), json!(opts.watermark_text));
    dm.insert("enableWatermark".into(), json!(false));
    dm.insert("grayscale".into(), json!(false));
    dm.insert("warmth".into(), json!(0.0));
    dm.insert("contrast".into(), json!(0.0));
    dm.insert("vignette".into(), json!(0.0));
    dm.insert("flipX".into(), json!(false));
    dm.insert("radialBlur".into(), json!(false));
    dm.insert("isBusy".into(), json!(false));
    dm.insert(
        "statusText".into(),
        json!(warn.unwrap_or_else(|| format!("已采样 {} 帧 · 调节参数可实时刷新预览墙", frames.len()))),
    );

    let left_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,*"),
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("", "section").grow(1.0).bind("text", PluginUiV2Binding::path("currentName")),
                    ui_v2::badge("", "accent")
                        .bind("text", PluginUiV2Binding::expr("concat(string(round(cols)), '×', string(round(rows)))")),
                    ui_v2::button("上一个", "ghost", "prev_video").visible(PluginUiV2Binding::gt("fileCount", 1.0)),
                    ui_v2::button("下一个", "ghost", "next_video").visible(PluginUiV2Binding::gt("fileCount", 1.0)),
                ],
            )])
            .row(0)
            .padding("12,8"),
            build_canvas_node(&first.display_name(), &frames, &opts).row(1).margin("12"),
        ],
    )]);

    let quick_grids = ui_v2::flex_row(
        6.0,
        vec![
            ui_v2::local_button("2×2", "secondary", vec![PluginLocalAction::set("cols", json!(2)), PluginLocalAction::set("rows", json!(2))])
                .on("click", "refresh_preview").grow(1.0),
            ui_v2::local_button("3×3", "secondary", vec![PluginLocalAction::set("cols", json!(3)), PluginLocalAction::set("rows", json!(3))])
                .on("click", "refresh_preview").grow(1.0),
            ui_v2::local_button("4×4", "secondary", vec![PluginLocalAction::set("cols", json!(4)), PluginLocalAction::set("rows", json!(4))])
                .on("click", "refresh_preview").grow(1.0),
        ],
    );

    let right_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::scroll(vec![ui_v2::flex_col(
                8.0,
                vec![
                    ui_v2::text_variant("网格与采样", "section"),
                    quick_grids,
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("列数", "muted").width(52.0),
                            ui_v2::number_input(2.0, 6.0, 1.0, "cols").width(96.0).on("change", "refresh_preview"),
                            ui_v2::text_variant("行数", "muted").width(40.0),
                            ui_v2::number_input(2.0, 6.0, 1.0, "rows").width(96.0).on("change", "refresh_preview"),
                        ],
                    ),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("采样范围", "muted").grow(1.0),
                            ui_v2::number_input(4.0, 60.0, 2.0, "maxSeconds").suffix("秒").width(106.0),
                            ui_v2::button("重采", "secondary", "resample"),
                        ],
                    ),
                    ui_v2::divider(false),
                    ui_v2::text_variant("样式与水印", "section"),
                    ui_v2::segmented_stretch(
                        vec![
                            json!({ "value": "dark", "label": "暗黑影院" }),
                            json!({ "value": "light", "label": "极简浅色" }),
                        ],
                        "theme",
                    )
                    .on("change", "refresh_preview"),
                    ui_v2::toggle("显示时间码角标", "showTimestamps").on("change", "refresh_preview"),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("画面圆角", "muted").grow(1.0),
                            ui_v2::number_input(0.0, 24.0, 2.0, "cornerRadius").suffix("px").width(104.0).on("change", "refresh_preview"),
                        ],
                    ),
                    ui_v2::toggle("斜向平铺水印", "enableWatermark").on("change", "refresh_preview"),
                    ui_v2::text_input("水印文字…", "watermarkText").on("change", "refresh_preview"),
                    ui_v2::divider(false),
                    ui_v2::text_variant("画面调色与特效（SDK 3.2.0）", "section"),
                    ui_v2::toggle("黑白胶片（grayscale）", "grayscale").on("change", "refresh_preview"),
                    ui_v2::toggle("水平镜像（flipX）", "flipX").on("change", "refresh_preview"),
                    ui_v2::toggle("径向虚化（blurMask）", "radialBlur").on("change", "refresh_preview"),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("暖度", "muted").width(46.0),
                            ui_v2::slider(-100.0, 100.0, 5.0, "warmth").grow(1.0).on("change", "refresh_preview"),
                        ],
                    ),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("对比度", "muted").width(46.0),
                            ui_v2::slider(-100.0, 100.0, 5.0, "contrast").grow(1.0).on("change", "refresh_preview"),
                        ],
                    ),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("暗角", "muted").width(46.0),
                            ui_v2::slider(0.0, 100.0, 5.0, "vignette").grow(1.0).on("change", "refresh_preview"),
                        ],
                    ),
                ],
            )
            .padding("12")])
            .row(0),
            ui_v2::pane_footer(vec![ui_v2::button("生成剧情缩略图墙", "primary", "export_sheets")
                .bind("label", PluginUiV2Binding::expr("isBusy ? '正在合成导出…' : (fileCount > 1 ? concat('批量导出 ', string(fileCount), ' 张剧情墙') : '生成剧情缩略图墙')"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在渲染高清视频剧情缩略图墙…")),
                    ],
                )
                .align_h("stretch")])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let schema = PluginSurfaceV2Schema::new("video-sheet-v2", "视频剧情缩略图墙")
        .subtitle(format!("已选 {} 个视频 · 实时预览与调色合成", inv.files.len()))
        .icon("video")
        .presentation("dialog")
        .size(1120, 740)
        .min_size(840, 560)
        .resizable(true)
        .show_title_bar_divider(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "currentIdx", "cols", "rows", "maxSeconds", "theme", "showTimestamps",
            "cornerRadius", "watermarkText", "enableWatermark", "grayscale",
            "warmth", "contrast", "vignette", "flipX", "radialBlur", "isBusy",
        ])
        .root(ui_v2::workspace_split(&["*", "332"], &[400.0, 300.0], vec![left_pane, right_pane]));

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
    let inv = &req.invocation;
    let total = inv.files.len().max(1);
    let idx = req.data_i64("currentIdx").unwrap_or(0).clamp(0, (total - 1) as i64) as usize;
    let opts = opts_from_data(req);

    match req.action_id.as_str() {
        "prev_video" | "next_video" => {
            let next = if req.action_id == "prev_video" { (idx + total - 1) % total } else { (idx + 1) % total };
            let file = &inv.files[next];
            let frames = load_cached_frames(&inv.work_directory, next)
                .unwrap_or_else(|| sample_video_frames(file, &inv.work_directory, next, opts.max_sec, 16).0);
            Ok(SurfaceV2Patch::new()
                .set("currentIdx", json!(next))
                .set("currentName", json!(file.display_name()))
                .replace_node(SHEET_CANVAS_ID, build_canvas_node(&file.display_name(), &frames, &opts))
                .build())
        }
        "resample" => {
            let file = &inv.files[idx];
            let (frames, warn) = sample_video_frames(file, &inv.work_directory, idx, opts.max_sec, (opts.cols * opts.rows).max(16) as usize);
            Ok(SurfaceV2Patch::new()
                .replace_node(SHEET_CANVAS_ID, build_canvas_node(&file.display_name(), &frames, &opts))
                .set("statusText", json!(warn.unwrap_or_else(|| format!("已按 {} 秒范围重新采样 {} 帧", opts.max_sec, frames.len()))))
                .build())
        }
        "refresh_preview" => {
            let file = &inv.files[idx];
            let frames = load_cached_frames(&inv.work_directory, idx).unwrap_or_default();
            Ok(SurfaceV2Patch::new()
                .replace_node(SHEET_CANVAS_ID, build_canvas_node(&file.display_name(), &frames, &opts))
                .build())
        }
        "export_sheets" => {
            let res = render_all_sheets(inv, &opts)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let grid = inv.param_str("grid").unwrap_or("3x3");
    let (cols, rows) = match grid {
        "2x2" => (2, 2),
        "4x4" => (4, 4),
        _ => (3, 3),
    };
    let opts = SheetOptions {
        cols,
        rows,
        max_sec: inv.param_i64("maxSeconds").unwrap_or(20).clamp(4, 60),
        dark: inv.param_bool("darkBg").unwrap_or(true),
        ..Default::default()
    };
    render_all_sheets(inv, &opts)
}

fn render_all_sheets(inv: &PluginInvocation, opts: &SheetOptions) -> Result<PluginResult, String> {
    let target_frames = (opts.cols.clamp(2, 6) * opts.rows.clamp(2, 6)) as usize;
    let mut outputs = Vec::new();
    let mut warnings = Vec::new();

    for (vidx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        report_progress(&PluginProgress {
            message: format!("正在采样并合成视频帧：{name}…"),
            percent: Some(((vidx + 1) as f64) * 100.0 / (inv.files.len().max(1) as f64)),
            show_in_task_panel: true,
            task_title: Some("生成视频剧情缩略图墙".into()),
        });

        let frames = match load_cached_frames(&inv.work_directory, vidx) {
            Some(f) if !f.is_empty() => f,
            _ => {
                let (f, w) = sample_video_frames(file, &inv.work_directory, vidx, opts.max_sec, target_frames);
                if let Some(msg) = w {
                    warnings.push(msg);
                }
                if f.is_empty() {
                    return Err(format!("未能从 {name} 提取任何视频帧"));
                }
                f
            }
        };

        let (canvas_w, canvas_h, bg, layers) = build_sheet_spec(&name, &frames, opts);
        let out_path = format!("{}/sheet_{vidx}.jpg", inv.work_directory.trim_end_matches('/'));
        host::canvas_render_typed(&json!({
            "width": canvas_w,
            "height": canvas_h,
            "backgroundColor": bg,
            "format": "jpg",
            "quality": 92,
            "output": out_path,
            "layers": layers
        }))?;

        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{stem}_sheet_{}x{}.jpg", opts.cols, opts.rows),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
    }

    Ok(PluginResult {
        notification: Some(format!("已生成 {} 张视频剧情缩略图墙", outputs.len())),
        outputs,
        warnings,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_indices_png_and_surface_v2_tone_work() {
        assert_eq!(sample_indices(20, 4), vec![0, 6, 12, 19]);
        let png = encode_rgba_png(2, 2, &[255u8; 16]);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "make-sheet".into(),
            files: vec![PluginFile {
                path: "/in/0/clip.mp4".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/clip.mp4".into()),
                file_name: Some("clip.mp4".into()),
            }],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        };

        mock_host::with_mock(
            |op, _| match op {
                "media.convert" => Ok(json!({ "outputPath": "/work/cover.png" })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
                let issues = validate_surface_v2(&s);
                assert!(issues.is_empty(), "issues: {issues:?}");

                let opts = SheetOptions {
                    grayscale: true,
                    warmth: 0.4,
                    contrast: 0.2,
                    vignette: 0.5,
                    flip_x: true,
                    radial_blur: true,
                    enable_watermark: true,
                    ..Default::default()
                };
                let (_, _, _, layers) = build_sheet_spec("clip.mp4", &[("/work/f0.png".into(), "00:01".into())], &opts);
                let img = layers.iter().find(|l| l["type"] == "image").unwrap();
                assert_eq!(img["flipX"], json!(true));
                assert_eq!(img["tone"]["grayscale"], json!(true));
                assert_eq!(img["blurMask"]["type"], json!("radial"));
                assert!(layers.iter().any(|l| l.get("tile").map(|t| t.is_object()).unwrap_or(false)));
            },
        );
    }
}
