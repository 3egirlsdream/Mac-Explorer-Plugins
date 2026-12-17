use flate2::{write::ZlibEncoder, Compression};
use macexplorer_plugin_sdk::*;
use serde_json::json;
use std::fs::{self, File};
use std::io::Write;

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
            title: "生成视频剧情缩略图墙".into(),
            subtitle: Some(format!("已选中 {} 个视频，将采样关键帧拼成单张总览大图。", inv.files.len())),
            submit_label: Some("生成剧情墙".into()),
            fields: vec![
                PluginFormField {
                    id: "grid".into(),
                    field_type: "segmented".into(),
                    label: "网格布局".into(),
                    default: Some(json!("3x3")),
                    options: Some(vec![
                        PluginSelectOption { value: "2x2".into(), label: "2×2（4 帧）".into(), description: None },
                        PluginSelectOption { value: "3x3".into(), label: "3×3（9 帧）".into(), description: None },
                        PluginSelectOption { value: "4x4".into(), label: "4×4（16 帧）".into(), description: None },
                    ]),
                    ..Default::default()
                },
                PluginFormField { id: "maxSeconds".into(), field_type: "number".into(), label: "采样时长范围".into(), default: Some(json!(20)), min: Some(4.0), max: Some(60.0), step: Some(2.0), suffix: Some("秒".into()), ..Default::default() },
                PluginFormField { id: "darkBg".into(), field_type: "toggle".into(), label: "暗黑影院底色".into(), default: Some(json!(true)), ..Default::default() },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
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

fn extract_frames_from_gif(gif_path: &str, count: usize, prefix: &str) -> Result<Vec<(String, String)>, String> {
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
        let path = format!("/work/{prefix}_f{slot:02}.png");
        let png = encode_rgba_png(width, height, rgba);
        fs::write(&path, png).map_err(|e| e.to_string())?;
        out.push((path, ts));
    }
    Ok(out)
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let grid = inv.param_str("grid").unwrap_or("3x3");
    let max_sec = inv.param_i64("maxSeconds").unwrap_or(20).clamp(4, 60);
    let dark = inv.param_bool("darkBg").unwrap_or(true);
    let (cols, rows) = match grid {
        "2x2" => (2i32, 2i32),
        "4x4" => (4i32, 4i32),
        _ => (3i32, 3i32),
    };
    let target_frames = (cols * rows) as usize;

    let mut outputs = Vec::new();
    let mut warnings = Vec::new();

    for (vidx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        report_progress(&PluginProgress {
            message: format!("正在采样视频帧：{name}…"),
            percent: Some(30.0),
            show_in_task_panel: true,
            task_title: Some("生成视频剧情缩略图墙".into()),
        });

        // Try sampling multi-frame sequence via GIF first; fallback to VideoFramePng cover if unavailable
        let frames: Vec<(String, String)> = match host::media_convert(&json!({
            "input": file.effective_path(),
            "format": "Gif",
            "workSubdir": format!("vid_gif_{vidx}"),
            "options": {
                "gifFps": 2,
                "gifMaxWidth": 480,
                "gifMaxSeconds": max_sec
            }
        })) {
            Ok(res) => {
                let gif_path = res.get("outputPath").and_then(|v| v.as_str()).unwrap_or("");
                match extract_frames_from_gif(gif_path, target_frames, &format!("v{vidx}")) {
                    Ok(f) => f,
                    Err(e) => {
                        warnings.push(format!("{name} 多帧采样回退单帧封面：{e}"));
                        let cover = host::media_convert(&json!({
                            "input": file.effective_path(),
                            "format": "VideoFramePng",
                            "workSubdir": format!("vid_cover_{vidx}")
                        }))?;
                        let cp = cover.get("outputPath").and_then(|v| v.as_str()).ok_or("抽帧失败")?.to_string();
                        vec![(cp, "00:00".into()); target_frames]
                    }
                }
            }
            Err(e) => {
                warnings.push(format!("{name} GIF 采样失败，改用封面帧：{e}"));
                let cover = host::media_convert(&json!({
                    "input": file.effective_path(),
                    "format": "VideoFramePng",
                    "workSubdir": format!("vid_cover_{vidx}")
                }))?;
                let cp = cover.get("outputPath").and_then(|v| v.as_str()).ok_or("抽帧失败")?.to_string();
                vec![(cp, "00:00".into()); target_frames]
            }
        };

        let cell_w = 400;
        let cell_h = 225;
        let gap = 16;
        let margin = 36;
        let header_h = 74;
        let canvas_w = margin * 2 + cols * cell_w + (cols - 1) * gap;
        let canvas_h = header_h + rows * cell_h + (rows - 1) * gap + margin;
        let bg = if dark { "#FF111318" } else { "#FFF8FAFC" };
        let fg = if dark { "#FFF8FAFC" } else { "#FF0F172A" };
        let muted = if dark { "#FF94A3B8" } else { "#FF64748B" };

        let mut layers = vec![
            json!({ "type": "rect", "x": 0, "y": 0, "width": canvas_w, "height": canvas_h, "color": bg }),
            json!({ "type": "text", "text": name, "x": margin, "y": 22, "fontSize": 22, "fontWeight": "bold", "color": fg, "maxWidth": canvas_w - margin * 2 - 220 }),
            json!({ "type": "text", "text": format!("{grid} · {} FRAMES", frames.len()), "x": canvas_w - margin, "y": 26, "align": "right", "fontSize": 16, "fontWeight": "semibold", "color": muted }),
        ];

        for (i, (fpath, ts)) in frames.iter().enumerate() {
            let r = (i as i32) / cols;
            let c = (i as i32) % cols;
            let x = margin + c * (cell_w + gap);
            let y = header_h + r * (cell_h + gap);
            layers.push(json!({
                "type": "image", "path": fpath, "x": x, "y": y, "width": cell_w, "height": cell_h,
                "fit": "cover", "cornerRadius": 8
            }));
            layers.push(json!({
                "type": "rect", "x": x + cell_w - 72, "y": y + cell_h - 28, "width": 64, "height": 22,
                "cornerRadius": 5, "color": "#B3000000"
            }));
            layers.push(json!({
                "type": "text", "text": ts, "x": x + cell_w - 40, "y": y + cell_h - 24,
                "align": "center", "fontSize": 13, "fontWeight": "semibold", "color": "#FFFFFFFF"
            }));
        }

        let out_path = format!("/work/sheet_{vidx}.jpg");
        host::canvas_render(&json!({
            "width": canvas_w, "height": canvas_h, "backgroundColor": bg,
            "format": "jpg", "quality": 92, "output": out_path, "layers": layers
        }))?;

        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{stem}_sheet_{grid}.jpg"),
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
    fn sample_indices_spreads_evenly_and_png_has_magic() {
        assert_eq!(sample_indices(20, 4), vec![0, 6, 12, 19]);
        let png = encode_rgba_png(2, 2, &[255u8; 16]);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }
}
