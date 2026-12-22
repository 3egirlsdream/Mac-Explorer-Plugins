use macexplorer_plugin_sdk::*;
use serde_json::json;
use std::fs;
use std::path::Path;

export_plugin!(handle);

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "preview_open" => {
            let req: PluginPreviewOpenRequest = serde_json::from_slice(req_bytes)
                .map_err(|e| format!("Invalid preview_open request: {e}"))?;
            serde_json::to_vec(&preview_open(&req)?).map_err(|e| e.to_string())
        }
        "preview_render" => {
            let req: PluginPreviewRenderRequest = serde_json::from_slice(req_bytes)
                .map_err(|e| format!("Invalid preview_render request: {e}"))?;
            serde_json::to_vec(&preview_render(&req)?).map_err(|e| e.to_string())
        }
        "preview_close" => {
            let _req: PluginPreviewCloseRequest = serde_json::from_slice(req_bytes)
                .map_err(|e| format!("Invalid preview_close request: {e}"))?;
            serde_json::to_vec(&json!({ "closed": true })).map_err(|e| e.to_string())
        }
        _ => Err(format!("Unsupported preview action: {action}")),
    }
}

fn read_spec(file: &PluginFile) -> Result<String, String> {
    let path = file.effective_path();
    fs::read_to_string(path).map_err(|e| format!("Cannot read preview input {path}: {e}"))
}

fn parse_page_count(content: &str) -> i32 {
    for line in content.lines() {
        if let Some(rest) = line.trim().strip_prefix("PAGES:") {
            if let Ok(n) = rest.trim().parse::<i32>() {
                return n.clamp(1, 50);
            }
        }
    }
    3
}

fn preview_open(req: &PluginPreviewOpenRequest) -> Result<PluginPreviewOpenResult, String> {
    let content = read_spec(&req.file)?;
    if content.contains("MODE:OPEN_FAIL") {
        return Err("Simulated preview_open failure".to_string());
    }
    let page_count = parse_page_count(&content);
    let pages = (0..page_count)
        .map(|index| PluginPreviewPageInfo {
            index,
            width_px: Some(640),
            height_px: Some(480),
            label: Some(format!("Page {}", index + 1)),
        })
        .collect();
    Ok(PluginPreviewOpenResult {
        page_count,
        default_aspect_ratio: Some(4.0 / 3.0),
        pages: Some(pages),
        title: Some(req.file.display_name()),
        supports_zoom: true,
        warnings: None,
    })
}

fn preview_render(req: &PluginPreviewRenderRequest) -> Result<PluginPreviewRenderResult, String> {
    // Fully stateless: reads req.file directly without any in-memory state from preview_open.
    let content = read_spec(&req.file)?;
    if content.contains("MODE:PAGE_FAIL") && req.page_index == 1 {
        return Err("Simulated single-page render failure on page 2".to_string());
    }
    if content.contains("MODE:ESCAPE_PATH") {
        return Ok(PluginPreviewRenderResult {
            path: "/work/.preview-in/secret.mepvw".to_string(),
            width_px: 16,
            height_px: 16,
            format: Some("png".to_string()),
            page_aspect_ratio: Some(1.0),
        });
    }
    if content.contains("MODE:BASE64") {
        return Ok(PluginPreviewRenderResult {
            path: "data:image/png;base64,iVBORw0KGgo=".to_string(),
            width_px: 16,
            height_px: 16,
            format: Some("png".to_string()),
            page_aspect_ratio: Some(1.0),
        });
    }

    let page_count = parse_page_count(&content);
    if req.page_index < 0 || req.page_index >= page_count {
        return Err(format!(
            "Page index {} out of range (0..{})",
            req.page_index, page_count
        ));
    }

    let width = req.target_width_px.clamp(64, 512) as u32;
    let height = req.target_height_px.clamp(64, 384) as u32;
    let png = encode_sample_page_png(width, height, req.page_index as u32);

    fs::create_dir_all(&req.output_dir)
        .map_err(|e| format!("Cannot create output dir {}: {e}", req.output_dir))?;
    let file_name = format!("page-{}.png", req.page_index);
    let out_host = Path::new(&req.output_dir).join(&file_name);
    fs::write(&out_host, &png)
        .map_err(|e| format!("Cannot write preview PNG {}: {e}", out_host.display()))?;

    let virtual_out = format!(
        "{}/{}",
        req.output_dir.trim_end_matches('/'),
        file_name
    );
    Ok(PluginPreviewRenderResult {
        path: virtual_out,
        width_px: width as i32,
        height_px: height as i32,
        format: Some("png".to_string()),
        page_aspect_ratio: Some(width as f64 / height as f64),
    })
}

fn encode_sample_page_png(width: u32, height: u32, page_index: u32) -> Vec<u8> {
    let palettes: &[(u8, u8, u8)] = &[
        (37, 99, 235),
        (5, 150, 105),
        (217, 119, 6),
        (124, 58, 237),
    ];
    let (ar, ag, ab) = palettes[(page_index as usize) % palettes.len()];

    let row_bytes = 1 + (width as usize) * 4;
    let mut raw = Vec::with_capacity(row_bytes * height as usize);
    let border = 8u32;
    let band_h = (height / 5).max(16);
    for y in 0..height {
        raw.push(0); // filter type None
        for x in 0..width {
            let is_border = x < border || y < border || x >= width - border || y >= height - border;
            let is_header = y >= border && y < border + band_h;
            let is_stripe = ((x + y + page_index * 17) / 24) % 2 == 0;
            let (r, g, b) = if is_border || is_header {
                (ar, ag, ab)
            } else if is_stripe {
                (244, 246, 250)
            } else {
                (255, 255, 255)
            };
            raw.push(r);
            raw.push(g);
            raw.push(b);
            raw.push(255);
        }
    }

    let zlib = zlib_stored(&raw);
    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    write_chunk(&mut out, b"IHDR", &ihdr);
    write_chunk(&mut out, b"IDAT", &zlib);
    write_chunk(&mut out, b"IEND", &[]);
    out
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + (data.len() / 65535 + 1) * 5 + 6);
    out.push(0x78);
    out.push(0x01);
    let chunks: Vec<&[u8]> = if data.is_empty() {
        vec![&[]]
    } else {
        data.chunks(65535).collect()
    };
    for (i, chunk) in chunks.iter().enumerate() {
        let is_last = i + 1 == chunks.len();
        out.push(if is_last { 0x01 } else { 0x00 });
        let len = chunk.len() as u16;
        let nlen = !len;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&nlen.to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    let (mut s1, mut s2) = (1u32, 0u32);
    for &b in data {
        s1 = (s1 + b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    (s2 << 16) | s1
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn write_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let mut buf = Vec::with_capacity(4 + data.len());
    buf.extend_from_slice(chunk_type);
    buf.extend_from_slice(data);
    out.extend_from_slice(&crc32(&buf).to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mepvw-test-{label}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn stateless_render_works_without_prior_open_and_produces_png() {
        let dir = temp_dir("ok");
        let input = dir.join("demo.mepvw");
        fs::write(&input, "PAGES:4\nhello preview").unwrap();
        let out_dir = dir.join("out");

        let file = PluginFile {
            path: input.to_string_lossy().to_string(),
            source: "local".to_string(),
            is_directory: false,
            virtual_path: Some(input.to_string_lossy().to_string()),
            file_name: Some("demo.mepvw".to_string()),
        };

        let render = preview_render(&PluginPreviewRenderRequest {
            session_id: "s1".to_string(),
            provider_id: "mepvw-preview".to_string(),
            file,
            page_index: 2,
            target_width_px: 128,
            target_height_px: 96,
            scale_factor: 1.0,
            output_dir: out_dir.to_string_lossy().to_string(),
            render_seq: 1,
            culture: "zh-CN".to_string(),
        })
        .unwrap();

        let bytes = fs::read(&render.path).unwrap();
        assert!(bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
        assert_eq!(render.width_px, 128);
        assert_eq!(render.height_px, 96);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failure_and_security_modes_trigger_expected_responses() {
        let dir = temp_dir("modes");
        let fail_open = dir.join("open-fail.mepvw");
        fs::write(&fail_open, "MODE:OPEN_FAIL").unwrap();
        let err = preview_open(&PluginPreviewOpenRequest {
            session_id: "s2".to_string(),
            provider_id: "mepvw-preview".to_string(),
            file: PluginFile {
                path: fail_open.to_string_lossy().to_string(),
                source: "local".to_string(),
                is_directory: false,
                virtual_path: Some(fail_open.to_string_lossy().to_string()),
                file_name: Some("open-fail.mepvw".to_string()),
            },
            viewport_width_px: 200,
            viewport_height_px: 200,
            scale_factor: 1.0,
            culture: "en".to_string(),
        })
        .unwrap_err();
        assert!(err.contains("open failure"));

        let escape_file = dir.join("escape.mepvw");
        fs::write(&escape_file, "MODE:ESCAPE_PATH").unwrap();
        let esc = preview_render(&PluginPreviewRenderRequest {
            session_id: "s3".to_string(),
            provider_id: "mepvw-preview".to_string(),
            file: PluginFile {
                path: escape_file.to_string_lossy().to_string(),
                source: "local".to_string(),
                is_directory: false,
                virtual_path: Some(escape_file.to_string_lossy().to_string()),
                file_name: Some("escape.mepvw".to_string()),
            },
            page_index: 0,
            target_width_px: 64,
            target_height_px: 64,
            scale_factor: 1.0,
            output_dir: dir.join("out").to_string_lossy().to_string(),
            render_seq: 1,
            culture: "en".to_string(),
        })
        .unwrap();
        assert_eq!(esc.path, "/work/.preview-in/secret.mepvw");

        let _ = fs::remove_dir_all(&dir);
    }
}
