use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

use crate::excel_engine::{
    build_sheet_window, build_sheet_window_with_mode, column_letter, format_float_clean,
    parse_cell_range, parse_workbook, ParsedSheet, SheetMeta, DEFAULT_COL_WINDOW_SIZE,
    EXCEL_TABLE_COLS_PER_PAGE, EXCEL_TABLE_ROWS_PER_PAGE,
};
use crate::ppt_engine::parse_presentation;
use crate::router::write_bytes_chunked;
use crate::ui::common::error_surface;
use crate::ui::excel_view::{build_excel_patch, build_excel_surface, build_excel_surface_with_mode};
use crate::ui::ppt_view::{build_ppt_surface, build_ppt_surface_with_mode};
use crate::ui::word_view::{build_word_surface, build_word_surface_with_images};
use crate::word_engine::{
    paginate_cached, parse_word_document, split_markdown_table, CachedWordDocument, PageDensity,
    SemanticWordBlock, SCROLL_WINDOW_PAGES,
};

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
fn manifest_declares_no_context_menu_commands_and_both_preview_modes() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/plugin.json")).unwrap();
    let manifest: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(manifest["version"], "1.1.0");
    assert_eq!(manifest["commands"].as_array().unwrap().len(), 0);
    let previews = manifest["contributions"]["previews"].as_array().unwrap();
    assert_eq!(previews.len(), 3);
    for p in previews {
        assert_eq!(p["mode"], "both");
        assert_eq!(p["supportsCompactSurface"], true);
    }
}

#[test]
fn word_docx_parses_with_scroll_default_no_warning_banner_and_compact_mode() {
    let bytes = load_fixture("sample.docx");
    let doc = parse_word_document(&bytes, "sample.docx", PageDensity::Standard).unwrap();
    assert_eq!(doc.format_badge, "DOCX");
    assert!(!doc.compat_mode);
    assert!(doc.pages.len() >= 2, "expected hard page break to produce >=2 pages, got {}", doc.pages.len());
    assert!(doc.toc.len() >= 2, "expected headings in TOC, got {:?}", doc.toc);
    assert!(doc.pages[0].markdown.contains("2026"));
    assert!(doc.pages[0].markdown.contains("加粗重点"));
    assert!(doc.pages[1].markdown.contains("第二页"));
    assert!(
        doc.pages.iter().any(|p| p.markdown.contains("data:image/png;base64,")),
        "expected small embedded PNG to inline as data URI in Markdown"
    );

    let full_schema = build_word_surface(&doc, 0, "scroll", true, "");
    let full_errors = validate_surface_v2(&full_schema);
    assert!(full_errors.is_empty(), "word full surface errors: {full_errors:#?}");
    let full_json: Value = serde_json::to_value(&full_schema).unwrap();
    assert_eq!(full_json["dataModel"]["viewMode"], "scroll");
    let json_text = serde_json::to_string(&full_json).unwrap();
    assert!(!json_text.contains("\"banner\""), "word view must not emit noisy warning banner");

    let compact_schema = build_word_surface_with_images(&doc, &BTreeMap::new(), 0, "paged", false, "", true);
    let compact_errors = validate_surface_v2(&compact_schema);
    assert!(compact_errors.is_empty(), "word compact surface errors: {compact_errors:#?}");
    let compact_json: Value = serde_json::to_value(&compact_schema).unwrap();
    assert_eq!(compact_json["dataModel"]["surfaceMode"], "compact");
}

#[test]
fn word_250_page_stress_density_switch_stays_fast_and_tiny_on_disk() {
    let out_dir = temp_test_dir("word_250");
    let mut blocks = Vec::with_capacity(500);
    for p in 0..250 {
        blocks.push(SemanticWordBlock {
            markdown: format!("## 第 {} 章 标题", p + 1),
            heading_level: Some(2),
            heading_title: Some(format!("第 {} 章 标题", p + 1)),
            is_table: false,
            hard_break_before: p > 0,
            omitted_images: 0,
            has_image: false,
        });
        blocks.push(SemanticWordBlock {
            markdown: format!("这是第 {} 页的正文内容，用于验证超长文档在切换紧凑、标准、宽松密度时不再重写巨型缓存文件。", p + 1),
            heading_level: None,
            heading_title: None,
            is_table: false,
            hard_break_before: false,
            omitted_images: 0,
            has_image: false,
        });
    }
    let cached = CachedWordDocument {
        title: "长篇汇报.docx".to_string(),
        format_badge: "DOCX".to_string(),
        blocks,
        images: BTreeMap::new(),
        total_tables: 0,
        total_images: 0,
        compat_mode: false,
    };

    let cache_path = format!("{out_dir}/office-stress/word_blocks.json");
    let cache_bytes = serde_json::to_vec(&cached).unwrap();
    assert!(cache_bytes.len() < 256 * 1024, "cached blocks must be tiny, got {} B", cache_bytes.len());
    write_bytes_chunked(&cache_path, &cache_bytes).unwrap();
    assert_eq!(std::fs::read(&cache_path).unwrap().len(), cache_bytes.len());

    let std_doc = paginate_cached(&cached, PageDensity::Standard);
    assert_eq!(std_doc.pages.len(), 250);
    let relaxed_doc = paginate_cached(&cached, PageDensity::Relaxed);
    assert_eq!(relaxed_doc.pages.len(), 250);

    let event_req = json!({
        "surfaceVersion": 2,
        "invocation": {
            "invocationId": "stress",
            "commandId": "office-word",
            "files": [],
            "workDirectory": out_dir,
            "culture": "zh-CN"
        },
        "surfaceId": "office-word",
        "actionId": "word_density",
        "eventType": "change",
        "payload": { "value": "relaxed" },
        "dataModel": { "density": "standard", "viewMode": "scroll", "activePage": 0, "scrollWindowStart": 0, "surfaceMode": "full" }
    });
    let raw_update = crate::handle("surface_event", &serde_json::to_vec(&event_req).unwrap()).unwrap();
    let update: Value = serde_json::from_slice(&raw_update).unwrap();
    assert_eq!(update["patchData"]["density"], "relaxed");
    let scroll_items = update["patchData"]["scrollPages"].as_array().unwrap();
    assert_eq!(scroll_items.len(), SCROLL_WINDOW_PAGES);

    let next_req = json!({
        "surfaceVersion": 2,
        "invocation": {
            "invocationId": "stress",
            "commandId": "office-word",
            "files": [],
            "workDirectory": out_dir,
            "culture": "zh-CN"
        },
        "surfaceId": "office-word",
        "actionId": "word_scroll_next_window",
        "eventType": "click",
        "dataModel": { "density": "relaxed", "viewMode": "scroll", "activePage": 0, "scrollWindowStart": 0, "surfaceMode": "full" }
    });
    let raw_next = crate::handle("surface_event", &serde_json::to_vec(&next_req).unwrap()).unwrap();
    let next_update: Value = serde_json::from_slice(&raw_next).unwrap();
    let next_start = next_update["patchData"]["scrollWindowStart"].as_i64().unwrap();
    assert_eq!(next_start as usize, SCROLL_WINDOW_PAGES);
    let _ = std::fs::remove_dir_all(out_dir);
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
fn excel_xlsx_uses_unified_native_table_without_zoom_or_theme_toggle() {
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
    assert!(!wb.sheets[4].meta.visible);
    assert!(wb.sheets[0].meta.merge_count >= 1);
    assert!(wb.sheets[0].meta.formula_count >= 1);

    let w0 = build_sheet_window(&wb.sheets[0], 0, 100, 0, DEFAULT_COL_WINDOW_SIZE, "");
    assert_eq!(w0.col_page_count, 2);
    assert_eq!(w0.col_range_label, "A–H");

    // 12-col sheet fits comfortably with "*" widths in full mode (no artificial horizontal scrollbar).
    let w_full = build_sheet_window_with_mode(
        &wb.sheets[0],
        0,
        EXCEL_TABLE_ROWS_PER_PAGE,
        0,
        EXCEL_TABLE_COLS_PER_PAGE,
        "",
        false,
    );
    assert_eq!(w_full.col_page_count, 1);
    assert_eq!(w_full.columns[0]["title"], "");
    assert_eq!(w_full.columns[1]["title"], "A");
    assert_eq!(w_full.columns[1]["width"], "*");

    // 15-col sheet genuinely overflows and uses fixed pixel width for horizontal scrolling.
    let wide_sheet = ParsedSheet {
        meta: SheetMeta {
            index: 0,
            name: "宽表".to_string(),
            visible: true,
            is_chart: false,
            total_rows: 2,
            total_cols: 15,
            truncated: false,
            merge_count: 0,
            formula_count: 0,
        },
        rows: vec![
            (0..15).map(|i| format!("列{i}")).collect(),
            (0..15).map(|i| format!("值{i}")).collect(),
        ],
        cell_kinds: vec![vec!['s'; 15], vec!['s'; 15]],
        formulas: BTreeMap::new(),
        merges: Vec::new(),
    };
    let w_wide = build_sheet_window_with_mode(&wide_sheet, 0, 100, 0, 26, "", false);
    assert_eq!(w_wide.columns[1]["width"], "116");

    let full_schema = build_excel_surface(&wb, 0, 0, 0, "");
    let full_errors = validate_surface_v2(&full_schema);
    assert!(full_errors.is_empty(), "excel full surface errors: {full_errors:#?}");
    let json_text = serde_json::to_string(&full_schema).unwrap();
    assert!(!json_text.contains("gridTheme"), "excel must auto-sync host theme with no manual toggle");
    assert!(!json_text.contains("zoom_viewport"), "excel must have no zoom viewport");
    assert!(json_text.contains("\"variant\":\"excel\""));
    assert!(json_text.contains("\"selectableText\":true"));

    let compact_schema = build_excel_surface_with_mode(&wb, 0, 0, 0, "", true);
    let compact_errors = validate_surface_v2(&compact_schema);
    assert!(compact_errors.is_empty(), "excel compact surface errors: {compact_errors:#?}");
    let compact_json: Value = serde_json::to_value(&compact_schema).unwrap();
    assert_eq!(compact_json["dataModel"]["surfaceMode"], "compact");

    let patch = build_excel_patch(&wb, 1, 0, 0, "", false).build();
    let patch_json: Value = serde_json::to_value(&patch).unwrap();
    assert!(patch_json["patchData"].get("tableColumns").is_some());
    assert!(patch_json["patchData"].get("tableRows").is_some());
}

#[test]
fn ppt_pptx_parses_layout_theme_notes_and_both_surface_modes() {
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

    let compact = build_ppt_surface_with_mode(&pres, 0, &thumbs, "/work/slide_0.png", true);
    let compact_errors = validate_surface_v2(&compact);
    assert!(compact_errors.is_empty(), "ppt compact surface errors: {compact_errors:#?}");
    let compact_json: Value = serde_json::to_value(&compact).unwrap();
    assert_eq!(compact_json["dataModel"]["surfaceMode"], "compact");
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
    assert!(!layers.is_empty());

    let close_req = json!({ "sessionId": "s1", "providerId": "office-ppt" });
    assert!(crate::handle("preview_close", &serde_json::to_vec(&close_req).unwrap()).is_ok());

    let _ = std::fs::remove_dir_all(out_dir);
}

#[test]
fn preview_v1_word_and_excel_render_hidpi_via_host_canvas() {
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
                    "targetWidthPx": 2400,
                    "targetHeightPx": 1600,
                    "scaleFactor": 2.0,
                    "outputDir": out_dir,
                    "renderSeq": 1,
                    "culture": "zh-CN"
                });
                let bytes = crate::handle("preview_render", &serde_json::to_vec(&req).unwrap()).unwrap();
                let res: PluginPreviewRenderResult = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(res.width_px, 2400, "HiDPI width must not be clamped to 2000px");
                assert!(res.height_px > 0);
            }
        },
    );
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|(op, _)| op == "canvas.render"));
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

    assert_eq!(calls.len(), 1);
    assert!(doc.pages.iter().any(|p| p.markdown.contains("data:image/jpeg;base64,")));
    assert_eq!(doc.pages.iter().map(|p| p.omitted_images).sum::<usize>(), 0);
    assert!(doc.total_words < 200);
    assert!(doc.warnings.is_empty());
    let _ = std::fs::remove_dir_all(out_dir);
}
