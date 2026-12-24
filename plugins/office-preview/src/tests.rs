use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};

use crate::excel_engine::{build_sheet_window, column_letter, format_float_clean, parse_cell_range, parse_workbook, DEFAULT_COL_WINDOW_SIZE};
use crate::ppt_engine::parse_presentation;
use crate::ui::common::error_surface;
use crate::ui::excel_view::build_excel_surface;
use crate::ui::ppt_view::build_ppt_surface;
use crate::ui::word_view::build_word_surface;
use crate::word_engine::{parse_word_document, split_markdown_table, PageDensity};

fn fixture_dir() -> String {
    format!("{}/test-fixtures", env!("CARGO_MANIFEST_DIR").replace('\\', "/"))
}

fn load_fixture(name: &str) -> Vec<u8> {
    let p = format!("{}/{name}", fixture_dir());
    std::fs::read(&p).unwrap_or_else(|e| panic!("failed reading fixture {p}: {e}"))
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Inserts a valid PNG `tEXt` chunk right before `IEND` so the embedded PNG exceeds
/// `MAX_SINGLE_INLINE_IMAGE_BYTES` while remaining a 100% valid PNG binary.
fn inflate_png_with_text_chunk(png: &[u8], extra_bytes: usize) -> Vec<u8> {
    assert!(png.len() >= 12 && &png[png.len() - 8..png.len() - 4] == b"IEND");
    let split = png.len() - 12;
    let mut payload = Vec::with_capacity(8 + extra_bytes);
    payload.extend_from_slice(b"Comment\0");
    payload.resize(8 + extra_bytes, b'x');
    let mut crc_input = Vec::with_capacity(4 + payload.len());
    crc_input.extend_from_slice(b"tEXt");
    crc_input.extend_from_slice(&payload);
    let checksum = crc32(&crc_input);

    let mut out = Vec::with_capacity(png.len() + 12 + payload.len());
    out.extend_from_slice(&png[..split]);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&crc_input);
    out.extend_from_slice(&checksum.to_be_bytes());
    out.extend_from_slice(&png[split..]);
    out
}

fn make_oversized_docx(base_docx: &[u8]) -> Vec<u8> {
    let mut zin = zip::ZipArchive::new(std::io::Cursor::new(base_docx)).unwrap();
    let mut out = Vec::new();
    {
        let mut zout = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for i in 0..zin.len() {
            let mut f = zin.by_index(i).unwrap();
            let name = f.name().unwrap().into_owned();
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut data).unwrap();
            if name.starts_with("word/media/") && name.ends_with(".png") {
                data = inflate_png_with_text_chunk(&data, 230 * 1024);
                let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
                zout.start_file(&name, stored).unwrap();
            } else {
                zout.start_file(&name, opts).unwrap();
            }
            std::io::Write::write_all(&mut zout, &data).unwrap();
        }
        zout.finish().unwrap();
    }
    out
}

fn temp_test_dir(tag: &str) -> String {
    let d = std::env::temp_dir().join(format!("office_preview_test_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().replace('\\', "/")
}

#[test]
fn word_docx_parses_with_hard_page_breaks_toc_and_valid_a2ui_v2() {
    let bytes = load_fixture("sample.docx");
    let doc = parse_word_document(&bytes, "sample.docx", PageDensity::Standard).unwrap();
    assert_eq!(doc.format_badge, "DOCX");
    assert!(!doc.compat_mode, "expected primary rdocx-html path, warnings={:?}", doc.warnings);
    assert!(doc.pages.len() >= 2, "expected hard page break to produce >=2 pages, got {}", doc.pages.len());
    assert!(doc.toc.len() >= 2, "expected headings in TOC, got {:?}", doc.toc);
    assert!(doc.pages[0].markdown.contains("2026"));
    assert!(doc.pages[0].markdown.contains("加粗重点"));
    assert!(doc.pages[1].markdown.contains("第二页"));
    assert!(
        doc.pages.iter().any(|p| p.markdown.contains("data:image/png;base64,")),
        "expected small embedded PNG to inline as data URI in Markdown; pages={:?} warnings={:?}",
        doc.pages.iter().map(|p| &p.markdown).collect::<Vec<_>>(),
        doc.warnings
    );

    let schema = build_word_surface(&doc, 0, "paged", true, "");
    let errors = validate_surface_v2(&schema);
    assert!(errors.is_empty(), "word surface validation errors: {errors:#?}");
}

#[test]
fn word_table_splitter_repeats_headers_across_pages() {
    let mut md = String::from("| 编号 | 名称 |\n| --- | --- |");
    for i in 1..=25 {
        md.push_str(&format!("\n| {i} | 项目{i} |"));
    }
    let slices = split_markdown_table(&md, 10);
    assert_eq!(slices.len(), 3);
    for slice in &slices {
        assert!(slice.starts_with("| 编号 | 名称 |\n| --- | --- |"));
    }
}

#[test]
fn excel_xlsx_parses_multisheet_merges_formulas_windowing_and_valid_a2ui_v2() {
    assert_eq!(column_letter(0), "A");
    assert_eq!(column_letter(25), "Z");
    assert_eq!(column_letter(26), "AA");
    assert_eq!(format_float_clean(12345.0), "12,345");
    assert_eq!(format_float_clean(12.34000000001), "12.34");
    let mr = parse_cell_range("A1:C2").unwrap();
    assert_eq!((mr.r1, mr.c1, mr.r2, mr.c2), (0, 0, 1, 2));

    let bytes = load_fixture("sample.xlsx");
    let wb = parse_workbook(&bytes, "sample.xlsx").unwrap();
    assert_eq!(wb.sheets.len(), 5);
    assert_eq!(wb.sheets[0].meta.name, "销售汇总");
    assert!(!wb.sheets[4].meta.visible, "expected hidden sheet metadata");
    assert!(wb.sheets[0].meta.merge_count >= 1, "expected A1:B1 merge region");
    assert!(wb.sheets[0].meta.formula_count >= 1, "expected SUM formula");

    let w0 = build_sheet_window(&wb.sheets[0], 0, 100, 0, DEFAULT_COL_WINDOW_SIZE, "");
    assert_eq!(w0.col_page_count, 2, "12 cols at window=8 should yield 2 col pages");
    assert_eq!(w0.col_range_label, "A–H");

    let w1 = build_sheet_window(&wb.sheets[0], 0, 100, 1, DEFAULT_COL_WINDOW_SIZE, "");
    assert_eq!(w1.col_range_label, "I–L");

    let schema = build_excel_surface(&wb, 0, 0, 0, "", "/work/sheet_0_0.png");
    let errors = validate_surface_v2(&schema);
    assert!(errors.is_empty(), "excel surface validation errors: {errors:#?}");
}

#[test]
fn ppt_pptx_parses_layout_theme_notes_and_valid_a2ui_v2() {
    let bytes = load_fixture("sample.pptx");
    let pres = parse_presentation(&bytes, "sample.pptx", false).unwrap();
    assert_eq!(pres.slides.len(), 2);
    assert_eq!(pres.aspect_label, "16:9");
    assert_eq!(pres.theme_name, "MacTheme");
    assert!(pres.slides[0].notes.contains("演讲者备注"));

    let thumbs = vec!["/work/t0.jpg".to_string(), "/work/t1.jpg".to_string()];
    let schema = build_ppt_surface(&pres, 0, &thumbs, "/work/slide_0.png");
    let errors = validate_surface_v2(&schema);
    assert!(errors.is_empty(), "ppt surface validation errors: {errors:#?}");
}

#[test]
fn error_surface_passes_a2ui_v2_validation() {
    let schema = error_surface("无法预览", "文件已加密", "请解锁后重试。");
    let errors = validate_surface_v2(&schema);
    assert!(errors.is_empty(), "error surface validation errors: {errors:#?}");
}

#[test]
fn preview_v1_stateless_open_render_and_close_use_host_canvas() {
    let fixture = format!("{}/sample.pptx", fixture_dir());
    let out_dir = temp_test_dir("pv1");

    let open_req = json!({
        "sessionId": "s1",
        "providerId": "office-ppt",
        "file": {
            "path": fixture,
            "source": "local",
            "isDirectory": false,
            "virtualPath": fixture,
            "fileName": "sample.pptx"
        },
        "viewportWidthPx": 1280,
        "viewportHeightPx": 720,
        "scaleFactor": 2.0,
        "culture": "zh-CN"
    });
    let open_raw = crate::handle("preview_open", &serde_json::to_vec(&open_req).unwrap()).unwrap();
    let open_res: PluginPreviewOpenResult = serde_json::from_slice(&open_raw).unwrap();
    assert_eq!(open_res.page_count, 2);

    // Out-of-order stateless render: page 1 first, then page 0!
    let render_req = json!({
        "sessionId": "s1",
        "providerId": "office-ppt",
        "file": {
            "path": fixture,
            "source": "local",
            "isDirectory": false,
            "virtualPath": fixture,
            "fileName": "sample.pptx"
        },
        "pageIndex": 1,
        "targetWidthPx": 960,
        "targetHeightPx": 540,
        "scaleFactor": 2.0,
        "outputDir": out_dir,
        "renderSeq": 7,
        "culture": "zh-CN"
    });

    let (render_res, calls) = mock_host::with_recording_mock(
        |op, req| {
            assert_eq!(op, "canvas.render");
            let w = req.get("width").and_then(Value::as_i64).unwrap_or(960);
            let h = req.get("height").and_then(Value::as_i64).unwrap_or(540);
            Ok(json!({ "width": w, "height": h, "bytes": 4096 }))
        },
        || crate::handle("preview_render", &serde_json::to_vec(&render_req).unwrap()).unwrap(),
    );
    let parsed: PluginPreviewRenderResult = serde_json::from_slice(&render_res).unwrap();
    assert!(parsed.path.ends_with("/page-1-7.png"));
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "canvas.render");

    let layers = calls[0].1.get("layers").and_then(Value::as_array).unwrap();
    assert!(!layers.is_empty(), "expected canvas.render layers for PPT slide");

    let close_req = json!({ "sessionId": "s1", "providerId": "office-ppt" });
    assert!(crate::handle("preview_close", &serde_json::to_vec(&close_req).unwrap()).is_ok());

    let _ = std::fs::remove_dir_all(out_dir);
}

#[test]
fn preview_v1_word_and_excel_render_via_host_canvas() {
    let docx = format!("{}/sample.docx", fixture_dir());
    let xlsx = format!("{}/sample.xlsx", fixture_dir());
    let out_dir = temp_test_dir("pv1_wx");

    let (_, calls) = mock_host::with_recording_mock(
        |_op, req| {
            Ok(json!({
                "width": req.get("width").and_then(Value::as_i64).unwrap_or(800),
                "height": req.get("height").and_then(Value::as_i64).unwrap_or(600),
                "bytes": 2048
            }))
        },
        || {
            for (pid, path, name) in [("office-word", &docx, "sample.docx"), ("office-excel", &xlsx, "sample.xlsx")] {
                let req = json!({
                    "sessionId": "s2",
                    "providerId": pid,
                    "file": { "path": path, "source": "local", "isDirectory": false, "virtualPath": path, "fileName": name },
                    "pageIndex": 0,
                    "targetWidthPx": 960,
                    "targetHeightPx": 720,
                    "scaleFactor": 1.0,
                    "outputDir": out_dir,
                    "renderSeq": 1,
                    "culture": "zh-CN"
                });
                let bytes = crate::handle("preview_render", &serde_json::to_vec(&req).unwrap()).unwrap();
                let res: PluginPreviewRenderResult = serde_json::from_slice(&bytes).unwrap();
                assert!(res.width_px > 0 && res.height_px > 0);
            }
        },
    );
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|(op, _)| op == "canvas.render"));

    // Embedded Excel grid mode must not draw duplicate title/fx/sheet-tab chrome.
    let wb = parse_workbook(&load_fixture("sample.xlsx"), "sample.xlsx").unwrap();
    let (_, grid_calls) = mock_host::with_recording_mock(
        |_op, req| {
            Ok(json!({
                "width": req.get("width").and_then(Value::as_i64).unwrap_or(1440),
                "height": req.get("height").and_then(Value::as_i64).unwrap_or(900),
                "bytes": 4096
            }))
        },
        || {
            crate::excel_engine::render_sheet_grid_only(
                &wb,
                0,
                1480,
                806,
                &format!("{out_dir}/bare.png"),
                0,
                0,
                "",
                false,
            )
            .unwrap()
        },
    );
    let layers = grid_calls[0].1.get("layers").and_then(Value::as_array).unwrap();
    assert!(
        !layers.iter().any(|l| l.get("text").and_then(Value::as_str) == Some("fx")),
        "embedded grid must not render duplicate fx bar"
    );
    assert!(
        !layers.iter().any(|l| l.get("text").and_then(Value::as_str) == Some("销售汇总")),
        "embedded grid must not render duplicate sheet tab bar"
    );

    // Dark-mode Excel grid must emit dark background and light ink colors.
    let (_, dark_calls) = mock_host::with_recording_mock(
        |_op, req| {
            Ok(json!({
                "width": req.get("width").and_then(Value::as_i64).unwrap_or(1480),
                "height": req.get("height").and_then(Value::as_i64).unwrap_or(806),
                "bytes": 4096
            }))
        },
        || {
            crate::excel_engine::render_sheet_grid_only(
                &wb,
                0,
                1480,
                806,
                &format!("{out_dir}/bare_dark.png"),
                0,
                0,
                "",
                true,
            )
            .unwrap()
        },
    );
    assert_eq!(dark_calls[0].1.get("backgroundColor").and_then(Value::as_str), Some("#1B1D21"));
    let _ = std::fs::remove_dir_all(out_dir);
}

#[test]
fn word_oversized_image_compresses_via_host_canvas() {
    let big_docx = make_oversized_docx(&load_fixture("sample.docx"));
    let out_dir = temp_test_dir("word_compress");
    const FAKE_JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0xFF, 0xD9];
    let (doc, calls) = mock_host::with_recording_mock(
        |op, req| {
            assert_eq!(op, "canvas.render");
            assert_eq!(req.get("format").and_then(Value::as_str), Some("jpeg"));
            let out_path = req.get("output").and_then(Value::as_str).unwrap();
            std::fs::write(out_path, FAKE_JPEG).unwrap();
            Ok(json!({ "width": 800, "height": 400, "bytes": FAKE_JPEG.len() }))
        },
        || crate::word_engine::parse_word_document_with_workdir(&big_docx, "big.docx", PageDensity::Standard, Some(&out_dir)).unwrap(),
    );

    assert_eq!(
        calls.len(),
        1,
        "expected oversized image to compress via canvas.render; warnings={:?} total_images={} page0={}",
        doc.warnings,
        doc.total_images,
        doc.pages.first().map(|p| p.markdown.chars().take(180).collect::<String>()).unwrap_or_default()
    );
    assert!(doc.pages.iter().any(|p| p.markdown.contains("data:image/jpeg;base64,")));
    assert_eq!(doc.pages.iter().map(|p| p.omitted_images).sum::<usize>(), 0);
    assert!(doc.total_words < 200, "base64 data URI must not inflate word count, got {}", doc.total_words);
    assert!(doc.warnings.is_empty(), "auto-compression should stay silent without noisy warning banner: {:?}", doc.warnings);
    let _ = std::fs::remove_dir_all(out_dir);
}
