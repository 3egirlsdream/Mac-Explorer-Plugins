pub mod canvas_theme;
pub mod excel_engine;
pub mod ppt_engine;
pub mod router;
pub mod ui;
pub mod undoc_fallback;
pub mod word_engine;
mod word_layout;

#[cfg(test)]
mod tests;

use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::excel_engine::{render_sheet_canvas, ParsedWorkbook};
use crate::ppt_engine::{parse_presentation, render_slide_image, ParsedPresentation};
use crate::router::{
    file_extension, file_name_of, join_virtual, read_file_bounded, sanitize_session_token,
    write_bytes_chunked, DocumentKind,
};
use crate::ui::common::error_surface;
use crate::ui::excel_view::{build_excel_patch, build_excel_surface_with_mode};
use crate::ui::ppt_view::build_ppt_surface_with_mode;
use crate::ui::word_view::{
    build_page_chip_items, build_scroll_window_items, build_word_surface_with_images,
};
use crate::word_engine::{
    materialize_page_markdown, paginate_cached, parse_word_document, parse_word_to_cached,
    render_word_page_canvas, CachedWordDocument, PageDensity, SCROLL_WINDOW_PAGES,
    WORD_CACHE_SCHEMA_VERSION,
};

const MAX_OFFICE_FILE_BYTES: u64 = 64 * 1024 * 1024;
const PREVIEW_STAGE_WIDTH: i32 = 1280;
const PREVIEW_THUMB_WIDTH: i32 = 300;
const WORD_IMAGE_WIDTH: i32 = 1120;
const WORD_IMAGE_HEIGHT: i32 = 1584; // A4 ratio
const EXCEL_PREVIEW_WIDTH: i32 = 1480;
const EXCEL_PREVIEW_HEIGHT: i32 = 806;
const MAX_MEM_CACHE_ENTRIES: usize = 4;

#[derive(Default)]
struct SessionMemoryCache {
    words: BTreeMap<String, CachedWordDocument>,
    workbooks: BTreeMap<String, ParsedWorkbook>,
    presentations: BTreeMap<String, ParsedPresentation>,
    ppt_bytes: BTreeMap<String, Vec<u8>>,
}

thread_local! {
    static MEM_CACHE: RefCell<SessionMemoryCache> = RefCell::new(SessionMemoryCache::default());
}

fn mem_insert<T>(map: &mut BTreeMap<String, T>, key: &str, value: T) {
    if map.len() >= MAX_MEM_CACHE_ENTRIES && !map.contains_key(key) {
        if let Some(first_key) = map.keys().next().cloned() {
            map.remove(&first_key);
        }
    }
    map.insert(key.to_string(), value);
}

export_plugin!(handle);

pub fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "open_surface" => handle_open_surface(req_bytes),
        "prepare" => handle_prepare(req_bytes),
        "surface_event" => handle_surface_event(req_bytes),
        "execute" => serde_json::to_vec(&PluginResult::default()).map_err(|e| e.to_string()),
        "preview_open" => handle_preview_open(req_bytes),
        "preview_render" => handle_preview_render(req_bytes),
        "preview_close" => handle_preview_close(req_bytes),
        _ => Err(format!("不支持的插件动作：{action}")),
    }
}

fn handle_open_surface(req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let req: PluginSurfaceV2EventRequest =
        serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
    let inv = &req.invocation;
    let Some(file) = inv.files.first() else {
        let err = error_surface(
            "未选择文件",
            "请选择一个 Office 文档（Word / Excel / PPT）后重试。",
            "支持 .docx、.doc、.xlsx、.xlsm、.xlsb、.xls、.ods、.pptx、.ppt。",
        );
        return serde_json::to_vec(&err).map_err(|e| e.to_string());
    };

    let compact = req.payload_str("mode").unwrap_or("full") == "compact";
    let src_path = file.effective_path().to_string();
    let file_name = file.display_name();
    let kind = DocumentKind::from_path(&file_name);
    let session_dir = session_work_dir(&inv.work_directory, &inv.invocation_id);

    let schema = match build_surface_for_file(kind, &src_path, &file_name, &session_dir, compact) {
        Ok(s) => s,
        Err(err) => error_surface(
            "无法预览此文档",
            &err,
            "请确认文件未损坏且未加密；如果是大型文件，请检查是否超过 64 MB 预览上限。",
        ),
    };
    serde_json::to_vec(&schema).map_err(|e| e.to_string())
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

    let schema = match build_surface_for_file(kind, &src_path, &file_name, &session_dir, false) {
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
    compact: bool,
) -> Result<PluginSurfaceV2Schema, String> {
    let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES)?;
    match kind {
        DocumentKind::WordDocx | DocumentKind::WordDoc => {
            let cached = parse_word_to_cached(&bytes, file_name, Some(session_dir))?;
            let doc = paginate_cached(&cached, PageDensity::Standard);
            MEM_CACHE.with(|c| mem_insert(&mut c.borrow_mut().words, session_dir, cached.clone()));
            let default_mode = if compact { "paged" } else { "scroll" };
            Ok(build_word_surface_with_images(
                &doc,
                &cached.images,
                0,
                default_mode,
                !compact && !doc.toc.is_empty(),
                "",
                compact,
            ))
        }
        DocumentKind::Excel => {
            let wb = excel_engine::parse_workbook(&bytes, file_name)?;
            MEM_CACHE.with(|c| mem_insert(&mut c.borrow_mut().workbooks, session_dir, wb.clone()));
            Ok(build_excel_surface_with_mode(&wb, 0, 0, 0, "", compact))
        }
        DocumentKind::PowerPointPptx | DocumentKind::PowerPointPpt => {
            let pres = parse_presentation(&bytes, file_name, kind == DocumentKind::PowerPointPpt)?;
            MEM_CACHE.with(|c| {
                let mut cache = c.borrow_mut();
                mem_insert(&mut cache.presentations, session_dir, pres.clone());
                if !pres.is_legacy_ppt {
                    if cache.ppt_bytes.len() >= 2 && !cache.ppt_bytes.contains_key(session_dir) {
                        if let Some(first_key) = cache.ppt_bytes.keys().next().cloned() {
                            cache.ppt_bytes.remove(&first_key);
                        }
                    }
                    cache.ppt_bytes.insert(session_dir.to_string(), bytes.clone());
                }
            });
            let media_dir = join_virtual(session_dir, "media")?;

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

            // Only render the first thumbnail synchronously for fast initial open;
            // remaining thumbnails stream in via `ppt_load_thumbs` right after mount.
            let mut thumb_paths = Vec::with_capacity(pres.slides.len());
            for i in 0..pres.slides.len() {
                if !compact && i == 0 {
                    let tp = join_virtual(session_dir, "thumb_0.jpg")?;
                    let ok = render_slide_image(
                        &pres,
                        Some(&bytes),
                        0,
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

            Ok(build_ppt_surface_with_mode(&pres, 0, &thumb_paths, &stage_path, compact))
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
    let compact = req.data_str("surfaceMode") == Some("compact");
    let cached: CachedWordDocument = MEM_CACHE
        .with(|c| {
            c.borrow()
                .words
                .get(session_dir)
                .filter(|word| word.schema_version == WORD_CACHE_SCHEMA_VERSION)
                .cloned()
        })
        .or_else(|| {
            load_cache_json::<CachedWordDocument>(session_dir, "word_blocks.json")
                .ok()
                .filter(|word| word.schema_version == WORD_CACHE_SCHEMA_VERSION)
        })
        .map(Ok)
        .unwrap_or_else(|| {
            let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES)?;
            let c = parse_word_to_cached(&bytes, file_name, Some(session_dir))?;
            let _ = save_cache_json(session_dir, "word_blocks.json", &c);
            MEM_CACHE.with(|mc| mem_insert(&mut mc.borrow_mut().words, session_dir, c.clone()));
            Ok::<_, String>(c)
        })?;

    let mut density = PageDensity::from_str(req.data_str("density").unwrap_or("standard"));
    let mut active_page = req.data_i64("activePage").unwrap_or(0).max(0) as usize;
    let mut view_mode = req
        .data_str("viewMode")
        .unwrap_or(if compact { "paged" } else { "scroll" })
        .to_string();
    let cur_scroll_start = req.data_i64("scrollWindowStart").unwrap_or(0).max(0) as usize;
    let cur_scroll_seq = req.data_i64("scrollSeq").unwrap_or(0).max(0);
    let mut density_changed = false;
    let mut force_scroll_refresh = false;
    let mut request_scroll = false;

    if req.action_id == "word_density" {
        let next_density = PageDensity::from_str(
            req.payload_str("value")
                .or_else(|| req.data_str("density"))
                .unwrap_or("standard"),
        );
        if next_density != density {
            density = next_density;
            active_page = 0;
            density_changed = true;
            force_scroll_refresh = true;
            request_scroll = true;
        }
    }

    // Pure in-memory re-pagination: zero DOCX re-parse and zero cache rewrite!
    let doc = paginate_cached(&cached, density);
    let total = doc.pages.len().max(1);

    let mut active_toc_id = req.data_str("activeTocId").map(str::to_string);
    if req.action_id == "word_toc_jump" || req.action_id == "word_page_jump_chip" {
        // handled inside match below
    }
    match req.action_id.as_str() {
        "word_prev" => active_page = active_page.saturating_sub(1),
        "word_next" => active_page = (active_page + 1).min(total - 1),
        "word_mode" => {
            if let Some(m) = req.payload_str("value").or_else(|| req.data_str("viewMode")) {
                view_mode = m.to_string();
                if view_mode == "scroll" {
                    force_scroll_refresh = true;
                    request_scroll = true;
                }
            }
        }
        "word_toc_jump" | "word_page_jump_chip" => {
            let item_prefix = if req.action_id == "word_toc_jump" {
                "toc:"
            } else {
                "page:"
            };
            if let Some(idx) = payload_usize(req, "pageIndex", item_prefix)
                .or_else(|| req.data_i64("clickedPage").filter(|v| *v >= 0).map(|v| v as usize))
            {
                active_page = idx.min(total - 1);
                if req.action_id == "word_toc_jump" {
                    active_toc_id = req
                        .payload_str("tocId")
                        .or_else(|| req.payload_str("itemId"))
                        .map(str::to_string);
                }
                if view_mode == "scroll" {
                    request_scroll = true;
                }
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
                    if view_mode == "scroll" {
                        request_scroll = true;
                    }
                }
            }
        }
        "word_scroll_prev_window" => {
            active_page = cur_scroll_start.saturating_sub(SCROLL_WINDOW_PAGES);
            force_scroll_refresh = true;
            request_scroll = true;
        }
        "word_scroll_next_window" => {
            active_page = (cur_scroll_start + SCROLL_WINDOW_PAGES).min(total - 1);
            force_scroll_refresh = true;
            request_scroll = true;
        }
        _ => {}
    }

    let safe_page = active_page.min(total - 1);
    let page = &doc.pages[safe_page];
    let page_md = materialize_page_markdown(&page.markdown, &cached.images, true);

    let mut patch = SurfaceV2Patch::new()
        .set("activePage", json!(safe_page))
        .set("activePageNum", json!(safe_page + 1))
        .set("pageCount", json!(total))
        .set("pageWordCount", json!(page.word_count))
        .set("totalWords", json!(doc.total_words))
        .set("viewMode", json!(view_mode))
        .set("density", json!(doc.density))
        .set("pageMarkdown", json!(page_md))
        .set("jumpPageText", json!((safe_page + 1).to_string()))
        .set("scrollTargetId", json!(format!("sp-{safe_page}")));

    if request_scroll && !compact {
        patch = patch.set("scrollSeq", json!(cur_scroll_seq + 1));
    }

    if let Some(toc_id) = active_toc_id.filter(|s| !s.is_empty()) {
        patch = patch.set("activeTocId", json!(toc_id));
    } else if !compact && req.action_id != "word_toc_jump" {
        if let Some(first_on_page) = doc.toc.iter().find(|t| t.page_index == safe_page) {
            patch = patch.set("activeTocId", json!(first_on_page.id));
        }
    }

    if !compact {
        patch = patch.set("pageChips", Value::Array(build_page_chip_items(safe_page, total)));
    }

    if density_changed && !compact {
        let toc_items: Vec<Value> = doc
            .toc
            .iter()
            .map(|t| {
                json!({
                    "id": t.id,
                    "level": t.level,
                    "title": t.title,
                    "indent": match t.level { 1 => "0", 2 => "12", _ => "24" },
                    "pageIndex": t.page_index,
                    "pageNum": t.page_index + 1,
                })
            })
            .collect();
        patch = patch
            .set("tocCount", json!(toc_items.len()))
            .set("toc", Value::Array(toc_items));
    }

    let outside_window =
        safe_page < cur_scroll_start || safe_page >= cur_scroll_start + SCROLL_WINDOW_PAGES;
    if !compact && (force_scroll_refresh || (view_mode == "scroll" && outside_window)) {
        let (scroll_start, scroll_end, scroll_items) =
            build_scroll_window_items(&doc, &cached.images, safe_page);
        patch = patch
            .set("scrollPages", Value::Array(scroll_items))
            .set("scrollWindowStart", json!(scroll_start))
            .set(
                "scrollWindowLabel",
                json!(format!(
                    "当前显示第 {}–{} 页 / 共 {} 页",
                    scroll_start + 1,
                    scroll_end,
                    total
                )),
            )
            .set("hasPrevScrollWindow", json!(scroll_start > 0))
            .set("hasNextScrollWindow", json!(scroll_end < total));
    }

    if view_mode == "image" {
        let img_path =
            join_virtual(session_dir, &format!("word_p{safe_page}_{}.png", doc.density))?;
        let _ = render_word_page_canvas(&doc, safe_page, WORD_IMAGE_WIDTH, WORD_IMAGE_HEIGHT, &img_path)?;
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
    let compact = req.data_str("surfaceMode") == Some("compact");
    let wb: ParsedWorkbook = MEM_CACHE
        .with(|c| c.borrow().workbooks.get(session_dir).cloned())
        .or_else(|| load_cache_json(session_dir, "excel.json").ok())
        .map(Ok)
        .unwrap_or_else(|| {
            let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES)?;
            let w = excel_engine::parse_workbook(&bytes, file_name)?;
            let _ = save_cache_json(session_dir, "excel.json", &w);
            MEM_CACHE.with(|mc| mem_insert(&mut mc.borrow_mut().workbooks, session_dir, w.clone()));
            Ok::<_, String>(w)
        })?;

    let mut active_sheet = req.data_i64("activeSheet").unwrap_or(0).max(0) as usize;
    let mut row_page = req.data_i64("rowPage").unwrap_or(0).max(0) as usize;
    let mut col_page = req.data_i64("colPage").unwrap_or(0).max(0) as usize;
    let mut query = req.data_str("searchQuery").unwrap_or("").to_string();

    match req.action_id.as_str() {
        "excel_sheet_select" => {
            if let Some(idx) = payload_usize(req, "sheetIndex", "sheet:")
                .or_else(|| req.data_i64("clickedSheet").filter(|v| *v >= 0).map(|v| v as usize))
            {
                active_sheet = idx.min(wb.sheets.len().saturating_sub(1));
                row_page = 0;
                col_page = 0;
            }
        }
        "excel_sheet_prev" => {
            active_sheet = active_sheet.saturating_sub(1);
            row_page = 0;
            col_page = 0;
        }
        "excel_sheet_next" => {
            active_sheet = (active_sheet + 1).min(wb.sheets.len().saturating_sub(1));
            row_page = 0;
            col_page = 0;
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
            }
        }
        "excel_search" => {
            if let Some(q) = req.payload_str("value").or_else(|| req.data_str("searchQuery")) {
                query = q.to_string();
            }
            row_page = 0;
        }
        "excel_row_prev" => row_page = row_page.saturating_sub(1),
        "excel_row_next" => row_page += 1,
        "excel_col_prev" => col_page = col_page.saturating_sub(1),
        "excel_col_next" => col_page += 1,
        _ => {}
    }

    let safe_idx = active_sheet.min(wb.sheets.len().saturating_sub(1));
    Ok(build_excel_patch(&wb, safe_idx, row_page, col_page, &query, compact))
}

fn handle_ppt_event(
    req: &PluginSurfaceV2EventRequest,
    session_dir: &str,
    src_path: &str,
    file_name: &str,
) -> Result<SurfaceV2Patch, String> {
    let pres: ParsedPresentation = MEM_CACHE
        .with(|c| c.borrow().presentations.get(session_dir).cloned())
        .or_else(|| load_cache_json(session_dir, "ppt.json").ok())
        .map(Ok)
        .unwrap_or_else(|| {
            let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES)?;
            let p = parse_presentation(
                &bytes,
                file_name,
                DocumentKind::from_path(file_name) == DocumentKind::PowerPointPpt,
            )?;
            let _ = save_cache_json(session_dir, "ppt.json", &p);
            MEM_CACHE.with(|mc| mem_insert(&mut mc.borrow_mut().presentations, session_dir, p.clone()));
            Ok::<_, String>(p)
        })?;
    let total = pres.slides.len().max(1);
    let mut active = req.data_i64("activeSlide").unwrap_or(0).max(0) as usize;
    let mut zoom = req.data_f64("slideZoom").unwrap_or(100.0);

    match req.action_id.as_str() {
        "ppt_prev" => active = active.saturating_sub(1),
        "ppt_next" => active = (active + 1).min(total - 1),
        "ppt_select_slide" => {
            if let Some(idx) = payload_usize(req, "slideIndex", "slide:")
                .or_else(|| req.data_i64("clickedSlide").filter(|v| *v >= 0).map(|v| v as usize))
            {
                active = idx.min(total - 1);
            }
        }
        "ppt_zoom_in" => {
            zoom = (zoom * 1.2).clamp(50.0, 300.0);
            return Ok(SurfaceV2Patch::new().set("slideZoom", json!((zoom * 100.0).round() / 100.0)));
        }
        "ppt_zoom_out" => {
            zoom = (zoom / 1.2).clamp(50.0, 300.0);
            return Ok(SurfaceV2Patch::new().set("slideZoom", json!((zoom * 100.0).round() / 100.0)));
        }
        "ppt_load_thumbs" => {
            let source_bytes = load_ppt_bytes_cached(session_dir, src_path, pres.is_legacy_ppt);
            let media_dir = join_virtual(session_dir, "media")?;
            let existing = req
                .data_model
                .as_ref()
                .and_then(|m| m.get("slides"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let cap = pres.slides.len().min(24);
            let mut updated_slides = Vec::with_capacity(pres.slides.len());
            let mut any_rendered = false;
            for (i, s) in pres.slides.iter().enumerate() {
                let mut cur_path = existing
                    .get(i)
                    .and_then(|v| v.get("thumbPath"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if i < cap && cur_path.is_empty() {
                    if let Ok(tp) = join_virtual(session_dir, &format!("thumb_{i}.jpg")) {
                        if render_slide_image(
                            &pres,
                            source_bytes.as_deref(),
                            i,
                            PREVIEW_THUMB_WIDTH,
                            &tp,
                            &media_dir,
                            true,
                        )
                        .is_ok()
                        {
                            cur_path = tp;
                            any_rendered = true;
                        }
                    }
                }
                updated_slides.push(json!({
                    "id": format!("slide:{i}"),
                    "index": i,
                    "num": i + 1,
                    "title": s.title,
                    "hasNotes": !s.notes.is_empty(),
                    "thumbPath": cur_path,
                }));
            }
            let mut patch = SurfaceV2Patch::new();
            if any_rendered {
                patch = patch.set("slides", Value::Array(updated_slides));
            }
            return Ok(patch);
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

    let source_bytes = load_ppt_bytes_cached(session_dir, src_path, pres.is_legacy_ppt);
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

fn load_ppt_bytes_cached(session_dir: &str, src_path: &str, is_legacy_ppt: bool) -> Option<Vec<u8>> {
    if is_legacy_ppt {
        return None;
    }
    if let Some(cached) = MEM_CACHE.with(|c| c.borrow().ppt_bytes.get(session_dir).cloned()) {
        return Some(cached);
    }
    let bytes = read_file_bounded(src_path, MAX_OFFICE_FILE_BYTES).ok()?;
    MEM_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        if cache.ppt_bytes.len() >= 2 && !cache.ppt_bytes.contains_key(session_dir) {
            if let Some(first_key) = cache.ppt_bytes.keys().next().cloned() {
                cache.ppt_bytes.remove(&first_key);
            }
        }
        cache.ppt_bytes.insert(session_dir.to_string(), bytes.clone());
    });
    Some(bytes)
}

// ── Stateless `preview-v1` Protocol (HiDPI fallback) ─────────────────────────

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
                warnings: None,
            }
        }
        DocumentKind::Excel => {
            let wb = excel_engine::parse_workbook(&bytes, &name)?;
            let pages: Vec<PluginPreviewPageInfo> = wb
                .sheets
                .iter()
                .map(|s| PluginPreviewPageInfo {
                    index: s.meta.index as i32,
                    width_px: Some(EXCEL_PREVIEW_WIDTH),
                    height_px: Some(EXCEL_PREVIEW_HEIGHT),
                    label: Some(s.meta.name.clone()),
                })
                .collect();
            PluginPreviewOpenResult {
                page_count: pages.len() as i32,
                default_aspect_ratio: Some(EXCEL_PREVIEW_WIDTH as f64 / EXCEL_PREVIEW_HEIGHT as f64),
                pages: Some(pages),
                title: Some(wb.title),
                supports_zoom: true,
                warnings: None,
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
                warnings: None,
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
            let tw = req.target_width_px.clamp(420, 3200);
            let th = ((tw as f64) * (WORD_IMAGE_HEIGHT as f64 / WORD_IMAGE_WIDTH as f64)).round() as i32;
            let (ow, oh) = render_word_page_canvas(&doc, page_idx, tw, th, &out_path)?;
            (ow, oh, ow as f64 / oh.max(1) as f64)
        }
        DocumentKind::Excel => {
            let wb = excel_engine::parse_workbook(&bytes, &name)?;
            let tw = req.target_width_px.clamp(480, 4096);
            let th = req.target_height_px.clamp(360, 4096);
            let (ow, oh) = render_sheet_canvas(&wb, page_idx, tw, th, &out_path, 0, req.scale_factor)?;
            (ow, oh, ow as f64 / oh.max(1) as f64)
        }
        DocumentKind::PowerPointPptx | DocumentKind::PowerPointPpt => {
            let pres = parse_presentation(&bytes, &name, kind == DocumentKind::PowerPointPpt)?;
            let tw = req.target_width_px.clamp(320, 3840);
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
    let bytes = serde_json::to_vec(val).map_err(|e| e.to_string())?;
    write_bytes_chunked(&path, &bytes)
}

fn load_cache_json<T: for<'de> serde::Deserialize<'de>>(session_dir: &str, name: &str) -> Result<T, String> {
    let path = join_virtual(session_dir, name)?;
    let bytes = std::fs::read(&path).map_err(|e| format!("读取缓存失败：{e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

fn payload_usize(
    req: &PluginSurfaceV2EventRequest,
    key: &str,
    item_id_prefix: &str,
) -> Option<usize> {
    let explicit = req
        .payload
        .as_ref()
        .and_then(|m| m.get(key))
        .and_then(json_usize);
    explicit.or_else(|| {
        req.payload
            .as_ref()
            .and_then(|m| m.get("itemId"))
            .and_then(Value::as_str)
            .and_then(|item_id| parse_prefixed_index(item_id, item_id_prefix))
    })
}

fn json_usize(value: &Value) -> Option<usize> {
    value
        .as_u64()
        .map(|n| n as usize)
        .or_else(|| value.as_f64().filter(|n| *n >= 0.0).map(|n| n as usize))
        .or_else(|| value.as_str().and_then(|text| text.parse::<usize>().ok()))
}

fn parse_prefixed_index(item_id: &str, prefix: &str) -> Option<usize> {
    item_id
        .strip_prefix(prefix)?
        .split(':')
        .next()?
        .parse::<usize>()
        .ok()
}

#[allow(dead_code)]
fn _keep_helpers_used() {
    let _ = file_extension("a.docx");
    let _ = file_name_of("/in/0/a.docx");
}
