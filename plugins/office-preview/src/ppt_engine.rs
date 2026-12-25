use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Cursor, Read};

use crate::canvas_theme::{
    self, contrasting_text_color, gradient_layer, image_layer, line_layer, normalize_hex_color,
    rect_layer, rect_shadow_layer, render_canvas_to_file, text_layer, truncate_to_width,
    with_alpha, wrap_text_lines, CANVAS_DIVIDER, CANVAS_INK, CANVAS_MUTED, CANVAS_SUBTLE,
    PAPER_BG, PPT_ORANGE, PPT_ORANGE_SOFT,
};
use crate::router::{file_name_of, join_virtual};

/// Default 16:9 slide size in EMU (12,192,000 × 6,858,000).
const DEFAULT_SLIDE_CX: f64 = 12_192_000.0;
const DEFAULT_SLIDE_CY: f64 = 6_858_000.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptThemeColors {
    pub dk1: String,
    pub lt1: String,
    pub dk2: String,
    pub lt2: String,
    pub accent1: String,
    pub accent2: String,
    pub accent3: String,
    pub accent4: String,
    pub accent5: String,
    pub accent6: String,
}

impl Default for PptThemeColors {
    fn default() -> Self {
        Self {
            dk1: "#1E293B".to_string(),
            lt1: "#FFFFFF".to_string(),
            dk2: "#334155".to_string(),
            lt2: "#F1F5F9".to_string(),
            accent1: PPT_ORANGE.to_string(),
            accent2: "#2563EB".to_string(),
            accent3: "#16A34A".to_string(),
            accent4: "#D97706".to_string(),
            accent5: "#7C3AED".to_string(),
            accent6: "#0891B2".to_string(),
        }
    }
}

impl PptThemeColors {
    pub fn resolve_scheme(&self, name: &str) -> &str {
        match name {
            "dk1" | "tx1" => &self.dk1,
            "lt1" | "bg1" => &self.lt1,
            "dk2" | "tx2" => &self.dk2,
            "lt2" | "bg2" => &self.lt2,
            "accent1" => &self.accent1,
            "accent2" => &self.accent2,
            "accent3" => &self.accent3,
            "accent4" => &self.accent4,
            "accent5" => &self.accent5,
            "accent6" => &self.accent6,
            _ => &self.dk1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideParagraph {
    pub text: String,
    pub font_size_pt: f64,
    pub bold: bool,
    pub color: Option<String>,
    pub align: String,
    pub is_bullet: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SlideElement {
    Shape {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        fill: Option<String>,
        gradient_end: Option<String>,
        stroke: Option<String>,
        stroke_width_pt: f64,
        rounded: bool,
        paragraphs: Vec<SlideParagraph>,
        valign: String,
    },
    Image {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        zip_path: String,
    },
    Table {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        rows: Vec<Vec<String>>,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        color: String,
        stroke_width_pt: f64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedSlide {
    pub index: usize,
    pub title: String,
    pub background: Option<String>,
    pub background_end: Option<String>,
    pub background_image: Option<String>,
    pub elements: Vec<SlideElement>,
    pub fallback_bullets: Vec<String>,
    pub fallback_tables: Vec<Vec<Vec<String>>>,
    pub notes: String,
    pub search_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedPresentation {
    pub title: String,
    pub format_badge: String,
    pub slide_cx: f64,
    pub slide_cy: f64,
    pub aspect_label: String,
    pub theme_name: String,
    pub theme: PptThemeColors,
    pub slides: Vec<ParsedSlide>,
    pub warnings: Vec<String>,
    pub is_legacy_ppt: bool,
}

impl ParsedPresentation {
    pub fn aspect_ratio(&self) -> f64 {
        if self.slide_cy > 0.0 {
            (self.slide_cx / self.slide_cy).clamp(0.75, 2.5)
        } else {
            16.0 / 9.0
        }
    }
}

pub fn parse_presentation(bytes: &[u8], file_name: &str, is_legacy_ppt: bool) -> Result<ParsedPresentation, String> {
    if is_legacy_ppt {
        return parse_legacy_ppt(bytes, file_name);
    }
    match parse_pptx(bytes, file_name) {
        Ok(p) if !p.slides.is_empty() => Ok(p),
        Ok(_) => Err("演示文稿不包含任何幻灯片。".to_string()),
        Err(err) => {
            // Fall back to `undoc` section extraction if XML layout parsing hits an unexpected variant.
            let mut legacy = parse_legacy_with_undoc(bytes, "pptx", file_name, "PPTX")?;
            legacy.warnings.push(format!("部分版式已启用简化呈现（{err}）"));
            Ok(legacy)
        }
    }
}

fn parse_pptx(bytes: &[u8], file_name: &str) -> Result<ParsedPresentation, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("无法打开 PPTX：{e}"))?;
    let pres_xml = read_zip_string(&mut zip, "ppt/presentation.xml")
        .ok_or_else(|| "缺少 ppt/presentation.xml".to_string())?;
    let pres_rels = read_zip_string(&mut zip, "ppt/_rels/presentation.xml.rels")
        .map(|s| parse_rels(&s))
        .unwrap_or_default();

    let (slide_cx, slide_cy, slide_rids) = parse_presentation_xml(&pres_xml);
    let aspect_label = describe_aspect(slide_cx, slide_cy);

    let (theme_name, theme) = find_first_theme(&mut zip);

    // Also pull notes & fallback text from `undoc::pptx::PptxParser` (great for notes & reading order)
    let undoc_doc = undoc::pptx::PptxParser::from_bytes(bytes.to_vec())
        .and_then(|mut p| p.parse())
        .ok();

    let mut slides = Vec::with_capacity(slide_rids.len());
    for (idx, rid) in slide_rids.iter().enumerate() {
        let Some(target) = pres_rels.get(rid) else {
            continue;
        };
        let slide_zip_path = normalize_ppt_zip_path("ppt/", target);
        let Some(slide_xml) = read_zip_string(&mut zip, &slide_zip_path) else {
            continue;
        };
        let slide_rels_path = rels_path_for(&slide_zip_path);
        let slide_rels = read_zip_string(&mut zip, &slide_rels_path)
            .map(|s| parse_rels(&s))
            .unwrap_or_default();

        // Extract layout/master background if slide doesn't define one
        let (mut bg, mut bg_end, mut bg_img) = parse_background_xml(&slide_xml, &slide_zip_path, &slide_rels, &theme);
        if bg.is_none() && bg_img.is_none() {
            if let Some(layout_target) = find_rel_by_prefix(&slide_rels, "slideLayout") {
                let layout_path = normalize_ppt_zip_path("ppt/slides/", layout_target);
                if let Some(layout_xml) = read_zip_string(&mut zip, &layout_path) {
                    let layout_rels = read_zip_string(&mut zip, &rels_path_for(&layout_path))
                        .map(|s| parse_rels(&s))
                        .unwrap_or_default();
                    let lb = parse_background_xml(&layout_xml, &layout_path, &layout_rels, &theme);
                    bg = lb.0;
                    bg_end = lb.1;
                    bg_img = lb.2;
                }
            }
        }

        let elements = parse_slide_elements(&slide_xml, &slide_zip_path, &slide_rels, slide_cx, slide_cy, &theme);

        let mut notes = String::new();
        let mut fallback_bullets = Vec::new();
        let mut fallback_tables = Vec::new();
        let mut title = String::new();

        if let Some(doc) = &undoc_doc {
            if let Some(sec) = doc.sections.get(idx) {
                if let Some(n) = sec.name.as_deref().filter(|s| !s.trim().is_empty()) {
                    title = n.trim().to_string();
                }
                for blk in &sec.content {
                    match blk {
                        undoc::model::Block::Paragraph(p) => {
                            let t = p.plain_text().trim().to_string();
                            if !t.is_empty() {
                                if title.is_empty() {
                                    title = truncate_to_width(&t, 24.0);
                                }
                                fallback_bullets.push(t);
                            }
                        }
                        undoc::model::Block::Table(tb) => {
                            let rows: Vec<Vec<String>> = tb
                                .rows
                                .iter()
                                .map(|r| r.cells.iter().map(|c| c.plain_text().trim().to_string()).collect())
                                .collect();
                            if !rows.is_empty() {
                                fallback_tables.push(rows);
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(ns) = &sec.notes {
                    let joined = ns
                        .iter()
                        .map(|n| n.plain_text().trim().to_string())
                        .filter(|n| !n.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n");
                    notes = joined;
                }
            }
        }

        // Also pull notes directly from notesSlide rel in case undoc leaves them empty
        if notes.is_empty() {
            if let Some(notes_target) = find_rel_by_prefix(&slide_rels, "notesSlide") {
                let notes_path = normalize_ppt_zip_path("ppt/slides/", notes_target);
                if let Some(notes_xml) = read_zip_string(&mut zip, &notes_path) {
                    notes = extract_plain_notes(&notes_xml);
                }
            }
        }

        if title.is_empty() {
            title = infer_slide_title(&elements).unwrap_or_else(|| format!("幻灯片 {}", idx + 1));
        }
        let search_text = format!(
            "{} {} {}",
            title,
            fallback_bullets.join(" "),
            notes
        )
        .to_lowercase();

        slides.push(ParsedSlide {
            index: idx,
            title,
            background: bg,
            background_end: bg_end,
            background_image: bg_img,
            elements,
            fallback_bullets,
            fallback_tables,
            notes,
            search_text,
        });
    }

    Ok(ParsedPresentation {
        title: file_name_of(file_name),
        format_badge: "PPTX".to_string(),
        slide_cx,
        slide_cy,
        aspect_label,
        theme_name,
        theme,
        slides,
        warnings: Vec::new(),
        is_legacy_ppt: false,
    })
}

fn parse_legacy_ppt(bytes: &[u8], file_name: &str) -> Result<ParsedPresentation, String> {
    let mut pres = parse_legacy_with_undoc(bytes, "ppt", file_name, "PPT")?;
    pres.is_legacy_ppt = true;
    pres.warnings.push("传统 .ppt 二进制格式已使用精排版式卡片还原。".to_string());
    Ok(pres)
}

fn parse_legacy_with_undoc(
    bytes: &[u8],
    ext: &str,
    file_name: &str,
    badge: &str,
) -> Result<ParsedPresentation, String> {
    let doc = crate::undoc_fallback::parse_document(bytes, ext)?;
    let mut slides = Vec::new();
    for (idx, sec) in doc.sections.iter().enumerate() {
        let mut bullets = Vec::new();
        let mut tables = Vec::new();
        let mut title = sec.name.clone().unwrap_or_default().trim().to_string();
        for blk in &sec.content {
            match blk {
                undoc::model::Block::Paragraph(p) => {
                    let t = p.plain_text().trim().to_string();
                    if !t.is_empty() {
                        if title.is_empty() {
                            title = t.clone();
                        } else {
                            bullets.push(t);
                        }
                    }
                }
                undoc::model::Block::Table(tb) => {
                    let rows: Vec<Vec<String>> = tb
                        .rows
                        .iter()
                        .map(|r| r.cells.iter().map(|c| c.plain_text().trim().to_string()).collect())
                        .collect();
                    if !rows.is_empty() {
                        tables.push(rows);
                    }
                }
                _ => {}
            }
        }
        if title.is_empty() {
            title = format!("第 {} 页", idx + 1);
        }
        let notes = sec
            .notes
            .as_ref()
            .map(|n| {
                n.iter()
                    .map(|p| p.plain_text().trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let search_text = format!("{title} {} {notes}", bullets.join(" ")).to_lowercase();
        slides.push(ParsedSlide {
            index: idx,
            title,
            background: None,
            background_end: None,
            background_image: None,
            elements: Vec::new(),
            fallback_bullets: bullets,
            fallback_tables: tables,
            notes,
            search_text,
        });
    }
    if slides.is_empty() {
        return Err("演示文稿未提取到幻灯片内容。".to_string());
    }
    Ok(ParsedPresentation {
        title: file_name_of(file_name),
        format_badge: badge.to_string(),
        slide_cx: DEFAULT_SLIDE_CX,
        slide_cy: DEFAULT_SLIDE_CY,
        aspect_label: "16:9".to_string(),
        theme_name: "Office".to_string(),
        theme: PptThemeColors::default(),
        slides,
        warnings: Vec::new(),
        is_legacy_ppt: ext == "ppt",
    })
}

/// Renders one slide (either high-res stage PNG or compact thumbnail PNG) via Host Skia `canvas.render`.
/// Extracts any referenced images from `source_bytes` (PPTX zip) into `media_dir` on demand.
pub fn render_slide_image(
    pres: &ParsedPresentation,
    source_bytes: Option<&[u8]>,
    slide_index: usize,
    width_px: i32,
    output_path: &str,
    media_dir: &str,
    is_thumbnail: bool,
) -> Result<(i32, i32), String> {
    let slide = pres
        .slides
        .get(slide_index)
        .or_else(|| pres.slides.first())
        .ok_or_else(|| "幻灯片页码超出范围。".to_string())?;

    let w = width_px.clamp(160, 2048) as f64;
    let h = (w / pres.aspect_ratio()).round().clamp(100.0, 2048.0);
    let scale = w / 960.0; // Base design coordinate: 960 × (960 / aspect)

    let mut extracted_media: HashMap<String, String> = HashMap::new();
    if !pres.is_legacy_ppt {
        if let Some(bytes) = source_bytes {
            let mut needed: Vec<&str> = Vec::new();
            if let Some(bg_zip) = slide.background_image.as_deref() {
                needed.push(bg_zip);
            }
            for el in &slide.elements {
                if let SlideElement::Image { zip_path, .. } = el {
                    needed.push(zip_path.as_str());
                }
            }
            if !needed.is_empty() {
                extract_media_subset(bytes, &needed, media_dir, &mut extracted_media);
            }
        }
    }

    let bg_color = slide
        .background
        .as_deref()
        .unwrap_or(&pres.theme.lt1);

    let mut layers: Vec<Value> = Vec::new();

    if let Some(bg_end) = &slide.background_end {
        layers.push(gradient_layer(0.0, 0.0, w, h, bg_color, bg_end, false, 0.0));
    } else if let Some(bg_zip) = &slide.background_image {
        if let Some(vp) = extracted_media.get(bg_zip) {
            layers.push(image_layer(vp, 0.0, 0.0, w, h, "cover", 0.0));
        }
    }

    if !slide.elements.is_empty() && !pres.is_legacy_ppt {
        render_pptx_elements(slide, pres, w, h, scale, &extracted_media, &mut layers);
    } else {
        render_designed_template_slide(slide, pres, w, h, scale, is_thumbnail, &mut layers);
    }

    // Subtle crisp slide page badge on full stage when not cluttered
    if !is_thumbnail {
        let badge_text = format!("{} / {}", slide_index + 1, pres.slides.len());
        let text_col = if contrasting_text_color(bg_color) == "#FFFFFF" {
            "#E2E8F0"
        } else {
            CANVAS_SUBTLE
        };
        layers.push(text_layer(
            &badge_text,
            w - 18.0 * scale,
            h - 22.0 * scale,
            10.5 * scale,
            "medium",
            text_col,
            "right",
            None,
        ));
    }

    let fmt = if is_thumbnail { "jpg" } else { "png" };
    let quality = if is_thumbnail { 82 } else { 94 };
    render_canvas_to_file(
        w.round() as i32,
        h.round() as i32,
        bg_color,
        output_path,
        fmt,
        quality,
        layers,
    )
}

fn render_pptx_elements(
    slide: &ParsedSlide,
    pres: &ParsedPresentation,
    w: f64,
    h: f64,
    scale: f64,
    extracted_media: &HashMap<String, String>,
    layers: &mut Vec<Value>,
) {
    let mut rendered_any_visible = false;
    for el in &slide.elements {
        match el {
            SlideElement::Shape {
                x,
                y,
                w: ew,
                h: eh,
                fill,
                gradient_end,
                stroke,
                stroke_width_pt,
                rounded,
                paragraphs,
                valign,
            } => {
                let px = x * w;
                let py = y * h;
                let pw = ew * w;
                let ph = eh * h;
                if pw < 1.0 || ph < 1.0 {
                    continue;
                }
                let radius = if *rounded { (pw.min(ph) * 0.08).min(16.0 * scale) } else { 0.0 };
                if let (Some(f), Some(ge)) = (fill, gradient_end) {
                    layers.push(gradient_layer(px, py, pw, ph, f, ge, false, radius));
                    rendered_any_visible = true;
                } else if fill.is_some() || stroke.is_some() {
                    layers.push(rect_layer(
                        px,
                        py,
                        pw,
                        ph,
                        fill.as_deref(),
                        stroke.as_deref(),
                        (*stroke_width_pt * scale).max(0.8),
                        radius,
                    ));
                    rendered_any_visible = true;
                }
                if !paragraphs.is_empty() {
                    rendered_any_visible = true;
                    let pad_x = (8.0 * scale).min(pw * 0.08);
                    let pad_y = (6.0 * scale).min(ph * 0.08);
                    let default_txt_col = fill
                        .as_deref()
                        .or(slide.background.as_deref())
                        .map(contrasting_text_color)
                        .unwrap_or(CANVAS_INK);
                    render_paragraphs_in_box(
                        paragraphs,
                        px + pad_x,
                        py + pad_y,
                        (pw - pad_x * 2.0).max(16.0),
                        (ph - pad_y * 2.0).max(12.0),
                        scale,
                        default_txt_col,
                        valign,
                        layers,
                    );
                }
            }
            SlideElement::Image {
                x,
                y,
                w: ew,
                h: eh,
                zip_path,
            } => {
                if let Some(vp) = extracted_media.get(zip_path) {
                    layers.push(image_layer(vp, x * w, y * h, ew * w, eh * h, "contain", 0.0));
                    rendered_any_visible = true;
                } else {
                    layers.push(rect_layer(
                        x * w,
                        y * h,
                        ew * w,
                        eh * h,
                        Some("#F1F5F9"),
                        Some("#CBD5E1"),
                        1.0,
                        4.0 * scale,
                    ));
                    layers.push(text_layer(
                        "图片",
                        (x + ew * 0.5) * w,
                        (y + eh * 0.5) * h - 7.0 * scale,
                        11.0 * scale,
                        "medium",
                        CANVAS_SUBTLE,
                        "center",
                        None,
                    ));
                }
            }
            SlideElement::Table { x, y, w: ew, h: eh, rows } => {
                if rows.is_empty() {
                    continue;
                }
                rendered_any_visible = true;
                draw_slide_table(rows, x * w, y * h, ew * w, eh * h, scale, &pres.theme.accent1, layers);
            }
            SlideElement::Line {
                x1,
                y1,
                x2,
                y2,
                color,
                stroke_width_pt,
            } => {
                layers.push(line_layer(
                    x1 * w,
                    y1 * h,
                    x2 * w,
                    y2 * h,
                    (*stroke_width_pt * scale).max(0.8),
                    color,
                ));
                rendered_any_visible = true;
            }
        }
    }

    if !rendered_any_visible && (!slide.fallback_bullets.is_empty() || !slide.title.is_empty()) {
        render_designed_template_slide(slide, pres, w, h, scale, false, layers);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_paragraphs_in_box(
    paragraphs: &[SlideParagraph],
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    scale: f64,
    default_color: &str,
    valign: &str,
    layers: &mut Vec<Value>,
) {
    // Convert pt (relative to 720x405 or ~960x540 slide) smoothly
    let mut blocks: Vec<(String, f64, &'static str, String, &str, f64)> = Vec::new();
    let mut total_h = 0.0;
    for p in paragraphs {
        let raw = p.text.trim();
        if raw.is_empty() {
            total_h += 8.0 * scale;
            continue;
        }
        let fs = (p.font_size_pt * 1.08 * scale).clamp(8.5 * scale, 54.0 * scale);
        let display = if p.is_bullet {
            format!("• {raw}")
        } else {
            raw.to_string()
        };
        let max_chars = (w / (fs * 0.56)).max(4.0);
        let lines = wrap_text_lines(&display, max_chars, 12);
        let line_h = fs * 1.32;
        let col = p.color.clone().unwrap_or_else(|| default_color.to_string());
        let wt = if p.bold { "bold" } else { "regular" };
        for ln in lines {
            if total_h + line_h > h + line_h * 0.4 {
                break;
            }
            blocks.push((ln, fs, wt, col.clone(), p.align.as_str(), line_h));
            total_h += line_h;
        }
        total_h += fs * 0.22;
    }

    let mut cy = match valign {
        "ctr" | "middle" => y + ((h - total_h).max(0.0)) * 0.5,
        "b" | "bottom" => y + (h - total_h).max(0.0),
        _ => y,
    };

    for (ln, fs, wt, col, align, lh) in blocks {
        let tx = match align {
            "center" => x + w * 0.5,
            "right" => x + w,
            _ => x,
        };
        layers.push(text_layer(&ln, tx, cy, fs, wt, &col, align, Some(w)));
        cy += lh;
    }
}

/// Polished PowerPoint-deck template used for legacy `.ppt` and text-only slides.
fn render_designed_template_slide(
    slide: &ParsedSlide,
    pres: &ParsedPresentation,
    w: f64,
    h: f64,
    scale: f64,
    is_thumbnail: bool,
    layers: &mut Vec<Value>,
) {
    let accent = &pres.theme.accent1;
    let is_cover = slide.index == 0;

    if is_cover {
        layers.push(gradient_layer(0.0, 0.0, w, h, "#FFFBF7", "#FFF1EB", true, 0.0));
        layers.push(rect_layer(0.0, 0.0, 14.0 * scale, h, Some(accent), None, 0.0, 0.0));
        layers.push(rect_layer(w * 0.68, -h * 0.16, w * 0.48, w * 0.48, Some(&with_alpha(accent, 0.08)), None, 0.0, w * 0.24));
        layers.push(rect_layer(64.0 * scale, h * 0.26, 62.0 * scale, 6.0 * scale, Some(accent), None, 0.0, 3.0 * scale));
        let title_lines = wrap_text_lines(&slide.title, (w * 0.72) / (26.0 * scale), 3);
        let mut ty = h * 0.32;
        for ln in title_lines {
            layers.push(text_layer(&ln, 64.0 * scale, ty, 38.0 * scale, "bold", CANVAS_INK, "left", Some(w - 130.0 * scale)));
            ty += 50.0 * scale;
        }
        let subtitle = slide.fallback_bullets.first().cloned().unwrap_or_else(|| pres.title.clone());
        layers.push(text_layer(
            &truncate_to_width(&subtitle, 56.0),
            64.0 * scale,
            ty + 14.0 * scale,
            17.0 * scale,
            "regular",
            CANVAS_MUTED,
            "left",
            Some(w - 130.0 * scale),
        ));
        return;
    }

    // Content slide
    layers.push(rect_layer(0.0, 0.0, w, h, Some(PAPER_BG), None, 0.0, 0.0));
    layers.push(rect_layer(0.0, 0.0, w, 6.0 * scale, Some(accent), None, 0.0, 0.0));
    layers.push(rect_layer(48.0 * scale, 36.0 * scale, 5.0 * scale, 32.0 * scale, Some(accent), None, 0.0, 2.5 * scale));
    layers.push(text_layer(
        &truncate_to_width(&slide.title, 42.0),
        64.0 * scale,
        36.0 * scale,
        24.0 * scale,
        "bold",
        CANVAS_INK,
        "left",
        Some(w - 120.0 * scale),
    ));
    layers.push(line_layer(48.0 * scale, 84.0 * scale, w - 48.0 * scale, 84.0 * scale, 1.0, CANVAS_DIVIDER));

    let body_top = 104.0 * scale;
    let body_h = h - body_top - 42.0 * scale;
    if !slide.fallback_tables.is_empty() && slide.fallback_bullets.len() <= 2 {
        draw_slide_table(
            &slide.fallback_tables[0],
            48.0 * scale,
            body_top + 6.0 * scale,
            w - 96.0 * scale,
            body_h.min(340.0 * scale),
            scale,
            accent,
            layers,
        );
    } else if slide.fallback_bullets.is_empty() {
        layers.push(text_layer(
            "此幻灯片无文本内容",
            w * 0.5,
            h * 0.5,
            15.0 * scale,
            "medium",
            CANVAS_SUBTLE,
            "center",
            None,
        ));
    } else {
        layers.push(rect_shadow_layer(
            48.0 * scale,
            body_top,
            w - 96.0 * scale,
            body_h,
            "#FAFAFC",
            10.0 * scale,
            4.0 * scale,
            12.0 * scale,
            "#140F172A",
        ));
        let mut cy = body_top + 24.0 * scale;
        let max_items = if is_thumbnail { 5 } else { 9 };
        for bullet in slide.fallback_bullets.iter().take(max_items) {
            if cy + 28.0 * scale > body_top + body_h - 14.0 * scale {
                break;
            }
            layers.push(rect_layer(72.0 * scale, cy + 7.0 * scale, 6.0 * scale, 6.0 * scale, Some(accent), None, 0.0, 3.0 * scale));
            let lines = wrap_text_lines(bullet, (w - 170.0 * scale) / (10.2 * scale), 2);
            for ln in lines {
                layers.push(text_layer(&ln, 90.0 * scale, cy, 16.5 * scale, "regular", CANVAS_INK, "left", Some(w - 170.0 * scale)));
                cy += 25.0 * scale;
            }
            cy += 10.0 * scale;
        }
    }

    if !is_thumbnail {
        layers.push(rect_layer(48.0 * scale, h - 30.0 * scale, 18.0 * scale, 18.0 * scale, Some(PPT_ORANGE_SOFT), None, 0.0, 4.0 * scale));
        layers.push(text_layer(
            &pres.title,
            74.0 * scale,
            h - 27.0 * scale,
            10.5 * scale,
            "regular",
            CANVAS_SUBTLE,
            "left",
            Some(w * 0.6),
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_slide_table(
    rows: &[Vec<String>],
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    scale: f64,
    accent: &str,
    layers: &mut Vec<Value>,
) {
    let max_rows = rows.len().min(12);
    let cols = rows.iter().take(max_rows).map(|r| r.len()).max().unwrap_or(0).clamp(1, 10);
    let rh = (h / max_rows.max(1) as f64).clamp(22.0 * scale, 52.0 * scale);
    let cw = w / cols as f64;
    for (r_idx, row) in rows.iter().take(max_rows).enumerate() {
        let ry = y + r_idx as f64 * rh;
        let fill = if r_idx == 0 {
            accent
        } else if r_idx % 2 == 1 {
            "#FFFFFF"
        } else {
            "#F8FAFC"
        };
        layers.push(rect_layer(x, ry, w, rh, Some(fill), Some("#E2E8F0"), 0.7, 0.0));
        let fg = if r_idx == 0 { "#FFFFFF" } else { CANVAS_INK };
        let wt = if r_idx == 0 { "semibold" } else { "regular" };
        for c_idx in 0..cols {
            let cx = x + c_idx as f64 * cw;
            if c_idx > 0 {
                layers.push(line_layer(cx, ry, cx, ry + rh, 0.6, if r_idx == 0 { "#40FFFFFF" } else { "#E2E8F0" }));
            }
            let txt = row.get(c_idx).map(|s| s.as_str()).unwrap_or("");
            let fs = (11.5 * scale).clamp(8.5 * scale, rh * 0.45);
            layers.push(text_layer(
                &truncate_to_width(txt, (cw / (fs * 0.62)).max(4.0)),
                cx + 6.0 * scale,
                ry + (rh - fs * 1.1) * 0.5,
                fs,
                wt,
                fg,
                "left",
                Some(cw - 10.0 * scale),
            ));
        }
    }
}

fn infer_slide_title(elements: &[SlideElement]) -> Option<String> {
    for el in elements {
        if let SlideElement::Shape { paragraphs, .. } = el {
            for p in paragraphs {
                let t = p.text.trim();
                if !t.is_empty() && p.font_size_pt >= 18.0 {
                    return Some(truncate_to_width(t, 28.0));
                }
            }
        }
    }
    for el in elements {
        if let SlideElement::Shape { paragraphs, .. } = el {
            for p in paragraphs {
                let t = p.text.trim();
                if !t.is_empty() {
                    return Some(truncate_to_width(t, 28.0));
                }
            }
        }
    }
    None
}

fn describe_aspect(cx: f64, cy: f64) -> String {
    if cy <= 0.0 {
        return "16:9".to_string();
    }
    let ratio = cx / cy;
    if (ratio - 16.0 / 9.0).abs() < 0.08 {
        "16:9".to_string()
    } else if (ratio - 4.0 / 3.0).abs() < 0.08 {
        "4:3".to_string()
    } else if (ratio - 16.0 / 10.0).abs() < 0.08 {
        "16:10".to_string()
    } else {
        format!("{:.2}:1", ratio)
    }
}

fn parse_presentation_xml(xml: &str) -> (f64, f64, Vec<String>) {
    let mut reader = Reader::from_str(xml);
    let mut cx = DEFAULT_SLIDE_CX;
    let mut cy = DEFAULT_SLIDE_CY;
    let mut rids = Vec::new();
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Empty(e) | Event::Start(e) => match e.local_name().as_ref() {
                "sldSz" => {
                    for attr in e.attributes().flatten() {
                        match attr.key.as_ref() {
                            "cx" => {
                                if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().unwrap_or_default().parse::<f64>() {
                                    if v > 0.0 { cx = v; }
                                }
                            }
                            "cy" => {
                                if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().unwrap_or_default().parse::<f64>() {
                                    if v > 0.0 { cy = v; }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "sldId" => {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == "id" && attr.key.as_ref() != "id" {
                            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                                rids.push(v.to_string());
                            }
                        }
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    (cx, cy, rids)
}

fn find_first_theme(zip: &mut zip::ZipArchive<Cursor<&[u8]>>) -> (String, PptThemeColors) {
    let mut theme_path = None;
    for i in 0..zip.len() {
        if let Ok(f) = zip.by_index(i) {
            if let Ok(name) = f.name() {
                if name.starts_with("ppt/theme/theme") && name.ends_with(".xml") {
                    theme_path = Some(name.into_owned());
                    break;
                }
            }
        }
    }
    let Some(path) = theme_path else {
        return ("Office".to_string(), PptThemeColors::default());
    };
    let Some(xml) = read_zip_string(zip, &path) else {
        return ("Office".to_string(), PptThemeColors::default());
    };
    parse_theme_xml(&xml)
}

fn parse_theme_xml(xml: &str) -> (String, PptThemeColors) {
    let mut reader = Reader::from_str(xml);
    let mut colors = PptThemeColors::default();
    let mut theme_name = "Office".to_string();
    let mut slot = String::new();
    let mut in_clr_scheme = false;
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => {
                let ln = e.local_name();
                if ln.as_ref() == "clrScheme" {
                    in_clr_scheme = true;
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == "name" {
                            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                                theme_name = v.to_string();
                            }
                        }
                    }
                } else if in_clr_scheme && slot.is_empty() {
                    slot = ln.as_ref().to_string();
                } else if in_clr_scheme && !slot.is_empty() {
                    if let Some(hex) = read_color_attr(&e) {
                        assign_theme_color(&mut colors, &slot, hex);
                    }
                }
            }
            Event::Empty(e) => {
                if in_clr_scheme && !slot.is_empty() {
                    if let Some(hex) = read_color_attr(&e) {
                        assign_theme_color(&mut colors, &slot, hex);
                    }
                }
            }
            Event::End(e) => {
                let ln = e.local_name();
                let ln_str = ln.as_ref();
                if ln_str == "clrScheme" {
                    in_clr_scheme = false;
                } else if ln_str == slot {
                    slot.clear();
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    (theme_name, colors)
}

fn read_color_attr(e: &BytesStart<'_>) -> Option<String> {
    let ln = e.local_name();
    match ln.as_ref() {
        "srgbClr" => attr_val(e, "val").and_then(|v| normalize_hex_color(&v)),
        "sysClr" => attr_val(e, "lastClr")
            .or_else(|| attr_val(e, "val"))
            .and_then(|v| normalize_hex_color(&v)),
        _ => None,
    }
}

fn assign_theme_color(colors: &mut PptThemeColors, slot: &str, hex: String) {
    match slot {
        "dk1" => colors.dk1 = hex,
        "lt1" => colors.lt1 = hex,
        "dk2" => colors.dk2 = hex,
        "lt2" => colors.lt2 = hex,
        "accent1" => colors.accent1 = hex,
        "accent2" => colors.accent2 = hex,
        "accent3" => colors.accent3 = hex,
        "accent4" => colors.accent4 = hex,
        "accent5" => colors.accent5 = hex,
        "accent6" => colors.accent6 = hex,
        _ => {}
    }
}

fn parse_background_xml(
    xml: &str,
    part_path: &str,
    rels: &HashMap<String, String>,
    theme: &PptThemeColors,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut reader = Reader::from_str(xml);
    let mut in_bg = false;
    let mut in_grad = false;
    let mut bg: Option<String> = None;
    let mut bg_end: Option<String> = None;
    let mut bg_img: Option<String> = None;
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => match e.local_name().as_ref() {
                "bg" => in_bg = true,
                "gradFill" if in_bg => in_grad = true,
                "srgbClr" if in_bg => {
                    if let Some(hex) = attr_val(&e, "val").and_then(|v| normalize_hex_color(&v)) {
                        if in_grad {
                            if bg.is_none() { bg = Some(hex); } else { bg_end = Some(hex); }
                        } else if bg.is_none() {
                            bg = Some(hex);
                        }
                    }
                }
                "schemeClr" if in_bg => {
                    if let Some(sc) = attr_val(&e, "val") {
                        let hex = theme.resolve_scheme(&sc).to_string();
                        if in_grad {
                            if bg.is_none() { bg = Some(hex); } else { bg_end = Some(hex); }
                        } else if bg.is_none() {
                            bg = Some(hex);
                        }
                    }
                }
                "blip" if in_bg => {
                    if let Some(rid) = attr_local_val(&e, "embed") {
                        if let Some(target) = rels.get(&rid) {
                            let base = part_dir(part_path);
                            bg_img = Some(normalize_ppt_zip_path(&base, target));
                        }
                    }
                }
                _ => {}
            },
            Event::Empty(e) => {
                if in_bg {
                    match e.local_name().as_ref() {
                        "srgbClr" => {
                            if let Some(hex) = attr_val(&e, "val").and_then(|v| normalize_hex_color(&v)) {
                                if in_grad {
                                    if bg.is_none() { bg = Some(hex); } else { bg_end = Some(hex); }
                                } else if bg.is_none() {
                                    bg = Some(hex);
                                }
                            }
                        }
                        "schemeClr" => {
                            if let Some(sc) = attr_val(&e, "val") {
                                let hex = theme.resolve_scheme(&sc).to_string();
                                if in_grad {
                                    if bg.is_none() { bg = Some(hex); } else { bg_end = Some(hex); }
                                } else if bg.is_none() {
                                    bg = Some(hex);
                                }
                            }
                        }
                        "blip" => {
                            if let Some(rid) = attr_local_val(&e, "embed") {
                                if let Some(target) = rels.get(&rid) {
                                    let base = part_dir(part_path);
                                    bg_img = Some(normalize_ppt_zip_path(&base, target));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "bg" => break,
                "gradFill" => in_grad = false,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    (bg, bg_end, bg_img)
}

fn parse_slide_elements(
    xml: &str,
    part_path: &str,
    rels: &HashMap<String, String>,
    slide_cx: f64,
    slide_cy: f64,
    theme: &PptThemeColors,
) -> Vec<SlideElement> {
    let mut reader = Reader::from_str(xml);
    let mut elements = Vec::new();
    let mut buf = Vec::new();

    let mut cur_kind: Option<&'static str> = None; // "sp" | "pic" | "graphicFrame" | "cxnSp"
    let mut depth = 0usize;
    let mut x = 0.0;
    let mut y = 0.0;
    let mut ew = 0.0;
    let mut eh = 0.0;
    let mut has_xfrm = false;
    let mut rounded = false;
    let mut in_sp_pr = false;
    let mut in_solid_fill = false;
    let mut in_grad_fill = false;
    let mut in_ln = false;
    let mut in_tx_body = false;
    let mut in_p = false;
    let mut in_r_pr = false;
    let mut in_t = false;
    let mut in_tbl = false;
    let mut in_tr = false;
    let mut in_tc = false;

    let mut fill: Option<String> = None;
    let mut grad_end: Option<String> = None;
    let mut stroke: Option<String> = None;
    let mut stroke_w_pt = 1.0;
    let mut pic_rid: Option<String> = None;
    let mut paragraphs: Vec<SlideParagraph> = Vec::new();
    let mut valign = "t".to_string();
    let mut cur_para_text = String::new();
    let mut cur_para_fs = 16.0;
    let mut cur_para_bold = false;
    let mut cur_para_color: Option<String> = None;
    let mut cur_para_align = "left".to_string();
    let mut cur_para_bullet = false;
    let mut is_title_ph = false;

    let mut tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_cell = String::new();

    let reset_shape = |x: &mut f64, y: &mut f64, ew: &mut f64, eh: &mut f64, has_xfrm: &mut bool,
                       rounded: &mut bool, fill: &mut Option<String>, grad_end: &mut Option<String>,
                       stroke: &mut Option<String>, stroke_w_pt: &mut f64, pic_rid: &mut Option<String>,
                       paragraphs: &mut Vec<SlideParagraph>, valign: &mut String,
                       tbl_rows: &mut Vec<Vec<String>>, is_title_ph: &mut bool| {
        *x = 0.0; *y = 0.0; *ew = 0.0; *eh = 0.0; *has_xfrm = false; *rounded = false;
        *fill = None; *grad_end = None; *stroke = None; *stroke_w_pt = 1.0; *pic_rid = None;
        paragraphs.clear(); *valign = "t".to_string(); tbl_rows.clear(); *is_title_ph = false;
    };

    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => {
                let ln = e.local_name();
                let name = ln.as_ref();
                if cur_kind.is_none() {
                    let next = match name {
                        "sp" => Some("sp"),
                        "pic" => Some("pic"),
                        "graphicFrame" => Some("graphicFrame"),
                        "cxnSp" => Some("cxnSp"),
                        _ => None,
                    };
                    if let Some(k) = next {
                        cur_kind = Some(k);
                        depth = 1;
                        reset_shape(
                            &mut x, &mut y, &mut ew, &mut eh, &mut has_xfrm, &mut rounded,
                            &mut fill, &mut grad_end, &mut stroke, &mut stroke_w_pt, &mut pic_rid,
                            &mut paragraphs, &mut valign, &mut tbl_rows, &mut is_title_ph,
                        );
                    }
                    buf.clear();
                    continue;
                }
                depth += 1;
                match name {
                    "spPr" => in_sp_pr = true,
                    "ln" if in_sp_pr => {
                        in_ln = true;
                        if let Some(w_str) = attr_val(&e, "w") {
                            if let Ok(emu) = w_str.parse::<f64>() {
                                stroke_w_pt = (emu / 12700.0).clamp(0.5, 12.0);
                            }
                        }
                    }
                    "solidFill" => in_solid_fill = true,
                    "gradFill" if in_sp_pr => in_grad_fill = true,
                    "txBody" => in_tx_body = true,
                    "bodyPr" if in_tx_body => {
                        if let Some(a) = attr_val(&e, "anchor") {
                            valign = a;
                        }
                    }
                    "p" if in_tx_body => {
                        in_p = true;
                        cur_para_text.clear();
                        cur_para_fs = if is_title_ph { 28.0 } else { 15.0 };
                        cur_para_bold = is_title_ph;
                        cur_para_color = None;
                        cur_para_align = if is_title_ph { "left".to_string() } else { "left".to_string() };
                        cur_para_bullet = false;
                    }
                    "pPr" if in_p => {
                        if let Some(al) = attr_val(&e, "algn") {
                            cur_para_align = match al.as_str() {
                                "ctr" => "center".to_string(),
                                "r" => "right".to_string(),
                                _ => "left".to_string(),
                            };
                        }
                    }
                    "rPr" if in_p => {
                        in_r_pr = true;
                        if let Some(sz) = attr_val(&e, "sz").and_then(|v| v.parse::<f64>().ok()) {
                            cur_para_fs = (sz / 100.0).clamp(8.0, 72.0);
                        }
                        if attr_val(&e, "b").as_deref() == Some("1") {
                            cur_para_bold = true;
                        }
                    }
                    "t" if in_p || in_tc => in_t = true,
                    "tbl" => in_tbl = true,
                    "tr" if in_tbl => { in_tr = true; cur_row.clear(); }
                    "tc" if in_tr => { in_tc = true; cur_cell.clear(); }
                    "srgbClr" | "schemeClr" => {
                        let resolved = if name == "srgbClr" {
                            attr_val(&e, "val").and_then(|v| normalize_hex_color(&v))
                        } else {
                            attr_val(&e, "val").map(|sc| theme.resolve_scheme(&sc).to_string())
                        };
                        if let Some(hex) = resolved {
                            if in_r_pr && in_solid_fill {
                                cur_para_color = Some(hex);
                            } else if in_sp_pr && in_ln && in_solid_fill {
                                stroke = Some(hex);
                            } else if in_sp_pr && in_grad_fill {
                                if fill.is_none() { fill = Some(hex); } else { grad_end = Some(hex); }
                            } else if in_sp_pr && in_solid_fill && fill.is_none() {
                                fill = Some(hex);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Empty(e) => {
                if cur_kind.is_none() {
                    buf.clear();
                    continue;
                }
                match e.local_name().as_ref() {
                    "ph" => {
                        if let Some(ty) = attr_val(&e, "type") {
                            if ty == "title" || ty == "ctrTitle" {
                                is_title_ph = true;
                            }
                        }
                    }
                    "off" if !has_xfrm || (in_sp_pr) => {
                        if let (Some(xs), Some(ys)) = (attr_val(&e, "x"), attr_val(&e, "y")) {
                            if let (Ok(xv), Ok(yv)) = (xs.parse::<f64>(), ys.parse::<f64>()) {
                                x = xv / slide_cx;
                                y = yv / slide_cy;
                                has_xfrm = true;
                            }
                        }
                    }
                    "ext" if !has_xfrm || in_sp_pr || (ew == 0.0 && eh == 0.0) => {
                        if let (Some(cs), Some(rs)) = (attr_val(&e, "cx"), attr_val(&e, "cy")) {
                            if let (Ok(cv), Ok(rv)) = (cs.parse::<f64>(), rs.parse::<f64>()) {
                                ew = cv / slide_cx;
                                eh = rv / slide_cy;
                                has_xfrm = true;
                            }
                        }
                    }
                    "prstGeom" => {
                        if let Some(p) = attr_val(&e, "prst") {
                            if p == "roundRect" || p == "ellipse" {
                                rounded = true;
                            }
                        }
                    }
                    "blip" => {
                        if let Some(rid) = attr_local_val(&e, "embed") {
                            pic_rid = Some(rid);
                        }
                    }
                    "bodyPr" if in_tx_body => {
                        if let Some(a) = attr_val(&e, "anchor") {
                            valign = a;
                        }
                    }
                    "pPr" if in_p => {
                        if let Some(al) = attr_val(&e, "algn") {
                            cur_para_align = match al.as_str() {
                                "ctr" => "center".to_string(),
                                "r" => "right".to_string(),
                                _ => "left".to_string(),
                            };
                        }
                    }
                    "buChar" | "buAutoNum" if in_p => cur_para_bullet = true,
                    "br" if in_p => cur_para_text.push(' '),
                    "srgbClr" | "schemeClr" => {
                        let resolved = if e.local_name().as_ref() == "srgbClr" {
                            attr_val(&e, "val").and_then(|v| normalize_hex_color(&v))
                        } else {
                            attr_val(&e, "val").map(|sc| theme.resolve_scheme(&sc).to_string())
                        };
                        if let Some(hex) = resolved {
                            if in_r_pr && in_solid_fill {
                                cur_para_color = Some(hex);
                            } else if in_sp_pr && in_ln && in_solid_fill {
                                stroke = Some(hex);
                            } else if in_sp_pr && in_grad_fill {
                                if fill.is_none() { fill = Some(hex); } else { grad_end = Some(hex); }
                            } else if in_sp_pr && in_solid_fill && fill.is_none() {
                                fill = Some(hex);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                if in_t {
                    let s = t.into_inner();
                    if in_tc {
                        cur_cell.push_str(&s);
                    } else if in_p {
                        cur_para_text.push_str(&s);
                    }
                }
            }
            Event::GeneralRef(r) => {
                if in_t {
                    if let Some(ch_str) = decode_xml_entity(&r.into_inner()) {
                        if in_tc {
                            cur_cell.push_str(&ch_str);
                        } else if in_p {
                            cur_para_text.push_str(&ch_str);
                        }
                    }
                }
            }
            Event::End(e) => {
                if cur_kind.is_none() {
                    buf.clear();
                    continue;
                }
                match e.local_name().as_ref() {
                    "spPr" => in_sp_pr = false,
                    "ln" => in_ln = false,
                    "solidFill" => in_solid_fill = false,
                    "gradFill" => in_grad_fill = false,
                    "rPr" => in_r_pr = false,
                    "t" => in_t = false,
                    "p" if in_p => {
                        in_p = false;
                        if !in_tc && !cur_para_text.trim().is_empty() {
                            paragraphs.push(SlideParagraph {
                                text: cur_para_text.trim().to_string(),
                                font_size_pt: cur_para_fs,
                                bold: cur_para_bold,
                                color: cur_para_color.clone(),
                                align: cur_para_align.clone(),
                                is_bullet: cur_para_bullet,
                            });
                        }
                    }
                    "txBody" => in_tx_body = false,
                    "tc" if in_tc => {
                        in_tc = false;
                        cur_row.push(cur_cell.trim().to_string());
                    }
                    "tr" if in_tr => {
                        in_tr = false;
                        if !cur_row.is_empty() {
                            tbl_rows.push(cur_row.clone());
                        }
                    }
                    "tbl" => in_tbl = false,
                    _ => {}
                }
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(kind) = cur_kind.take() {
                        if has_xfrm && ew > 0.002 && eh > 0.002 {
                            match kind {
                                "sp" => {
                                    if fill.is_some() || stroke.is_some() || !paragraphs.is_empty() {
                                        elements.push(SlideElement::Shape {
                                            x,
                                            y,
                                            w: ew,
                                            h: eh,
                                            fill: fill.clone(),
                                            gradient_end: grad_end.clone(),
                                            stroke: stroke.clone(),
                                            stroke_width_pt: stroke_w_pt,
                                            rounded,
                                            paragraphs: paragraphs.clone(),
                                            valign: valign.clone(),
                                        });
                                    }
                                }
                                "pic" => {
                                    if let Some(rid) = &pic_rid {
                                        if let Some(target) = rels.get(rid) {
                                            let base = part_dir(part_path);
                                            elements.push(SlideElement::Image {
                                                x,
                                                y,
                                                w: ew,
                                                h: eh,
                                                zip_path: normalize_ppt_zip_path(&base, target),
                                            });
                                        }
                                    }
                                }
                                "graphicFrame" => {
                                    if !tbl_rows.is_empty() {
                                        elements.push(SlideElement::Table {
                                            x,
                                            y,
                                            w: ew,
                                            h: eh,
                                            rows: tbl_rows.clone(),
                                        });
                                    }
                                }
                                "cxnSp" => {
                                    elements.push(SlideElement::Line {
                                        x1: x,
                                        y1: y,
                                        x2: x + ew,
                                        y2: y + eh,
                                        color: stroke.clone().unwrap_or_else(|| theme.accent1.clone()),
                                        stroke_width_pt: stroke_w_pt,
                                    });
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    elements
}

fn extract_plain_notes(xml: &str) -> String {
    let mut reader = Reader::from_str(xml);
    let mut in_t = false;
    let mut out = String::new();
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) if e.local_name().as_ref() == "t" => in_t = true,
            Event::Text(t) if in_t => {
                out.push_str(&t.into_inner());
            }
            Event::GeneralRef(r) if in_t => {
                if let Some(s) = decode_xml_entity(&r.into_inner()) {
                    out.push_str(&s);
                }
            }
            Event::End(e) if e.local_name().as_ref() == "t" => in_t = false,
            Event::End(e) if e.local_name().as_ref() == "p" => {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out.trim().to_string()
}

fn extract_media_subset(
    bytes: &[u8],
    needed: &[&str],
    media_dir: &str,
    out_map: &mut HashMap<String, String>,
) {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return;
    };
    for zip_path in needed.iter() {
        if out_map.contains_key(*zip_path) {
            continue;
        }
        let lower = zip_path.to_ascii_lowercase();
        if !(lower.ends_with(".png")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".webp")
            || lower.ends_with(".gif")
            || lower.ends_with(".bmp"))
        {
            continue;
        }
        let ext = lower.rsplit('.').next().unwrap_or("bin");
        let mut hash: u64 = 0xcbf29ce484222325;
        for b in zip_path.as_bytes() {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        let fname = format!("m_{hash:016x}.{ext}");
        let Ok(vp) = join_virtual(media_dir, &fname) else {
            continue;
        };
        if std::fs::metadata(&vp).is_ok() {
            out_map.insert((*zip_path).to_string(), vp);
            continue;
        }
        let Ok(mut entry) = zip.by_name(zip_path) else {
            continue;
        };
        if entry.size() > 12 * 1024 * 1024 {
            continue;
        }
        let mut data = Vec::with_capacity(entry.size() as usize);
        if entry.read_to_end(&mut data).is_err() {
            continue;
        }
        if crate::router::write_bytes_chunked(&vp, &data).is_ok() {
            out_map.insert((*zip_path).to_string(), vp);
        }
    }
}

fn read_zip_string(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

fn parse_rels(xml: &str) -> HashMap<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut map = HashMap::new();
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == "Relationship" => {
                let id = attr_val(&e, "Id");
                let target = attr_val(&e, "Target");
                if let (Some(i), Some(t)) = (id, target) {
                    map.insert(i, t);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    map
}

fn find_rel_by_prefix<'a>(rels: &'a HashMap<String, String>, needle: &str) -> Option<&'a str> {
    rels.values()
        .find(|t| t.contains(needle))
        .map(|s| s.as_str())
}

fn normalize_ppt_zip_path(base_dir: &str, target: &str) -> String {
    if target.starts_with('/') {
        return target.trim_start_matches('/').to_string();
    }
    let mut segs: Vec<&str> = base_dir
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => { segs.pop(); }
            other => segs.push(other),
        }
    }
    segs.join("/")
}

fn rels_path_for(part_path: &str) -> String {
    let (dir, name) = part_path.rsplit_once('/').unwrap_or(("", part_path));
    if dir.is_empty() {
        format!("_rels/{name}.rels")
    } else {
        format!("{dir}/_rels/{name}.rels")
    }
}

fn part_dir(part_path: &str) -> String {
    part_path
        .rsplit_once('/')
        .map(|(d, _)| format!("{d}/"))
        .unwrap_or_default()
}

fn decode_xml_entity(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('&').trim_end_matches(';');
    match trimmed {
        "amp" => Some("&".to_string()),
        "lt" => Some("<".to_string()),
        "gt" => Some(">".to_string()),
        "quot" => Some("\"".to_string()),
        "apos" => Some("'".to_string()),
        s if s.starts_with("#x") || s.starts_with("#X") => {
            u32::from_str_radix(&s[2..], 16).ok().and_then(char::from_u32).map(|c| c.to_string())
        }
        s if s.starts_with('#') => {
            s[1..].parse::<u32>().ok().and_then(char::from_u32).map(|c| c.to_string())
        }
        _ => None,
    }
}

fn attr_val(e: &BytesStart<'_>, key: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref() == key {
            return attr.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|v| v.to_string());
        }
    }
    None
}

fn attr_local_val(e: &BytesStart<'_>, local: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == local {
            return attr.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|v| v.to_string());
        }
    }
    None
}

/// Ensures unused helpers stay ready for theme inspection tests.
#[allow(dead_code)]
fn _keep_canvas_theme_used() {
    let _ = canvas_theme::round1(1.0);
}
