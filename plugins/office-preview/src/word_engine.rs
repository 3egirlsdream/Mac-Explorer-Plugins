use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use undoc::model::{
    Block, HeadingLevel, InlineImage, ListType, Paragraph, Resource, ResourceRole, ResourceType,
    RevisionType, TextRun,
};

use crate::canvas_theme::{
    self, line_layer, rect_layer, render_canvas_to_file, text_layer, truncate_to_width,
    wrap_text_lines, CANVAS_DIVIDER, CANVAS_HEADER_BG, CANVAS_INK, CANVAS_MUTED, CANVAS_SUBTLE,
    PAPER_BG, WORD_BLUE, WORD_BLUE_SOFT,
};
use crate::router::{file_extension, file_name_of, format_bytes, join_virtual, write_bytes_chunked};

/// Max inline base64 image bytes allowed per single Markdown page (stays safely below host DataModel limit).
pub const MAX_PAGE_INLINE_IMAGE_BYTES: usize = 512 * 1024;
/// Max single raw image bytes allowed directly for Markdown `data:` URI inlining without compression.
pub const MAX_SINGLE_INLINE_IMAGE_BYTES: usize = 200 * 1024;
/// Target max compressed JPEG bytes per oversized Word image (keeps base64 comfortably under page budget).
const COMPRESSED_IMAGE_TARGET_BYTES: usize = 160 * 1024;
/// Cap total embedded images processed per document so malformed decks cannot stall Wasm.
const MAX_INLINE_IMAGES_PER_DOC: usize = 64;
/// Window size for MS Word-style vertical page scroll when documents exceed 24 pages.
pub const SCROLL_WINDOW_PAGES: usize = 18;
/// Token prefix used inside cached semantic blocks so Base64 images never bloat `word_blocks.json`.
const IMG_TOKEN_PREFIX: &str = "{{ME_IMG:";
const IMG_TOKEN_SUFFIX: &str = "}}";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageDensity {
    Compact,
    Standard,
    Relaxed,
}

impl PageDensity {
    pub fn from_str(s: &str) -> Self {
        match s {
            "compact" => Self::Compact,
            "relaxed" => Self::Relaxed,
            _ => Self::Standard,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Standard => "standard",
            Self::Relaxed => "relaxed",
        }
    }

    /// Approximate visual line budget per paper page.
    pub fn line_budget(&self) -> f64 {
        match self {
            Self::Compact => 58.0,
            Self::Standard => 42.0,
            Self::Relaxed => 30.0,
        }
    }

    /// Approximate Latin-width characters per wrapped body line.
    pub fn line_width_chars(&self) -> f64 {
        match self {
            Self::Compact => 84.0,
            Self::Standard => 72.0,
            Self::Relaxed => 62.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedImageRef {
    pub id: String,
    pub alt: String,
    pub mime: String,
    /// Relative path under `session_dir` (e.g. `word_media/img_1.jpg`) when persisted to disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    /// Populated only in pure in-memory mode (when `work_dir` is `None`, e.g. unit tests without disk cache).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_data_uri: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticWordBlock {
    pub markdown: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading_level: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading_title: Option<String>,
    #[serde(default)]
    pub is_table: bool,
    #[serde(default)]
    pub hard_break_before: bool,
    #[serde(default)]
    pub omitted_images: usize,
    #[serde(default)]
    pub has_image: bool,
}

/// Compact density-independent cache stored as `word_blocks.json` (no duplicated pages or Base64 blobs).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedWordDocument {
    pub title: String,
    pub format_badge: String,
    pub blocks: Vec<SemanticWordBlock>,
    #[serde(default)]
    pub images: BTreeMap<String, CachedImageRef>,
    pub total_tables: usize,
    pub total_images: usize,
    pub compat_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TocItem {
    pub id: String,
    pub level: usize,
    pub title: String,
    pub page_index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordPage {
    pub index: usize,
    pub markdown: String,
    pub word_count: usize,
    pub has_hard_break_before: bool,
    pub omitted_images: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedWordDocument {
    pub title: String,
    pub format_badge: String,
    pub density: String,
    pub pages: Vec<WordPage>,
    pub toc: Vec<TocItem>,
    pub total_words: usize,
    pub total_tables: usize,
    pub total_images: usize,
    pub warnings: Vec<String>,
    pub compat_mode: bool,
}

#[derive(Debug, Clone)]
struct FlowChunk {
    markdown: String,
    weight: f64,
    heading_level: Option<usize>,
    heading_title: Option<String>,
    is_table: bool,
    hard_break_before: bool,
    omitted_images: usize,
    #[allow(dead_code)]
    has_image: bool,
}

struct ImageCacheBuilder {
    work_dir: Option<String>,
    per_image_raw_cap: usize,
    processed: usize,
    emitted_ids: HashSet<String>,
    cached: BTreeMap<String, CachedImageRef>,
    omitted_count: usize,
}

impl ImageCacheBuilder {
    fn new(work_dir: Option<&str>, primary_image_count: usize) -> Self {
        let per_image_raw_cap = if primary_image_count > 12 {
            72 * 1024
        } else if primary_image_count > 6 {
            110 * 1024
        } else {
            COMPRESSED_IMAGE_TARGET_BYTES
        };
        Self {
            work_dir: work_dir.map(|s| s.to_string()),
            per_image_raw_cap,
            processed: 0,
            emitted_ids: HashSet::new(),
            cached: BTreeMap::new(),
            omitted_count: 0,
        }
    }

    fn capture_image(
        &mut self,
        resources: &BTreeMap<String, Resource>,
        resource_id: &str,
        alt_text: Option<&str>,
    ) -> (Option<String>, usize) {
        if self.processed >= MAX_INLINE_IMAGES_PER_DOC {
            self.omitted_count += 1;
            return (None, 1);
        }
        let Some(res) = resources.get(resource_id) else {
            return (None, 0);
        };
        if res.resource_type != ResourceType::Image || res.role != ResourceRole::Primary {
            return (None, 0);
        }
        self.processed += 1;
        let idx = self.processed;
        let key = format!("img_{idx}");
        self.emitted_ids.insert(resource_id.to_string());

        let alt = alt_text
            .or(res.alt_text.as_deref())
            .or(res.filename.as_deref())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("图片");
        let clean_alt = alt.replace('[', "(").replace(']', ")");

        let mime = resolve_displayable_mime(res);

        // Fast path: already small displayable raster image.
        if let Some(mime) = mime {
            if !res.data.is_empty() && res.data.len() <= MAX_SINGLE_INLINE_IMAGE_BYTES {
                if let Some(dir) = self.work_dir.as_deref() {
                    let ext = mime_to_ext(mime);
                    if let Ok(media_dir) = join_virtual(dir, "word_media") {
                        if let Ok(file_path) = join_virtual(&media_dir, &format!("{key}.{ext}")) {
                            if write_bytes_chunked(&file_path, &res.data).is_ok() {
                                self.cached.insert(
                                    key.clone(),
                                    CachedImageRef {
                                        id: key.clone(),
                                        alt: clean_alt,
                                        mime: mime.to_string(),
                                        file_path: Some(file_path),
                                        inline_data_uri: None,
                                    },
                                );
                                return (Some(format!("{IMG_TOKEN_PREFIX}{key}{IMG_TOKEN_SUFFIX}")), 0);
                            }
                        }
                    }
                } else {
                    let b64 = encode_base64(&res.data);
                    self.cached.insert(
                        key.clone(),
                        CachedImageRef {
                            id: key.clone(),
                            alt: clean_alt,
                            mime: mime.to_string(),
                            file_path: None,
                            inline_data_uri: Some(format!("data:{mime};base64,{b64}")),
                        },
                    );
                    return (Some(format!("{IMG_TOKEN_PREFIX}{key}{IMG_TOKEN_SUFFIX}")), 0);
                }
            }
        }

        // Compression path: resize + JPEG-compress via host native SkiaSharp `canvas.render`.
        if let (Some(dir), false) = (self.work_dir.as_deref(), res.data.is_empty()) {
            if is_compressible_image(res) {
                let target = self.per_image_raw_cap.min(MAX_SINGLE_INLINE_IMAGE_BYTES);
                if let Some((jpeg_bytes, _)) =
                    compress_image_via_host_canvas(dir, idx, res, target)
                {
                    if let Ok(media_dir) = join_virtual(dir, "word_media") {
                        if let Ok(file_path) = join_virtual(&media_dir, &format!("{key}.jpg")) {
                            if write_bytes_chunked(&file_path, &jpeg_bytes).is_ok() {
                                self.cached.insert(
                                    key.clone(),
                                    CachedImageRef {
                                        id: key.clone(),
                                        alt: clean_alt,
                                        mime: "image/jpeg".to_string(),
                                        file_path: Some(file_path),
                                        inline_data_uri: None,
                                    },
                                );
                                return (Some(format!("{IMG_TOKEN_PREFIX}{key}{IMG_TOKEN_SUFFIX}")), 0);
                            }
                        }
                    }
                }
            }
        }

        self.omitted_count += 1;
        let size_bytes = if res.data.is_empty() { res.size } else { res.data.len() };
        let placeholder = format!(
            "> [图片：{alt}（{}）]",
            format_bytes(size_bytes as u64)
        );
        (Some(placeholder), 1)
    }
}

/// Parses a Word document into a compact, density-independent `CachedWordDocument`.
/// Image binaries are saved separately under `{work_dir}/word_media/` so switching density
/// (`compact` / `standard` / `relaxed`) never re-parses DOCX or writes giant Base64 JSON blobs.
pub fn parse_word_to_cached(
    bytes: &[u8],
    file_name: &str,
    work_dir: Option<&str>,
) -> Result<CachedWordDocument, String> {
    let ext = file_extension(file_name);
    let badge = if ext.is_empty() {
        "DOCX".to_string()
    } else {
        ext.to_ascii_uppercase()
    };
    let is_legacy_doc = ext == "doc";
    let parse_ext = if is_legacy_doc { "doc" } else { "docx" };

    let doc = crate::undoc_fallback::parse_document(bytes, parse_ext)?;

    let primary_resource_images = doc
        .resources
        .values()
        .filter(|r| r.resource_type == ResourceType::Image && r.role == ResourceRole::Primary)
        .count();

    let mut blocks: Vec<SemanticWordBlock> = Vec::new();
    let mut total_tables = 0usize;
    let mut next_hard_break = false;
    let mut img_builder = ImageCacheBuilder::new(work_dir, primary_resource_images);
    let multi_section = doc.sections.len() > 1;

    for (sec_idx, section) in doc.sections.iter().enumerate() {
        if sec_idx > 0 && multi_section {
            next_hard_break = true;
        }
        if multi_section {
            if let Some(name) = section.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                blocks.push(SemanticWordBlock {
                    markdown: format!("## {name}"),
                    heading_level: Some(2),
                    heading_title: Some(name.to_string()),
                    is_table: false,
                    hard_break_before: next_hard_break,
                    omitted_images: 0,
                    has_image: false,
                });
                next_hard_break = false;
            }
        }

        for block in &section.content {
            match block {
                Block::PageBreak | Block::SectionBreak => {
                    next_hard_break = true;
                }
                Block::Paragraph(p) => {
                    let (para_md, heading, omitted, has_image, ends_with_page_break) =
                        render_paragraph(p, &doc.resources, &mut img_builder);
                    if let Some(md) = para_md {
                        blocks.push(SemanticWordBlock {
                            markdown: md,
                            heading_level: heading.as_ref().map(|h| h.0),
                            heading_title: heading.map(|h| h.1),
                            is_table: false,
                            hard_break_before: next_hard_break,
                            omitted_images: omitted,
                            has_image,
                        });
                        next_hard_break = ends_with_page_break;
                    } else if ends_with_page_break {
                        next_hard_break = true;
                    }
                }
                Block::Table(t) => {
                    if let Some(md) = render_table_markdown(t) {
                        total_tables += 1;
                        blocks.push(SemanticWordBlock {
                            markdown: md,
                            heading_level: None,
                            heading_title: None,
                            is_table: true,
                            hard_break_before: next_hard_break,
                            omitted_images: 0,
                            has_image: false,
                        });
                        next_hard_break = false;
                    }
                }
                Block::Image {
                    resource_id,
                    alt_text,
                    ..
                } => {
                    let (md_opt, omitted) =
                        img_builder.capture_image(&doc.resources, resource_id, alt_text.as_deref());
                    if let Some(md) = md_opt {
                        let has_img = md.contains(IMG_TOKEN_PREFIX);
                        blocks.push(SemanticWordBlock {
                            markdown: md,
                            heading_level: None,
                            heading_title: None,
                            is_table: false,
                            hard_break_before: next_hard_break,
                            omitted_images: omitted,
                            has_image: has_img,
                        });
                        next_hard_break = false;
                    }
                }
                Block::Note { label, content } => {
                    let text = content
                        .iter()
                        .map(render_paragraph_inline_plain)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !text.is_empty() {
                        blocks.push(SemanticWordBlock {
                            markdown: format!("> **注 [{label}]：** {text}"),
                            heading_level: None,
                            heading_title: None,
                            is_table: false,
                            hard_break_before: next_hard_break,
                            omitted_images: 0,
                            has_image: false,
                        });
                        next_hard_break = false;
                    }
                }
            }
        }
    }

    let total_images = primary_resource_images.max(img_builder.emitted_ids.len());
    if blocks.is_empty() {
        blocks.push(SemanticWordBlock {
            markdown: "*（此文档不包含可提取的正文文本）*".to_string(),
            heading_level: None,
            heading_title: None,
            is_table: false,
            hard_break_before: false,
            omitted_images: 0,
            has_image: false,
        });
    }

    Ok(CachedWordDocument {
        title: file_name_of(file_name),
        format_badge: badge,
        blocks,
        images: img_builder.cached,
        total_tables,
        total_images,
        compat_mode: is_legacy_doc,
    })
}

/// Paginates a cached semantic Word document in memory — instant for 200+ page docs.
pub fn paginate_cached(cached: &CachedWordDocument, density: PageDensity) -> ParsedWordDocument {
    let raw_chunks: Vec<FlowChunk> = cached
        .blocks
        .iter()
        .map(|b| FlowChunk {
            markdown: b.markdown.clone(),
            weight: estimate_block_weight(
                &b.markdown,
                density,
                b.is_table,
                b.heading_level,
                b.has_image,
            ),
            heading_level: b.heading_level,
            heading_title: b.heading_title.clone(),
            is_table: b.is_table,
            hard_break_before: b.hard_break_before,
            omitted_images: b.omitted_images,
            has_image: b.has_image,
        })
        .collect();

    paginate_chunks(
        &cached.title,
        &cached.format_badge,
        density,
        raw_chunks,
        cached.total_tables,
        cached.total_images,
        cached.compat_mode,
    )
}

/// Replaces `{{ME_IMG:id}}` placeholders in a single page's Markdown with Base64 `data:` URIs.
pub fn materialize_page_markdown(
    raw_md: &str,
    images: &BTreeMap<String, CachedImageRef>,
    inline_images: bool,
) -> String {
    if !raw_md.contains(IMG_TOKEN_PREFIX) {
        return raw_md.to_string();
    }
    let mut out = String::with_capacity(raw_md.len());
    let mut cursor = 0usize;
    while let Some(rel_start) = raw_md[cursor..].find(IMG_TOKEN_PREFIX) {
        let start = cursor + rel_start;
        out.push_str(&raw_md[cursor..start]);
        let key_start = start + IMG_TOKEN_PREFIX.len();
        let Some(rel_end) = raw_md[key_start..].find(IMG_TOKEN_SUFFIX) else {
            out.push_str(&raw_md[start..]);
            return out;
        };
        let key = &raw_md[key_start..key_start + rel_end];
        let after = key_start + rel_end + IMG_TOKEN_SUFFIX.len();
        if let Some(img) = images.get(key) {
            if inline_images {
                if let Some(uri) = &img.inline_data_uri {
                    out.push_str(&format!("![{}]({uri})", img.alt));
                } else if let Some(path) = &img.file_path {
                    if let Ok(bytes) = std::fs::read(path) {
                        let b64 = encode_base64(&bytes);
                        out.push_str(&format!("![{}](data:{};base64,{b64})", img.alt, img.mime));
                    }
                }
            } else {
                out.push_str(&format!("[图片: {}]", img.alt));
            }
        }
        cursor = after;
    }
    out.push_str(&raw_md[cursor..]);
    out
}

/// Convenience helper for unit tests and `preview-v1` (parses and materializes all pages).
pub fn parse_word_document(
    bytes: &[u8],
    file_name: &str,
    density: PageDensity,
) -> Result<ParsedWordDocument, String> {
    parse_word_document_with_workdir(bytes, file_name, density, None)
}

pub fn parse_word_document_with_workdir(
    bytes: &[u8],
    file_name: &str,
    density: PageDensity,
    work_dir: Option<&str>,
) -> Result<ParsedWordDocument, String> {
    let cached = parse_word_to_cached(bytes, file_name, work_dir)?;
    let mut doc = paginate_cached(&cached, density);
    for p in &mut doc.pages {
        p.markdown = materialize_page_markdown(&p.markdown, &cached.images, true);
    }
    Ok(doc)
}

fn render_paragraph(
    p: &Paragraph,
    resources: &BTreeMap<String, Resource>,
    img_builder: &mut ImageCacheBuilder,
) -> (Option<String>, Option<(usize, String)>, usize, bool, bool) {
    let ends_with_page_break = p.runs.iter().any(|r| r.page_break);
    let mut parts: Vec<String> = Vec::new();
    let mut omitted = 0usize;
    let mut has_image = false;

    let inline_md = render_runs_markdown(&p.runs);
    let trimmed = inline_md.trim();
    let mut heading: Option<(usize, String)> = None;

    if !trimmed.is_empty() {
        if p.heading != HeadingLevel::None {
            let depth = crate::undoc_fallback::heading_depth(p.heading);
            let hashes = "#".repeat(depth);
            let plain_title = strip_md_inline(trimmed);
            heading = Some((depth, plain_title));
            parts.push(format!("{hashes} {trimmed}"));
        } else if let Some(list) = &p.list_info {
            if list.list_type != ListType::None {
                let indent = "  ".repeat(list.level.min(6) as usize);
                let marker = match list.list_type {
                    ListType::Numbered => format!("{}.", list.number.unwrap_or(1)),
                    ListType::Bullet | ListType::None => "-".to_string(),
                };
                parts.push(format!("{indent}{marker} {trimmed}"));
            } else {
                parts.push(trimmed.to_string());
            }
        } else if p.code_block {
            let raw = render_paragraph_inline_plain(p);
            parts.push(format!("```\n{raw}\n```"));
        } else {
            parts.push(trimmed.to_string());
        }
    }

    for img in &p.images {
        if img.hidden {
            continue;
        }
        let (md_opt, om) = render_inline_image(img, resources, img_builder);
        omitted += om;
        if let Some(md) = md_opt {
            if md.contains(IMG_TOKEN_PREFIX) {
                has_image = true;
            }
            parts.push(md);
        }
    }

    if parts.is_empty() {
        return (None, None, omitted, has_image, ends_with_page_break);
    }
    (Some(parts.join("\n\n")), heading, omitted, has_image, ends_with_page_break)
}

fn render_inline_image(
    img: &InlineImage,
    resources: &BTreeMap<String, Resource>,
    img_builder: &mut ImageCacheBuilder,
) -> (Option<String>, usize) {
    img_builder.capture_image(resources, &img.resource_id, img.alt_text.as_deref())
}

fn render_paragraph_inline_plain(p: &Paragraph) -> String {
    let mut out = String::new();
    for run in &p.runs {
        if run.revision == RevisionType::Deleted {
            continue;
        }
        out.push_str(&run.text);
        if run.line_break {
            out.push('\n');
        }
    }
    out.trim().to_string()
}

fn render_runs_markdown(runs: &[TextRun]) -> String {
    let mut out = String::new();
    for run in runs {
        if run.revision == RevisionType::Deleted {
            continue;
        }
        if let Some(label) = run.note.as_deref().filter(|s| !s.is_empty()) {
            out.push_str(&format!("<sup>[{label}]</sup>"));
            continue;
        }
        if !run.text.is_empty() {
            let s = &run.text;
            let trimmed = s.trim();
            if trimmed.is_empty() {
                out.push_str(s);
            } else {
                let leading_ws: String = s.chars().take_while(|c| c.is_whitespace()).collect();
                let trailing_ws: String = s
                    .chars()
                    .rev()
                    .take_while(|c| c.is_whitespace())
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();

                let mut piece = trimmed.to_string();
                if run.style.code {
                    piece = format!("`{piece}`");
                } else {
                    if run.style.bold && run.style.italic {
                        piece = format!("***{piece}***");
                    } else if run.style.bold {
                        piece = format!("**{piece}**");
                    } else if run.style.italic {
                        piece = format!("*{piece}*");
                    }
                    if run.style.strikethrough {
                        piece = format!("~~{piece}~~");
                    }
                }
                if let Some(url) = run.hyperlink.as_deref().map(str::trim).filter(|u| !u.is_empty())
                {
                    let label = piece.replace('[', "(").replace(']', ")");
                    piece = format!("[{label}]({url})");
                }
                out.push_str(&leading_ws);
                out.push_str(&piece);
                out.push_str(&trailing_ws);
            }
        }
        if run.line_break {
            out.push_str("  \n");
        }
    }
    out
}

fn render_table_markdown(t: &undoc::model::Table) -> Option<String> {
    if t.rows.is_empty() {
        return None;
    }
    let max_cols = t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    if max_cols == 0 {
        return None;
    }
    let mut out = String::new();
    for (r_idx, row) in t.rows.iter().enumerate() {
        out.push('|');
        for c_idx in 0..max_cols {
            let cell_text = row
                .cells
                .get(c_idx)
                .map(|c| {
                    c.content
                        .iter()
                        .map(|p| render_runs_markdown(&p.runs))
                        .collect::<Vec<_>>()
                        .join("<br>")
                        .replace('\n', "<br>")
                        .replace('|', "\\|")
                        .trim()
                        .to_string()
                })
                .unwrap_or_default();
            out.push(' ');
            out.push_str(&cell_text);
            out.push_str(" |");
        }
        out.push('\n');
        if r_idx == 0 {
            out.push('|');
            for _ in 0..max_cols {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    Some(out.trim_end().to_string())
}

fn resolve_displayable_mime(res: &Resource) -> Option<&'static str> {
    if let Some(m) = res.mime_type.as_deref() {
        let lower = m.to_ascii_lowercase();
        match lower.as_str() {
            "image/png" => return Some("image/png"),
            "image/jpeg" | "image/jpg" => return Some("image/jpeg"),
            "image/gif" => return Some("image/gif"),
            "image/webp" => return Some("image/webp"),
            "image/svg+xml" => return Some("image/svg+xml"),
            _ => {}
        }
    }
    let name = res.filename.as_deref()?.to_ascii_lowercase();
    if name.ends_with(".png") {
        Some("image/png")
    } else if name.ends_with(".jpg") || name.ends_with(".jpeg") {
        Some("image/jpeg")
    } else if name.ends_with(".gif") {
        Some("image/gif")
    } else if name.ends_with(".webp") {
        Some("image/webp")
    } else if name.ends_with(".svg") {
        Some("image/svg+xml")
    } else {
        None
    }
}

fn mime_to_ext(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        _ => "png",
    }
}

fn is_compressible_image(res: &Resource) -> bool {
    if let Some(m) = res.mime_type.as_deref() {
        let lower = m.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp" | "image/bmp" | "image/tiff"
        ) {
            return true;
        }
    }
    if let Some(name) = res.filename.as_deref() {
        let ext = file_extension(name);
        return matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff");
    }
    false
}

/// Resizes and JPEG-compresses an oversized Word image using the host SkiaSharp `canvas.render` API.
fn compress_image_via_host_canvas(
    work_dir: &str,
    index: usize,
    res: &Resource,
    target_bytes: usize,
) -> Option<(Vec<u8>, (i32, i32))> {
    let ext = res
        .filename
        .as_deref()
        .map(file_extension)
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "img".to_string());
    let src_dir = join_virtual(work_dir, "word_media").ok()?;
    let src_path = join_virtual(&src_dir, &format!("src_{index}.{ext}")).ok()?;
    write_bytes_chunked(&src_path, &res.data).ok()?;

    let (src_w, src_h) = res
        .width
        .zip(res.height)
        .filter(|(w, h)| *w > 0 && *h > 0)
        .map(|(w, h)| (w as f64, h as f64))
        .or_else(|| probe_image_dimensions(&res.data).map(|(w, h)| (w as f64, h as f64)))
        .unwrap_or((1280.0, 960.0));

    let ladder: &[(f64, i32)] = &[
        (1200.0, 82),
        (980.0, 74),
        (820.0, 66),
        (680.0, 58),
        (540.0, 50),
        (420.0, 44),
    ];

    let mut best: Option<(Vec<u8>, (i32, i32))> = None;
    for (step, &(max_side, quality)) in ladder.iter().enumerate() {
        let scale = (max_side / src_w.max(src_h)).min(1.0);
        let tw = (src_w * scale).round().clamp(64.0, 1600.0) as i32;
        let th = (src_h * scale).round().clamp(64.0, 1600.0) as i32;
        let out_path = join_virtual(&src_dir, &format!("cmp_{index}_{step}.jpg")).ok()?;
        let layer = canvas_theme::image_layer(&src_path, 0.0, 0.0, tw as f64, th as f64, "contain", 0.0);
        let rendered = render_canvas_to_file(tw, th, PAPER_BG, &out_path, "jpeg", quality, vec![layer]);
        if rendered.is_err() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&out_path) else {
            continue;
        };
        let _ = std::fs::remove_file(&out_path);
        if bytes.is_empty() {
            continue;
        }
        let fits = bytes.len() <= target_bytes;
        let smaller = best.as_ref().map(|(b, _)| bytes.len() < b.len()).unwrap_or(true);
        if smaller {
            best = Some((bytes, (tw, th)));
        }
        if fits {
            break;
        }
    }

    let _ = std::fs::remove_file(&src_path);
    best
}

fn probe_image_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() >= 24 && data.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        let w = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        let h = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    if data.len() >= 10 && (data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a")) {
        let w = u16::from_le_bytes([data[6], data[7]]) as u32;
        let h = u16::from_le_bytes([data[8], data[9]]) as u32;
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    if data.len() >= 26 && data.starts_with(b"BM") {
        let w = i32::from_le_bytes([data[18], data[19], data[20], data[21]]).unsigned_abs();
        let h = i32::from_le_bytes([data[22], data[23], data[24], data[25]]).unsigned_abs();
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    if data.len() >= 4 && data[0] == 0xFF && data[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < data.len() {
            if data[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            i += 2;
            if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                continue;
            }
            if i + 2 > data.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) && i + 7 <= data.len() {
                let h = u16::from_be_bytes([data[i + 3], data[i + 4]]) as u32;
                let w = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
                if w > 0 && h > 0 {
                    return Some((w, h));
                }
            }
            if seg_len < 2 {
                break;
            }
            i += seg_len;
        }
    }
    None
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn paginate_chunks(
    title: &str,
    badge: &str,
    density: PageDensity,
    raw_chunks: Vec<FlowChunk>,
    total_tables: usize,
    total_images: usize,
    compat_mode: bool,
) -> ParsedWordDocument {
    let budget = density.line_budget();

    let mut chunks: Vec<FlowChunk> = Vec::with_capacity(raw_chunks.len());
    for ch in raw_chunks {
        if ch.is_table && ch.weight > budget * 0.85 {
            let slices = split_markdown_table(&ch.markdown, (budget * 0.72).max(10.0) as usize);
            for (si, slice) in slices.into_iter().enumerate() {
                let w = estimate_block_weight(&slice, density, true, None, false);
                chunks.push(FlowChunk {
                    markdown: slice,
                    weight: w,
                    heading_level: None,
                    heading_title: None,
                    is_table: true,
                    hard_break_before: si == 0 && ch.hard_break_before,
                    omitted_images: 0,
                    has_image: false,
                });
            }
        } else {
            chunks.push(ch);
        }
    }

    let mut pages: Vec<WordPage> = Vec::new();
    let mut toc: Vec<TocItem> = Vec::new();
    let mut cur_blocks: Vec<String> = Vec::new();
    let mut cur_weight = 0.0;
    let mut cur_hard_break = false;
    let mut cur_omitted = 0usize;
    let mut total_words = 0usize;

    let flush = |pages: &mut Vec<WordPage>,
                 cur_blocks: &mut Vec<String>,
                 cur_weight: &mut f64,
                 cur_hard_break: &mut bool,
                 cur_omitted: &mut usize| {
        if cur_blocks.is_empty() {
            return;
        }
        let md = cur_blocks.join("\n\n");
        let wc = count_words(&md);
        let idx = pages.len();
        pages.push(WordPage {
            index: idx,
            markdown: md,
            word_count: wc,
            has_hard_break_before: *cur_hard_break,
            omitted_images: *cur_omitted,
        });
        cur_blocks.clear();
        *cur_weight = 0.0;
        *cur_hard_break = false;
        *cur_omitted = 0;
    };

    for i in 0..chunks.len() {
        let ch = &chunks[i];
        let next_weight = chunks.get(i + 1).map(|n| n.weight).unwrap_or(0.0);

        let should_break_hard = ch.hard_break_before && !cur_blocks.is_empty();
        let would_overflow = !cur_blocks.is_empty() && (cur_weight + ch.weight > budget);
        let would_orphan_heading = !cur_blocks.is_empty()
            && ch.heading_level.is_some()
            && (cur_weight + ch.weight + next_weight.min(10.0) > budget);

        if should_break_hard || would_overflow || would_orphan_heading {
            flush(&mut pages, &mut cur_blocks, &mut cur_weight, &mut cur_hard_break, &mut cur_omitted);
            cur_hard_break = ch.hard_break_before;
        }

        let target_page_idx = pages.len();
        if let (Some(level), Some(heading_title)) = (ch.heading_level, &ch.heading_title) {
            if level <= 3 && toc.len() < 160 {
                toc.push(TocItem {
                    id: format!("toc-{target_page_idx}-{}", toc.len()),
                    level,
                    title: truncate_to_width(heading_title, 30.0),
                    page_index: target_page_idx,
                });
            }
        }

        total_words += count_words(&ch.markdown);
        cur_weight += ch.weight;
        cur_omitted += ch.omitted_images;
        cur_blocks.push(ch.markdown.clone());
    }

    flush(&mut pages, &mut cur_blocks, &mut cur_weight, &mut cur_hard_break, &mut cur_omitted);

    if pages.is_empty() {
        pages.push(WordPage {
            index: 0,
            markdown: "*（空白文档）*".to_string(),
            word_count: 0,
            has_hard_break_before: false,
            omitted_images: 0,
        });
    }

    ParsedWordDocument {
        title: title.to_string(),
        format_badge: badge.to_string(),
        density: density.as_str().to_string(),
        pages,
        toc,
        total_words,
        total_tables,
        total_images,
        warnings: Vec::new(),
        compat_mode,
    }
}

/// Splits an oversized Markdown GFM table into chunks that repeat the header + separator row.
pub fn split_markdown_table(md: &str, max_data_rows: usize) -> Vec<String> {
    let lines: Vec<&str> = md.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() <= max_data_rows + 2 {
        return vec![md.to_string()];
    }
    let header = lines[0];
    let sep = lines[1];
    let body = &lines[2..];
    let step = max_data_rows.max(4);
    let mut slices = Vec::new();
    for chunk in body.chunks(step) {
        let mut s = String::new();
        s.push_str(header);
        s.push('\n');
        s.push_str(sep);
        for row in chunk {
            s.push('\n');
            s.push_str(row);
        }
        slices.push(s);
    }
    slices
}

/// Renders one Word logical page as a crisp A4 paper PNG via Host Skia `canvas.render` (HiDPI aware).
pub fn render_word_page_canvas(
    doc: &ParsedWordDocument,
    page_index: usize,
    width: i32,
    height: i32,
    output_path: &str,
) -> Result<(i32, i32), String> {
    let page = doc
        .pages
        .get(page_index)
        .or_else(|| doc.pages.first())
        .ok_or_else(|| "文档无可用页面。".to_string())?;

    let w = width.clamp(420, 3200) as f64;
    let h = height.clamp(560, 4400) as f64;
    let pad_x = (w * 0.085).clamp(32.0, 140.0);
    let top_y = (h * 0.06).clamp(34.0, 110.0);
    let bottom_y = h - (h * 0.065).clamp(38.0, 120.0);
    let body_w = w - pad_x * 2.0;

    let mut layers: Vec<Value> = Vec::new();
    let scale = (w / 760.0).clamp(0.75, 3.2);
    layers.push(rect_layer(0.0, 0.0, w, 4.0 * scale, Some(WORD_BLUE), None, 0.0, 0.0));
    layers.push(text_layer(
        &truncate_to_width(&doc.title, 46.0),
        pad_x,
        top_y - 20.0 * scale,
        10.5 * scale,
        "medium",
        CANVAS_SUBTLE,
        "left",
        Some(body_w * 0.72),
    ));
    layers.push(text_layer(
        &doc.format_badge,
        w - pad_x,
        top_y - 20.0 * scale,
        10.0 * scale,
        "semibold",
        WORD_BLUE,
        "right",
        None,
    ));
    layers.push(line_layer(pad_x, top_y - 2.0, w - pad_x, top_y - 2.0, 0.8 * scale, CANVAS_DIVIDER));

    let mut cy = top_y + 18.0 * scale;

    for block in page.markdown.split("\n\n") {
        let trimmed = block.trim();
        if trimmed.is_empty() {
            continue;
        }
        if cy > bottom_y - 16.0 * scale {
            break;
        }
        if trimmed == "---" {
            layers.push(line_layer(pad_x, cy + 6.0 * scale, w - pad_x, cy + 6.0 * scale, 0.9 * scale, CANVAS_DIVIDER));
            cy += 16.0 * scale;
            continue;
        }
        if let Some((lvl, heading)) = detect_heading_from_markdown(trimmed) {
            let fs = match lvl {
                1 => 22.0 * scale,
                2 => 17.5 * scale,
                3 => 14.5 * scale,
                _ => 13.0 * scale,
            };
            if lvl <= 2 {
                cy += 6.0 * scale;
            }
            let lines = wrap_text_lines(&heading, body_w / (fs * 0.56), 3);
            for ln in lines {
                if cy + fs * 1.3 > bottom_y {
                    break;
                }
                layers.push(text_layer(
                    &ln,
                    pad_x,
                    cy,
                    fs,
                    "bold",
                    if lvl == 1 { WORD_BLUE } else { CANVAS_INK },
                    "left",
                    Some(body_w),
                ));
                cy += fs * 1.38;
            }
            if lvl == 1 {
                layers.push(line_layer(pad_x, cy + 2.0 * scale, w - pad_x, cy + 2.0 * scale, 1.0 * scale, WORD_BLUE_SOFT));
                cy += 8.0 * scale;
            } else {
                cy += 4.0 * scale;
            }
            continue;
        }

        if trimmed.starts_with('|') && trimmed.contains("\n| ---") {
            let rows = parse_simple_md_table(trimmed);
            if !rows.is_empty() {
                let row_h = (22.0 * scale).min((bottom_y - cy) / rows.len().max(1) as f64);
                let cols = rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
                let col_w = body_w / cols as f64;
                for (ri, row) in rows.iter().take(18).enumerate() {
                    if cy + row_h > bottom_y {
                        break;
                    }
                    let bg = if ri == 0 {
                        WORD_BLUE_SOFT
                    } else if ri % 2 == 0 {
                        CANVAS_HEADER_BG
                    } else {
                        PAPER_BG
                    };
                    layers.push(rect_layer(pad_x, cy, body_w, row_h, Some(bg), Some(CANVAS_DIVIDER), 0.7 * scale, 0.0));
                    for ci in 0..cols {
                        let cx = pad_x + ci as f64 * col_w;
                        if ci > 0 {
                            layers.push(line_layer(cx, cy, cx, cy + row_h, 0.6 * scale, CANVAS_DIVIDER));
                        }
                        let cell = row.get(ci).map(|s| s.as_str()).unwrap_or("");
                        layers.push(text_layer(
                            &truncate_to_width(cell, (col_w / (6.6 * scale)).max(4.0)),
                            cx + 6.0 * scale,
                            cy + (row_h - 12.0 * scale) * 0.5,
                            10.5 * scale,
                            if ri == 0 { "semibold" } else { "regular" },
                            CANVAS_INK,
                            "left",
                            Some(col_w - 10.0 * scale),
                        ));
                    }
                    cy += row_h;
                }
                cy += 10.0 * scale;
            }
            continue;
        }

        if trimmed.starts_with('>') {
            let clean = trimmed
                .lines()
                .map(|l| l.trim_start_matches('>').trim())
                .collect::<Vec<_>>()
                .join(" ");
            let lines = wrap_text_lines(&clean, (body_w - 20.0 * scale) / (7.0 * scale), 6);
            let box_h = lines.len() as f64 * 18.0 * scale + 12.0 * scale;
            layers.push(rect_layer(pad_x, cy, body_w, box_h, Some(CANVAS_HEADER_BG), None, 0.0, 4.0 * scale));
            layers.push(rect_layer(pad_x, cy, 3.5 * scale, box_h, Some(WORD_BLUE), None, 0.0, 2.0 * scale));
            let mut qy = cy + 6.0 * scale;
            for ln in lines {
                if qy + 16.0 * scale > bottom_y {
                    break;
                }
                layers.push(text_layer(&ln, pad_x + 12.0 * scale, qy, 11.5 * scale, "regular", CANVAS_MUTED, "left", Some(body_w - 20.0 * scale)));
                qy += 18.0 * scale;
            }
            cy += box_h + 10.0 * scale;
            continue;
        }

        let plain = strip_md_inline(trimmed);
        let fs = 12.5 * scale;
        let max_chars = (body_w / (fs * 0.54)).max(12.0);
        let lines = wrap_text_lines(&plain, max_chars, 24);
        for ln in lines {
            if cy + fs * 1.45 > bottom_y {
                break;
            }
            layers.push(text_layer(&ln, pad_x, cy, fs, "regular", CANVAS_INK, "left", Some(body_w)));
            cy += fs * 1.5;
        }
        cy += 8.0 * scale;
    }

    layers.push(line_layer(pad_x, bottom_y + 6.0 * scale, w - pad_x, bottom_y + 6.0 * scale, 0.7 * scale, CANVAS_DIVIDER));
    layers.push(text_layer(
        &format!("第 {} 页 / 共 {} 页", page_index + 1, doc.pages.len()),
        w * 0.5,
        bottom_y + 14.0 * scale,
        10.5 * scale,
        "regular",
        CANVAS_MUTED,
        "center",
        None,
    ));

    render_canvas_to_file(
        w.round() as i32,
        h.round() as i32,
        PAPER_BG,
        output_path,
        "png",
        92,
        layers,
    )
}

fn detect_heading_from_markdown(md: &str) -> Option<(usize, String)> {
    let first = md.lines().next()?.trim();
    if !first.starts_with('#') {
        return None;
    }
    let level = first.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = first[level..].trim();
    if rest.is_empty() {
        None
    } else {
        Some((level, strip_md_inline(rest)))
    }
}

fn estimate_block_weight(
    md: &str,
    density: PageDensity,
    is_table: bool,
    heading: Option<usize>,
    has_image: bool,
) -> f64 {
    if let Some(level) = heading {
        return match level {
            1 => 4.2,
            2 => 3.2,
            _ => 2.4,
        };
    }
    if is_table {
        let rows = md.lines().filter(|l| !l.trim().is_empty()).count();
        return (rows as f64 * 1.15).max(3.0);
    }
    if has_image || md.contains("data:image/") {
        return 14.0;
    }
    let lines = canvas_theme::estimate_wrapped_lines(md, density.line_width_chars()) as f64;
    lines + 0.85
}

fn count_words(text: &str) -> usize {
    let cleaned = strip_data_uri_and_tokens(text);
    let mut cjk = 0usize;
    let mut in_word = false;
    let mut latin_words = 0usize;
    for ch in cleaned.chars() {
        if canvas_theme::is_wide_char(ch) {
            cjk += 1;
            in_word = false;
        } else if ch.is_alphanumeric() {
            if !in_word {
                latin_words += 1;
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    cjk + latin_words
}

fn strip_data_uri_and_tokens(s: &str) -> String {
    let mut out = s.to_string();
    while let Some(start) = out.find(IMG_TOKEN_PREFIX) {
        if let Some(end) = out[start..].find(IMG_TOKEN_SUFFIX) {
            out.replace_range(start..start + end + IMG_TOKEN_SUFFIX.len(), " ");
            continue;
        }
        break;
    }
    while let Some(start) = out.find("![") {
        if let Some(mid) = out[start..].find("](data:image/") {
            let abs_mid = start + mid;
            if let Some(end) = out[abs_mid..].find(')') {
                out.replace_range(start..abs_mid + end + 1, " ");
                continue;
            }
        }
        break;
    }
    out
}

fn parse_simple_md_table(md: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for (i, line) in md.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || (i == 1 && t.contains("---")) {
            continue;
        }
        let cells: Vec<String> = t
            .trim_matches('|')
            .split('|')
            .map(|c| strip_md_inline(c.trim()))
            .collect();
        if !cells.is_empty() {
            rows.push(cells);
        }
    }
    rows
}

fn strip_md_inline(s: &str) -> String {
    let mut out = strip_data_uri_and_tokens(s);
    for tok in ["***", "**", "~~", "`", "<sup>", "</sup>"] {
        out = out.replace(tok, "");
    }
    let mut unescaped = String::with_capacity(out.len());
    let mut chars = out.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(&next) = chars.peek() {
                if matches!(next, '\\' | '+' | '-' | '.' | '(' | ')' | '[' | ']' | '*' | '_' | '#' | '|' | '!' | '{' | '}' | '>' | '~') {
                    unescaped.push(next);
                    chars.next();
                    continue;
                }
            }
        }
        unescaped.push(ch);
    }
    out = unescaped;
    while let Some(start) = out.find("![") {
        if let Some(mid) = out[start..].find("](") {
            let abs_mid = start + mid;
            if let Some(end) = out[abs_mid..].find(')') {
                let alt = out[start + 2..abs_mid].to_string();
                let label = if alt.is_empty() { "[图片]".to_string() } else { format!("[图片: {alt}]") };
                out.replace_range(start..abs_mid + end + 1, &label);
                continue;
            }
        }
        break;
    }
    while let Some(start) = out.find('[') {
        if let Some(mid) = out[start..].find("](") {
            let abs_mid = start + mid;
            if let Some(end) = out[abs_mid..].find(')') {
                let label = out[start + 1..abs_mid].to_string();
                out.replace_range(start..abs_mid + end + 1, &label);
                continue;
            }
        }
        break;
    }
    out
}
