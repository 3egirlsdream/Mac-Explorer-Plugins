pub mod canvas_theme;
pub mod excel_engine;
pub mod ppt_engine;
pub mod router;
pub mod ui;
pub mod undoc_fallback;
pub mod word_engine;

#[cfg(test)]
mod tests;

use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};

use crate::excel_engine::{
    render_sheet_canvas, render_sheet_grid_only, ParsedWorkbook, EXCEL_GRID_COLS_PER_PAGE,
    EXCEL_GRID_ROWS_PER_PAGE,
};
use crate::ppt_engine::{parse_presentation, render_slide_image, ParsedPresentation};
use crate::router::{
    ensure_parent_dir, file_extension, file_name_of, join_virtual, read_file_bounded,
    sanitize_session_token, DocumentKind,
};
use crate::ui::common::error_surface;
use crate::ui::excel_view::{build_excel_patch, build_excel_surface};
use crate::ui::ppt_view::build_ppt_surface;
use crate::ui::word_view::{build_page_chip_items, build_word_surface};
use crate::word_engine::{
    parse_word_document, parse_word_document_with_workdir, render_word_page_canvas, PageDensity,
    ParsedWordDocument,
};

const MAX_OFFICE_FILE_BYTES: u64 = 64 * 1024 * 1024;
const PREVIEW_STAGE_WIDTH: i32 = 1280;
const PREVIEW_THUMB_WIDTH: i32 = 300;
const WORD_IMAGE_WIDTH: i32 = 1120;
const WORD_IMAGE_HEIGHT: i32 = 1584; // A4 ratio
const EXCEL_GRID_WIDTH: i32 = 1480;
const EXCEL_GRID_HEIGHT: i32 = 806; // 26px col header + 30 * 26px rows (matches desktop tab ratio cleanly)

export_plugin!(handle);

pub fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "prepare" => handle_prepare(req_bytes),
        "surface_event" => handle_surface_event(req_bytes),
        "execute" => serde_json::to_vec(&PluginResult::default()).map_err(|e| e.to_string()),
        "preview_open" => handle_preview_open(req_bytes),
        "preview_render" => handle_preview_render(req_bytes),
        "preview_close" => handle_preview_close(req_bytes),
        _ => Err(format!("不支持的插件动作：{action}")),
    }
}

fn handle_prepare(req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let inv: PluginInvocation = serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
    let Some(file) = inv.files.first() else {
        let prep = PluginPreparation::with_surface_v2(error_surface(
            "未选择文件",
            "请选择一个 Office 文档（Word / Excel / PPT）后重试。",
            "支持 .docx、.doc、.xlsx、.xlsm、.xlsb、.xls、.ods、.pptx、.ppt。",
        ));
        return serde_json::to_vec(&prep).map_err(|e| e.to_string());
    };

    let src_path = file.effective_path().to_string();
    let file_name = file.display_name();
    let kind = DocumentKind::from_path(&file_name);
    let session_dir = session_work_dir(&inv.work_directory, &inv.invocation_id);

    let schema = match build_surface_for_file(kind, &src_path, &file_name, &session_dir) {
        Ok(s) => s,
        Err(err) => error_surface(
            "无法预览此文档",
            &err,
            "请确认文件未损坏且未加密；如果是大型文件，请检查是否超过 64 MB 预览上限。",
        ),
    };

    let prep = PluginPreparation::with_surface_v2(schema);
    serde_json::to_vec(&prep).map_err(|e| e.to_string())
}

fn build_surface_for_file(
    kind: DocumentKind,
    src_path: &str,
    file_name: &str,
    session_dir: &str,
) -> Result<PluginSurfaceV2Schema, String> {
    let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES)?;
    match kind {
        DocumentKind::WordDocx | DocumentKind::WordDoc => {
            let doc = parse_word_document_with_workdir(
                &bytes,
                file_name,
                PageDensity::Standard,
                Some(session_dir),
            )?;
            save_cache_json(session_dir, "word.json", &doc)?;
            Ok(build_word_surface(&doc, 0, "paged", !doc.toc.is_empty(), ""))
        }
        DocumentKind::Excel => {
            let wb = excel_engine::parse_workbook(&bytes, file_name)?;
            save_cache_json(session_dir, "excel.json", &wb)?;
            let grid_path = join_virtual(session_dir, "sheet_0_0.png")?;
            let _ = render_sheet_grid_only(
                &wb,
                0,
                EXCEL_GRID_WIDTH,
                EXCEL_GRID_HEIGHT,
                &grid_path,
                0,
                0,
                "",
                false,
            )?;
            Ok(build_excel_surface(&wb, 0, 0, 0, "", &grid_path))
        }
        DocumentKind::PowerPointPptx | DocumentKind::PowerPointPpt => {
            let pres = parse_presentation(&bytes, file_name, kind == DocumentKind::PowerPointPpt)?;
            save_cache_json(session_dir, "ppt.json", &pres)?;
            let media_dir = join_virtual(session_dir, "media")?;

            // Pre-render stage slide 0 and compact thumbnails (bounded up to 30 upfront; remaining lazy on click).
            let stage_path = join_virtual(session_dir, "slide_0.png")?;
            let _ = render_slide_image(
                &pres,
                Some(&bytes),
                0,
                PREVIEW_STAGE_WIDTH,
                &stage_path,
                &media_dir,
                false,
            )?;

            let mut thumb_paths = Vec::with_capacity(pres.slides.len());
            let eager_thumbs = pres.slides.len().min(24);
            for i in 0..pres.slides.len() {
                if i < eager_thumbs {
                    let tp = join_virtual(session_dir, &format!("thumb_{i}.jpg"))?;
                    let ok = render_slide_image(
                        &pres,
                        Some(&bytes),
                        i,
                        PREVIEW_THUMB_WIDTH,
                        &tp,
                        &media_dir,
                        true,
                    )
                    .is_ok();
                    thumb_paths.push(if ok { tp } else { String::new() });
                } else {
                    thumb_paths.push(String::new());
                }
            }

            Ok(build_ppt_surface(&pres, 0, &thumb_paths, &stage_path))
        }
        DocumentKind::Unsupported => Err(format!("暂不支持的文件格式：{file_name}")),
    }
}

fn handle_surface_event(req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let req: PluginSurfaceV2EventRequest =
        serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
    let inv = &req.invocation;
    let session_dir = session_work_dir(&inv.work_directory, &inv.invocation_id);
    let file = inv.files.first();
    let src_path = file.map(|f| f.effective_path().to_string()).unwrap_or_default();
    let file_name = file.map(|f| f.display_name()).unwrap_or_default();

    let patch = if req.action_id.starts_with("word_") {
        handle_word_event(&req, &session_dir, &src_path, &file_name)?
    } else if req.action_id.starts_with("excel_") {
        handle_excel_event(&req, &session_dir, &src_path, &file_name)?
    } else if req.action_id.starts_with("ppt_") {
        handle_ppt_event(&req, &session_dir, &src_path, &file_name)?
    } else {
        SurfaceV2Patch::new()
    };

    serde_json::to_vec(&patch.build()).map_err(|e| e.to_string())
}

fn handle_word_event(
    req: &PluginSurfaceV2EventRequest,
    session_dir: &str,
    src_path: &str,
    file_name: &str,
) -> Result<SurfaceV2Patch, String> {
    let cur_density = PageDensity::from_str(req.data_str("density").unwrap_or("standard"));
    let mut doc: ParsedWordDocument = load_cache_json(session_dir, "word.json")
        .or_else(|_| {
            let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES)?;
            parse_word_document_with_workdir(&bytes, file_name, cur_density, Some(session_dir))
        })?;

    let mut active_page = req.data_i64("activePage").unwrap_or(0).max(0) as usize;
    let mut view_mode = req.data_str("viewMode").unwrap_or("paged").to_string();

    if req.action_id == "word_density" {
        let next_density = PageDensity::from_str(
            req.payload_str("value")
                .or_else(|| req.data_str("density"))
                .unwrap_or("standard"),
        );
        if next_density.as_str() != doc.density {
            let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES)?;
            doc = parse_word_document_with_workdir(&bytes, file_name, next_density, Some(session_dir))?;
            save_cache_json(session_dir, "word.json", &doc)?;
            active_page = 0;
        }
    }

    let total = doc.pages.len().max(1);
    match req.action_id.as_str() {
        "word_prev" => active_page = active_page.saturating_sub(1),
        "word_next" => active_page = (active_page + 1).min(total - 1),
        "word_mode" => {
            if let Some(m) = req.payload_str("value").or_else(|| req.data_str("viewMode")) {
                view_mode = m.to_string();
            }
        }
        "word_toc_jump" | "word_page_jump_chip" => {
            if let Some(idx) = payload_usize(req, "pageIndex") {
                active_page = idx.min(total - 1);
            }
        }
        "word_jump_input" => {
            let raw = req
                .data_str("jumpPageText")
                .or_else(|| req.payload_str("value"))
                .unwrap_or("");
            if let Ok(n) = raw.trim().parse::<usize>() {
                if n >= 1 {
                    active_page = (n - 1).min(total - 1);
                }
            }
        }
        _ => {}
    }

    let page = &doc.pages[active_page.min(total - 1)];
    let mut patch = SurfaceV2Patch::new()
        .set("activePage", json!(active_page))
        .set("activePageNum", json!(active_page + 1))
        .set("pageCount", json!(total))
        .set("pageWordCount", json!(page.word_count))
        .set("totalWords", json!(doc.total_words))
        .set("viewMode", json!(view_mode))
        .set("density", json!(doc.density))
        .set("pageMarkdown", json!(page.markdown))
        .set("pageChips", Value::Array(build_page_chip_items(active_page, total)))
        .set("jumpPageText", json!((active_page + 1).to_string()));

    if req.action_id == "word_density" {
        let toc_items: Vec<Value> = doc
            .toc
            .iter()
            .map(|t| {
                json!({
                    "id": t.id,
                    "level": t.level,
                    "title": t.title,
                    "pageIndex": t.page_index,
                    "pageNum": t.page_index + 1,
                })
            })
            .collect();
        patch = patch
            .set("tocCount", json!(toc_items.len()))
            .set("toc", Value::Array(toc_items));
    }

    if view_mode == "image" {
        let img_path = join_virtual(session_dir, &format!("word_p{active_page}_{}.png", doc.density))?;
        let _ = render_word_page_canvas(&doc, active_page, WORD_IMAGE_WIDTH, WORD_IMAGE_HEIGHT, &img_path)?;
        patch = patch.set("pageImagePath", json!(img_path));
    }

    Ok(patch)
}

fn handle_excel_event(
    req: &PluginSurfaceV2EventRequest,
    session_dir: &str,
    src_path: &str,
    file_name: &str,
) -> Result<SurfaceV2Patch, String> {
    let wb: ParsedWorkbook = load_cache_json(session_dir, "excel.json").or_else(|_| {
        let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES)?;
        excel_engine::parse_workbook(&bytes, file_name)
    })?;

    let mut active_sheet = req.data_i64("activeSheet").unwrap_or(0).max(0) as usize;
    let mut row_page = req.data_i64("rowPage").unwrap_or(0).max(0) as usize;
    let mut col_page = req.data_i64("colPage").unwrap_or(0).max(0) as usize;
    let mut query = req.data_str("searchQuery").unwrap_or("").to_string();
    let mut grid_theme = req.data_str("gridTheme").unwrap_or("light").to_string();
    let render_seq = req.data_i64("renderSeq").unwrap_or(0) + 1;
    let mut reset_zoom = false;

    match req.action_id.as_str() {
        "excel_sheet_select" => {
            if let Some(idx) = payload_usize(req, "sheetIndex") {
                active_sheet = idx.min(wb.sheets.len().saturating_sub(1));
                row_page = 0;
                col_page = 0;
                reset_zoom = true;
            }
        }
        "excel_sheet_prev" => {
            active_sheet = active_sheet.saturating_sub(1);
            row_page = 0;
            col_page = 0;
            reset_zoom = true;
        }
        "excel_sheet_next" => {
            active_sheet = (active_sheet + 1).min(wb.sheets.len().saturating_sub(1));
            row_page = 0;
            col_page = 0;
            reset_zoom = true;
        }
        "excel_sheet_jump" => {
            if let Some(idx) = req
                .payload_str("value")
                .or_else(|| req.data_str("activeSheetStr"))
                .and_then(|s| s.parse::<usize>().ok())
            {
                active_sheet = idx.min(wb.sheets.len().saturating_sub(1));
                row_page = 0;
                col_page = 0;
                reset_zoom = true;
            }
        }
        "excel_search" => {
            if let Some(q) = req.payload_str("value").or_else(|| req.data_str("searchQuery")) {
                query = q.to_string();
            }
            row_page = 0;
        }
        "excel_theme" => {
            if let Some(t) = req.payload_str("value").or_else(|| req.data_str("gridTheme")) {
                grid_theme = if t == "dark" { "dark".to_string() } else { "light".to_string() };
            }
        }
        "excel_row_prev" => row_page = row_page.saturating_sub(1),
        "excel_row_next" => row_page += 1,
        "excel_col_prev" => col_page = col_page.saturating_sub(1),
        "excel_col_next" => col_page += 1,
        _ => {}
    }

    let safe_idx = active_sheet.min(wb.sheets.len().saturating_sub(1));
    let sheet = &wb.sheets[safe_idx];
    let window = excel_engine::build_sheet_window(
        sheet,
        row_page,
        EXCEL_GRID_ROWS_PER_PAGE,
        col_page,
        EXCEL_GRID_COLS_PER_PAGE,
        &query,
    );

    let grid_path = join_virtual(session_dir, &format!("sheet_{safe_idx}_{render_seq}.png"))?;
    let _ = render_sheet_grid_only(
        &wb,
        safe_idx,
        EXCEL_GRID_WIDTH,
        EXCEL_GRID_HEIGHT,
        &grid_path,
        window.row_start,
        window.col_start,
        &query,
        grid_theme == "dark",
    )?;

    Ok(build_excel_patch(
        &wb,
        safe_idx,
        window.row_page,
        window.col_page,
        &query,
        &grid_theme,
        &grid_path,
        render_seq,
        reset_zoom,
        req.data_i64("gridResetSeq").unwrap_or(0) + 1,
    ))
}

fn handle_ppt_event(
    req: &PluginSurfaceV2EventRequest,
    session_dir: &str,
    src_path: &str,
    file_name: &str,
) -> Result<SurfaceV2Patch, String> {
    let pres: ParsedPresentation = load_cache_json(session_dir, "ppt.json").or_else(|_| {
        let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES)?;
        parse_presentation(&bytes, file_name, DocumentKind::from_path(file_name) == DocumentKind::PowerPointPpt)
    })?;
    let total = pres.slides.len().max(1);
    let mut active = req.data_i64("activeSlide").unwrap_or(0).max(0) as usize;
    let mut zoom = req.data_f64("slideZoom").unwrap_or(1.0);

    match req.action_id.as_str() {
        "ppt_prev" => active = active.saturating_sub(1),
        "ppt_next" => active = (active + 1).min(total - 1),
        "ppt_select_slide" => {
            if let Some(idx) = payload_usize(req, "slideIndex") {
                active = idx.min(total - 1);
            }
        }
        "ppt_zoom_in" => {
            zoom = (zoom * 1.2).clamp(0.5, 3.0);
            return Ok(SurfaceV2Patch::new().set("slideZoom", json!((zoom * 100.0).round() / 100.0)));
        }
        "ppt_zoom_out" => {
            zoom = (zoom / 1.2).clamp(0.5, 3.0);
            return Ok(SurfaceV2Patch::new().set("slideZoom", json!((zoom * 100.0).round() / 100.0)));
        }
        other if other.starts_with("ppt_jump_") => {
            if let Ok(num) = other["ppt_jump_".len()..].parse::<usize>() {
                if num >= 1 {
                    active = (num - 1).min(total - 1);
                }
            }
        }
        _ => {}
    }

    let source_bytes = if pres.is_legacy_ppt {
        None
    } else {
        read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES).ok()
    };
    let media_dir = join_virtual(session_dir, "media")?;
    let stage_path = join_virtual(session_dir, &format!("slide_{active}.png"))?;
    let _ = render_slide_image(
        &pres,
        source_bytes.as_deref(),
        active,
        PREVIEW_STAGE_WIDTH,
        &stage_path,
        &media_dir,
        false,
    )?;

    let notes = &pres.slides[active.min(total - 1)].notes;
    Ok(SurfaceV2Patch::new()
        .set("activeSlide", json!(active))
        .set("activeSlideNum", json!(active + 1))
        .set("stageImagePath", json!(stage_path))
        .set("currentNotes", json!(notes))
        .set("slideResetSeq", json!(req.data_i64("slideResetSeq").unwrap_or(0) + 1)))
}

// ── Stateless `preview-v1` Protocol (Spacebar Quick Look / Info Panel) ───────

fn handle_preview_open(req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let req: PluginPreviewOpenRequest =
        serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
    let path = req.file.effective_path();
    let name = req.file.display_name();
    let kind = DocumentKind::from_path(&name);
    let bytes = read_file_bounded(path, MAX_OFFICE_FILE_BYTES)?;

    let result = match kind {
        DocumentKind::WordDocx | DocumentKind::WordDoc => {
            let doc = parse_word_document(&bytes, &name, PageDensity::Standard)?;
            let pages: Vec<PluginPreviewPageInfo> = (0..doc.pages.len())
                .map(|i| PluginPreviewPageInfo {
                    index: i as i32,
                    width_px: Some(WORD_IMAGE_WIDTH),
                    height_px: Some(WORD_IMAGE_HEIGHT),
                    label: Some(format!("第 {} 页", i + 1)),
                })
                .collect();
            PluginPreviewOpenResult {
                page_count: pages.len() as i32,
                default_aspect_ratio: Some(WORD_IMAGE_WIDTH as f64 / WORD_IMAGE_HEIGHT as f64),
                pages: Some(pages),
                title: Some(doc.title),
                supports_zoom: true,
                warnings: if doc.warnings.is_empty() { None } else { Some(doc.warnings) },
            }
        }
        DocumentKind::Excel => {
            let wb = excel_engine::parse_workbook(&bytes, &name)?;
            let pages: Vec<PluginPreviewPageInfo> = wb
                .sheets
                .iter()
                .map(|s| PluginPreviewPageInfo {
                    index: s.meta.index as i32,
                    width_px: Some(EXCEL_GRID_WIDTH),
                    height_px: Some(EXCEL_GRID_HEIGHT),
                    label: Some(s.meta.name.clone()),
                })
                .collect();
            PluginPreviewOpenResult {
                page_count: pages.len() as i32,
                default_aspect_ratio: Some(EXCEL_GRID_WIDTH as f64 / EXCEL_GRID_HEIGHT as f64),
                pages: Some(pages),
                title: Some(wb.title),
                supports_zoom: true,
                warnings: if wb.warnings.is_empty() { None } else { Some(wb.warnings) },
            }
        }
        DocumentKind::PowerPointPptx | DocumentKind::PowerPointPpt => {
            let pres = parse_presentation(&bytes, &name, kind == DocumentKind::PowerPointPpt)?;
            let ratio = pres.aspect_ratio();
            let pages: Vec<PluginPreviewPageInfo> = pres
                .slides
                .iter()
                .map(|s| PluginPreviewPageInfo {
                    index: s.index as i32,
                    width_px: Some(PREVIEW_STAGE_WIDTH),
                    height_px: Some((PREVIEW_STAGE_WIDTH as f64 / ratio).round() as i32),
                    label: Some(s.title.clone()),
                })
                .collect();
            PluginPreviewOpenResult {
                page_count: pages.len() as i32,
                default_aspect_ratio: Some(ratio),
                pages: Some(pages),
                title: Some(pres.title),
                supports_zoom: true,
                warnings: if pres.warnings.is_empty() { None } else { Some(pres.warnings) },
            }
        }
        DocumentKind::Unsupported => {
            return Err(format!("不支持的预览格式：{name}"));
        }
    };

    serde_json::to_vec(&result).map_err(|e| e.to_string())
}

fn handle_preview_render(req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let req: PluginPreviewRenderRequest =
        serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
    let path = req.file.effective_path();
    let name = req.file.display_name();
    let kind = DocumentKind::from_path(&name);
    let page_idx = req.page_index.max(0) as usize;
    let out_name = format!("page-{page_idx}-{}.png", req.render_seq);
    let out_path = join_virtual(&req.output_dir, &out_name)?;
    let bytes = read_file_bounded(path, MAX_OFFICE_FILE_BYTES)?;

    let (w, h, ratio) = match kind {
        DocumentKind::WordDocx | DocumentKind::WordDoc => {
            let doc = parse_word_document(&bytes, &name, PageDensity::Standard)?;
            let tw = req.target_width_px.clamp(420, 1600);
            let th = ((tw as f64) * (WORD_IMAGE_HEIGHT as f64 / WORD_IMAGE_WIDTH as f64)).round() as i32;
            let (ow, oh) = render_word_page_canvas(&doc, page_idx, tw, th, &out_path)?;
            (ow, oh, ow as f64 / oh.max(1) as f64)
        }
        DocumentKind::Excel => {
            let wb = excel_engine::parse_workbook(&bytes, &name)?;
            let tw = req.target_width_px.clamp(480, 2000);
            let th = req.target_height_px.clamp(360, 1400);
            let (ow, oh) = render_sheet_canvas(&wb, page_idx, tw, th, &out_path, 0)?;
            (ow, oh, ow as f64 / oh.max(1) as f64)
        }
        DocumentKind::PowerPointPptx | DocumentKind::PowerPointPpt => {
            let pres = parse_presentation(&bytes, &name, kind == DocumentKind::PowerPointPpt)?;
            let tw = req.target_width_px.clamp(320, 1920);
            let media_dir = join_virtual(&req.output_dir, "media")?;
            let (ow, oh) = render_slide_image(
                &pres,
                if pres.is_legacy_ppt { None } else { Some(&bytes) },
                page_idx,
                tw,
                &out_path,
                &media_dir,
                false,
            )?;
            (ow, oh, ow as f64 / oh.max(1) as f64)
        }
        DocumentKind::Unsupported => return Err(format!("不支持的预览格式：{name}")),
    };

    let result = PluginPreviewRenderResult {
        path: out_path,
        width_px: w,
        height_px: h,
        format: Some("png".to_string()),
        page_aspect_ratio: Some(ratio),
    };
    serde_json::to_vec(&result).map_err(|e| e.to_string())
}

fn handle_preview_close(_req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    // Stateless provider: host removes `/work/preview/<sessionId>/` automatically.
    Ok(b"{}".to_vec())
}

// ── Small helpers ────────────────────────────────────────────────────────────

fn session_work_dir(work_dir: &str, invocation_id: &str) -> String {
    let base = if work_dir.trim().is_empty() { "/work" } else { work_dir };
    let tok = sanitize_session_token(invocation_id);
    format!("{}/office-{tok}", base.trim_end_matches('/'))
}

fn save_cache_json<T: serde::Serialize>(session_dir: &str, name: &str, val: &T) -> Result<(), String> {
    let path = join_virtual(session_dir, name)?;
    ensure_parent_dir(&path)?;
    let bytes = serde_json::to_vec(val).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("写入缓存失败：{e}"))
}

fn load_cache_json<T: for<'de> serde::Deserialize<'de>>(session_dir: &str, name: &str) -> Result<T, String> {
    let path = join_virtual(session_dir, name)?;
    let bytes = std::fs::read(&path).map_err(|e| format!("读取缓存失败：{e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

fn payload_usize(req: &PluginSurfaceV2EventRequest, key: &str) -> Option<usize> {
    req.payload
        .as_ref()
        .and_then(|m| m.get(key))
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .map(|u| u as usize)
}

#[allow(dead_code)]
fn _keep_helpers_used() {
    let _ = file_extension("a.docx");
    let _ = file_name_of("/in/0/a.docx");
}
