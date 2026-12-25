use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use undoc::model::{
    Block, HeadingLevel, ListType, Paragraph, Resource, ResourceRole, ResourceType, RevisionType,
    TextRun,
};

use crate::canvas_theme::{
    self, line_layer, rect_layer, render_canvas_to_file, text_layer, truncate_to_width,
    wrap_text_lines, CANVAS_DIVIDER, CANVAS_HEADER_BG, CANVAS_INK, CANVAS_MUTED, CANVAS_SUBTLE,
    PAPER_BG, WORD_BLUE, WORD_BLUE_SOFT,
};
use crate::router::{
    file_extension, file_name_of, format_bytes, join_virtual, write_bytes_chunked,
};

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
pub const WORD_CACHE_SCHEMA_VERSION: u32 = 2;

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

    pub fn spacing_factor(&self) -> f64 {
        match self {
            Self::Compact => 0.65,
            Self::Standard => 1.0,
            Self::Relaxed => 1.35,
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WordBlockKind {
    #[default]
    Text,
    Code,
    Table,
    Image,
    Note,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyledTextFragment {
    pub text: String,
    #[serde(default)]
    pub open: String,
    #[serde(default)]
    pub close: String,
    #[serde(default = "default_font_scale")]
    pub font_scale: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticTableCell {
    pub markdown: String,
    pub plain: String,
    #[serde(default = "default_col_span")]
    pub col_span: u32,
    #[serde(default = "default_font_scale")]
    pub font_scale: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticTableRow {
    #[serde(default)]
    pub cells: Vec<SemanticTableCell>,
    #[serde(default)]
    pub start_columns: Vec<usize>,
    #[serde(default)]
    pub height_twips: Option<u32>,
    #[serde(default)]
    pub is_header: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticTableData {
    #[serde(default)]
    pub column_widths: Vec<u32>,
    #[serde(default)]
    pub rows: Vec<SemanticTableRow>,
}

fn default_font_scale() -> f64 {
    1.0
}

fn default_col_span() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
    #[serde(default)]
    pub kind: WordBlockKind,
    #[serde(default)]
    pub fragments: Vec<StyledTextFragment>,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub continuation_prefix: String,
    #[serde(default = "default_font_scale")]
    pub font_scale: f64,
    #[serde(default)]
    pub paragraph_spacing: f64,
    #[serde(default)]
    pub code_lines: Vec<String>,
    #[serde(default)]
    pub table: Option<SemanticTableData>,
    #[serde(default)]
    pub image_width_pt: f64,
    #[serde(default)]
    pub image_height_pt: f64,
}

/// Compact density-independent cache stored as `word_blocks.json` (no duplicated pages or Base64 blobs).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedWordDocument {
    #[serde(default)]
    pub schema_version: u32,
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
                                return (
                                    Some(format!("{IMG_TOKEN_PREFIX}{key}{IMG_TOKEN_SUFFIX}")),
                                    0,
                                );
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
                    return (
                        Some(format!("{IMG_TOKEN_PREFIX}{key}{IMG_TOKEN_SUFFIX}")),
                        0,
                    );
                }
            }
        }

        // Compression path: resize + JPEG-compress via host native SkiaSharp `canvas.render`.
        if let (Some(dir), false) = (self.work_dir.as_deref(), res.data.is_empty()) {
            if is_compressible_image(res) {
                let target = self.per_image_raw_cap.min(MAX_SINGLE_INLINE_IMAGE_BYTES);
                if let Some((jpeg_bytes, _)) = compress_image_via_host_canvas(dir, idx, res, target)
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
                                return (
                                    Some(format!("{IMG_TOKEN_PREFIX}{key}{IMG_TOKEN_SUFFIX}")),
                                    0,
                                );
                            }
                        }
                    }
                }
            }
        }

        self.omitted_count += 1;
        let size_bytes = if res.data.is_empty() {
            res.size
        } else {
            res.data.len()
        };
        let placeholder = format!("> [图片：{alt}（{}）]", format_bytes(size_bytes as u64));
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
            if let Some(name) = section
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                blocks.push(SemanticWordBlock {
                    markdown: format!("## {name}"),
                    heading_level: Some(2),
                    heading_title: Some(name.to_string()),
                    hard_break_before: next_hard_break,
                    kind: WordBlockKind::Text,
                    fragments: vec![StyledTextFragment {
                        text: name.to_string(),
                        open: String::new(),
                        close: String::new(),
                        font_scale: 1.25,
                    }],
                    prefix: "## ".to_string(),
                    continuation_prefix: String::new(),
                    font_scale: 1.25,
                    paragraph_spacing: 0.4,
                    ..Default::default()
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
                    next_hard_break = append_paragraph_blocks(
                        p,
                        &doc.resources,
                        &mut img_builder,
                        next_hard_break,
                        &mut blocks,
                    );
                }
                Block::Table(t) => {
                    if let Some(block) = build_table_block(t, next_hard_break) {
                        if block.kind == WordBlockKind::Table {
                            total_tables += 1;
                        }
                        blocks.push(block);
                        next_hard_break = false;
                    }
                }
                Block::Image {
                    resource_id,
                    alt_text,
                    width,
                    height,
                } => {
                    let (md_opt, omitted) =
                        img_builder.capture_image(&doc.resources, resource_id, alt_text.as_deref());
                    if let Some(md) = md_opt {
                        let has_img = md.contains(IMG_TOKEN_PREFIX);
                        let (width_pt, height_pt) =
                            image_metrics(&doc.resources, resource_id, *width, *height);
                        blocks.push(SemanticWordBlock {
                            markdown: md,
                            hard_break_before: next_hard_break,
                            omitted_images: omitted,
                            has_image: has_img,
                            kind: WordBlockKind::Image,
                            image_width_pt: width_pt,
                            image_height_pt: height_pt,
                            font_scale: 1.0,
                            ..Default::default()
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
                            hard_break_before: next_hard_break,
                            kind: WordBlockKind::Note,
                            fragments: vec![StyledTextFragment {
                                text,
                                open: String::new(),
                                close: String::new(),
                                font_scale: 1.0,
                            }],
                            prefix: format!("> **注 [{label}]：** "),
                            font_scale: 1.0,
                            paragraph_spacing: 0.35,
                            ..Default::default()
                        });
                        next_hard_break = false;
                    }
                }
            }
        }
    }

    let mut blocks = coalesce_code_blocks(blocks);
    let total_images = primary_resource_images.max(img_builder.emitted_ids.len());
    if blocks.is_empty() {
        blocks.push(SemanticWordBlock {
            markdown: "*（此文档不包含可提取的正文文本）*".to_string(),
            kind: WordBlockKind::Text,
            fragments: vec![StyledTextFragment {
                text: "（此文档不包含可提取的正文文本）".to_string(),
                open: "*".to_string(),
                close: "*".to_string(),
                font_scale: 1.0,
            }],
            font_scale: 1.0,
            paragraph_spacing: 0.35,
            ..Default::default()
        });
    }

    Ok(CachedWordDocument {
        schema_version: WORD_CACHE_SCHEMA_VERSION,
        title: file_name_of(file_name),
        format_badge: badge,
        blocks,
        images: img_builder.cached,
        total_tables,
        total_images,
        compat_mode: is_legacy_doc,
    })
}

fn default_run_scale(run: &TextRun) -> f64 {
    run.style
        .size
        .map(|half_points| (half_points as f64 / 22.0).clamp(0.75, 2.5))
        .unwrap_or(1.0)
}

fn run_markdown_markers(run: &TextRun) -> (String, String) {
    let mut open = String::new();
    let mut close = String::new();
    if run.style.strikethrough && !run.style.code {
        open.push_str("~~");
        close.insert_str(0, "~~");
    }
    if run.style.code {
        open.push('`');
        close.insert(0, '`');
    } else if run.style.bold && run.style.italic {
        open.push_str("***");
        close.insert_str(0, "***");
    } else if run.style.bold {
        open.push_str("**");
        close.insert_str(0, "**");
    } else if run.style.italic {
        open.push('*');
        close.insert(0, '*');
    }
    if let Some(url) = run
        .hyperlink
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
    {
        open = format!("[{open}");
        close = format!("{close}]({url})");
    }
    (open, close)
}

fn runs_to_fragments(runs: &[TextRun]) -> Vec<StyledTextFragment> {
    let mut fragments = Vec::new();
    for run in runs {
        if run.revision == RevisionType::Deleted || run.style.hidden {
            continue;
        }
        let scale = default_run_scale(run);
        if let Some(label) = run.note.as_deref().filter(|label| !label.is_empty()) {
            fragments.push(StyledTextFragment {
                text: label.to_string(),
                open: "<sup>[".to_string(),
                close: "]</sup>".to_string(),
                font_scale: scale,
            });
            continue;
        }
        if run.text.is_empty() && !run.line_break {
            continue;
        }
        let (open, close) = run_markdown_markers(run);
        let mut text = if run.style.code {
            run.text.replace('`', "\\`")
        } else {
            run.text.clone()
        };
        if run.line_break {
            text.push('\n');
        }
        fragments.push(StyledTextFragment {
            text,
            open,
            close,
            font_scale: scale,
        });
    }
    trim_fragment_edges(&mut fragments);
    fragments
}

fn trim_fragment_edges(fragments: &mut Vec<StyledTextFragment>) {
    let mut leading = true;
    for fragment in fragments.iter_mut() {
        if !leading {
            break;
        }
        let trimmed = fragment.text.trim_start().to_string();
        if trimmed.is_empty() {
            fragment.text.clear();
        } else {
            fragment.text = trimmed;
            leading = false;
        }
    }
    let mut trailing = true;
    for fragment in fragments.iter_mut().rev() {
        if !trailing {
            break;
        }
        let trimmed = fragment.text.trim_end().to_string();
        if trimmed.is_empty() {
            fragment.text.clear();
        } else {
            fragment.text = trimmed;
            trailing = false;
        }
    }
    fragments.retain(|fragment| !fragment.text.is_empty());
}

fn render_fragments_markdown(fragments: &[StyledTextFragment]) -> String {
    let mut out = String::new();
    for fragment in fragments {
        out.push_str(&fragment.open);
        out.push_str(&fragment.text);
        out.push_str(&fragment.close);
    }
    out
}

fn fragments_plain_text(fragments: &[StyledTextFragment]) -> String {
    fragments
        .iter()
        .map(|fragment| fragment.text.as_str())
        .collect()
}

fn max_fragment_scale(fragments: &[StyledTextFragment]) -> f64 {
    fragments
        .iter()
        .map(|fragment| fragment.font_scale)
        .fold(1.0, f64::max)
}

fn split_runs_on_page_breaks(runs: &[TextRun]) -> (Vec<Vec<TextRun>>, bool) {
    let mut segments = vec![Vec::new()];
    let mut trailing_break = false;
    for run in runs {
        let mut segment_run = run.clone();
        let has_break = segment_run.page_break;
        segment_run.page_break = false;
        let has_content =
            !segment_run.text.is_empty() || segment_run.line_break || segment_run.note.is_some();
        if has_content {
            segments.last_mut().unwrap().push(segment_run);
            trailing_break = false;
        }
        if has_break {
            trailing_break = true;
            segments.push(Vec::new());
        }
    }
    (segments, trailing_break)
}

fn code_lines_from_runs(runs: &[TextRun]) -> Vec<String> {
    let mut lines = vec![String::new()];
    for run in runs {
        if run.revision == RevisionType::Deleted || run.style.hidden {
            continue;
        }
        for ch in run.text.chars() {
            if ch == '\r' {
                continue;
            }
            if ch == '\n' {
                lines.push(String::new());
            } else {
                lines.last_mut().unwrap().push(ch);
            }
        }
        if run.line_break {
            lines.push(String::new());
        }
    }
    if lines.len() > 1 && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

fn longest_backtick_run(lines: &[String]) -> usize {
    let mut longest = 0usize;
    let mut current = 0usize;
    for ch in lines.join("\n").chars() {
        if ch == '`' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

fn detect_code_language(first_line: &str) -> Option<&'static str> {
    match first_line.trim().to_ascii_lowercase().as_str() {
        "javascript" | "js" => Some("javascript"),
        "typescript" | "ts" => Some("typescript"),
        "jsx" => Some("jsx"),
        "tsx" => Some("tsx"),
        "json" => Some("json"),
        "html" | "htm" => Some("html"),
        "css" => Some("css"),
        "scss" => Some("scss"),
        "less" => Some("less"),
        "bash" | "shell" | "sh" | "zsh" => Some("bash"),
        "python" | "py" => Some("python"),
        "java" => Some("java"),
        "kotlin" | "kt" => Some("kotlin"),
        "swift" => Some("swift"),
        "rust" | "rs" => Some("rust"),
        "go" | "golang" => Some("go"),
        "sql" => Some("sql"),
        "xml" => Some("xml"),
        "yaml" | "yml" => Some("yaml"),
        "markdown" | "md" => Some("markdown"),
        "c" => Some("c"),
        "c++" | "cpp" | "cc" => Some("cpp"),
        "c#" | "csharp" | "cs" => Some("csharp"),
        "php" => Some("php"),
        "ruby" | "rb" => Some("ruby"),
        "vue" => Some("vue"),
        _ => None,
    }
}

pub(crate) fn render_code_fence(lines: &[String]) -> String {
    let (lang, body_lines) = if lines.len() >= 2 {
        if let Some(detected) = detect_code_language(&lines[0]) {
            (detected, &lines[1..])
        } else {
            ("", lines)
        }
    } else {
        ("", lines)
    };
    let fence = "`".repeat(longest_backtick_run(body_lines).max(2) + 1);
    format!("{fence}{lang}\n{}\n{fence}", body_lines.join("\n"))
}

fn paragraph_prefix(
    p: &Paragraph,
    fragments: &[StyledTextFragment],
) -> (String, String, Option<(usize, String)>) {
    if p.heading != HeadingLevel::None {
        let depth = crate::undoc_fallback::heading_depth(p.heading);
        let title = fragments_plain_text(fragments)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        return (
            format!("{} ", "#".repeat(depth)),
            String::new(),
            Some((depth, title)),
        );
    }
    if let Some(list) = &p.list_info {
        if list.list_type != ListType::None {
            let indent = "  ".repeat(list.level.min(6) as usize);
            let marker = match list.list_type {
                ListType::Numbered => format!("{}.", list.number.unwrap_or(1)),
                ListType::Bullet | ListType::None => "-".to_string(),
            };
            let prefix = format!("{indent}{marker} ");
            let continuation = " ".repeat(prefix.chars().count());
            return (prefix, continuation, None);
        }
    }
    (String::new(), String::new(), None)
}

fn paragraph_spacing_units(p: &Paragraph) -> f64 {
    if p.heading != HeadingLevel::None {
        0.45
    } else if p.list_info.is_some() {
        0.15
    } else if p.code_block {
        0.0
    } else {
        0.35
    }
}

fn image_metrics(
    resources: &BTreeMap<String, Resource>,
    resource_id: &str,
    width_emu: Option<u32>,
    height_emu: Option<u32>,
) -> (f64, f64) {
    if let Some((width, height)) = width_emu.zip(height_emu).filter(|(w, h)| *w > 0 && *h > 0) {
        return (width as f64 / 12700.0, height as f64 / 12700.0);
    }
    if let Some(resource) = resources.get(resource_id) {
        if let Some((width, height)) = resource
            .width
            .zip(resource.height)
            .filter(|(w, h)| *w > 0 && *h > 0)
        {
            return (width as f64 * 0.75, height as f64 * 0.75);
        }
    }
    (320.0, 240.0)
}

fn append_paragraph_blocks(
    p: &Paragraph,
    resources: &BTreeMap<String, Resource>,
    img_builder: &mut ImageCacheBuilder,
    initial_hard_break: bool,
    blocks: &mut Vec<SemanticWordBlock>,
) -> bool {
    let (segments, trailing_break) = split_runs_on_page_breaks(&p.runs);
    let mut emitted = false;
    let mut code_scale = 1.0f64;

    if p.code_block {
        for (idx, runs) in segments.iter().enumerate() {
            if runs.is_empty() && idx > 0 {
                continue;
            }
            let lines = code_lines_from_runs(runs);
            let scale = runs.iter().map(default_run_scale).fold(1.0, f64::max);
            code_scale = code_scale.max(scale);
            let hard_break_before = if emitted { idx > 0 } else { initial_hard_break };
            blocks.push(SemanticWordBlock {
                markdown: render_code_fence(&lines),
                hard_break_before,
                kind: WordBlockKind::Code,
                code_lines: lines,
                font_scale: code_scale,
                ..Default::default()
            });
            emitted = true;
        }
    } else {
        for (idx, runs) in segments.iter().enumerate() {
            let fragments = runs_to_fragments(runs);
            if fragments.is_empty() {
                continue;
            }
            let (prefix, continuation_prefix, heading) = paragraph_prefix(p, &fragments);
            let mut markdown = render_fragments_markdown(&fragments);
            if !prefix.is_empty() && !markdown.is_empty() {
                markdown = format!("{prefix}{markdown}");
            }
            let scale = max_fragment_scale(&fragments);
            let hard_break_before = if emitted { idx > 0 } else { initial_hard_break };
            blocks.push(SemanticWordBlock {
                markdown,
                heading_level: heading.as_ref().map(|(level, _)| *level),
                heading_title: heading.map(|(_, title)| title),
                hard_break_before,
                kind: WordBlockKind::Text,
                fragments,
                prefix,
                continuation_prefix,
                font_scale: scale,
                paragraph_spacing: paragraph_spacing_units(p),
                ..Default::default()
            });
            emitted = true;
        }
    }

    for image in &p.images {
        if image.hidden {
            continue;
        }
        let (markdown, omitted) =
            img_builder.capture_image(resources, &image.resource_id, image.alt_text.as_deref());
        if let Some(markdown) = markdown {
            let has_image = markdown.contains(IMG_TOKEN_PREFIX);
            let (width_pt, height_pt) =
                image_metrics(resources, &image.resource_id, image.width, image.height);
            blocks.push(SemanticWordBlock {
                markdown,
                hard_break_before: if emitted { false } else { initial_hard_break },
                omitted_images: omitted,
                has_image,
                kind: WordBlockKind::Image,
                image_width_pt: width_pt,
                image_height_pt: height_pt,
                font_scale: 1.0,
                ..Default::default()
            });
            emitted = true;
        }
    }

    trailing_break
}

fn build_table_block(
    t: &undoc::model::Table,
    hard_break_before: bool,
) -> Option<SemanticWordBlock> {
    if t.rows.is_empty() {
        return None;
    }
    if t.rows.len() == 1 && t.rows[0].cells.len() == 1 {
        let cell = &t.rows[0].cells[0];
        if is_code_like_table_cell(cell) {
            let mut code_lines = Vec::new();
            let mut font_scale = 1.0f64;
            for paragraph in &cell.content {
                if !code_lines.is_empty() && !paragraph.runs.is_empty() {
                    code_lines.push(String::new());
                }
                code_lines.extend(code_lines_from_runs(&paragraph.runs));
                font_scale = font_scale.max(
                    paragraph
                        .runs
                        .iter()
                        .map(default_run_scale)
                        .fold(1.0, f64::max),
                );
            }
            while code_lines.len() > 1
                && code_lines
                    .last()
                    .is_some_and(|line| line.trim().is_empty())
            {
                code_lines.pop();
            }
            if code_lines.iter().any(|line| !line.trim().is_empty()) {
                return Some(SemanticWordBlock {
                    markdown: render_code_fence(&code_lines),
                    hard_break_before,
                    kind: WordBlockKind::Code,
                    code_lines,
                    font_scale,
                    ..Default::default()
                });
            }
        }
    }
    let start_columns_by_row = t.cell_columns();
    let rows: Vec<SemanticTableRow> = t
        .rows
        .iter()
        .enumerate()
        .map(|(row_idx, row)| {
            let cells = row
                .cells
                .iter()
                .map(|cell| {
                    let mut markdown = cell
                        .content
                        .iter()
                        .map(|p| render_runs_markdown(&p.runs))
                        .filter(|text| !text.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join("<br>");
                    let mut plain = cell
                        .content
                        .iter()
                        .map(|p| p.plain_text())
                        .filter(|text| !text.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join("\n");
                    for nested in &cell.nested_tables {
                        let nested_text = nested
                            .rows
                            .iter()
                            .map(|nested_row| {
                                nested_row
                                    .cells
                                    .iter()
                                    .map(|nested_cell| nested_cell.plain_text())
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !nested_text.trim().is_empty() {
                            if !plain.is_empty() {
                                plain.push('\n');
                            }
                            plain.push_str(&nested_text);
                            if !markdown.is_empty() {
                                markdown.push_str("<br>");
                            }
                            markdown.push_str(&nested_text.replace('\n', "<br>"));
                        }
                    }
                    let font_scale = cell
                        .content
                        .iter()
                        .flat_map(|p| p.runs.iter())
                        .map(default_run_scale)
                        .fold(1.0, f64::max);
                    SemanticTableCell {
                        markdown: markdown
                            .replace('\n', "<br>")
                            .replace('|', "\\|")
                            .trim()
                            .to_string(),
                        plain,
                        col_span: cell.col_span.max(1),
                        font_scale,
                    }
                })
                .collect();
            SemanticTableRow {
                cells,
                start_columns: start_columns_by_row
                    .get(row_idx)
                    .cloned()
                    .unwrap_or_default(),
                height_twips: row.height,
                is_header: row_idx == 0 || row.is_header,
            }
        })
        .collect();
    Some(SemanticWordBlock {
        markdown: render_table_markdown(t).unwrap_or_default(),
        is_table: true,
        hard_break_before,
        kind: WordBlockKind::Table,
        table: Some(SemanticTableData {
            column_widths: t.column_widths.clone().unwrap_or_default(),
            rows,
        }),
        font_scale: 1.0,
        ..Default::default()
    })
}

fn is_monospace_font(font: &str) -> bool {
    let lower = font.to_ascii_lowercase();
    lower.contains("mono")
        || lower.contains("consolas")
        || lower.contains("courier")
        || lower.contains("menlo")
        || lower.contains("monaco")
}

fn is_code_like_table_cell(cell: &undoc::model::Cell) -> bool {
    let has_line_break = cell
        .content
        .iter()
        .flat_map(|paragraph| paragraph.runs.iter())
        .any(|run| run.line_break);
    if !has_line_break {
        return false;
    }
    let mut saw_text = false;
    for run in cell
        .content
        .iter()
        .flat_map(|paragraph| paragraph.runs.iter())
    {
        if run.revision == RevisionType::Deleted || run.style.hidden || run.text.trim().is_empty() {
            continue;
        }
        saw_text = true;
        let monospace = run.style.code
            || run
                .style
                .font
                .as_deref()
                .is_some_and(is_monospace_font);
        if !monospace {
            return false;
        }
    }
    saw_text
}

fn coalesce_code_blocks(blocks: Vec<SemanticWordBlock>) -> Vec<SemanticWordBlock> {
    let mut result = Vec::with_capacity(blocks.len());
    let mut pending_code: Option<SemanticWordBlock> = None;

    let flush = |result: &mut Vec<SemanticWordBlock>,
                 pending_code: &mut Option<SemanticWordBlock>| {
        if let Some(mut code) = pending_code.take() {
            code.markdown = render_code_fence(&code.code_lines);
            result.push(code);
        }
    };

    for block in blocks {
        if block.kind == WordBlockKind::Code {
            if let Some(pending) = pending_code.as_mut() {
                if !block.hard_break_before {
                    pending.code_lines.extend(block.code_lines);
                    pending.font_scale = pending.font_scale.max(block.font_scale);
                    continue;
                }
            }
            flush(&mut result, &mut pending_code);
            pending_code = Some(block);
        } else {
            flush(&mut result, &mut pending_code);
            result.push(block);
        }
    }
    flush(&mut result, &mut pending_code);
    result
}

/// Paginates a cached semantic Word document in memory — instant for 200+ page docs.
pub fn paginate_cached(cached: &CachedWordDocument, density: PageDensity) -> ParsedWordDocument {
    crate::word_layout::paginate_cached_with_layout(cached, density)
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
                if let Some(url) = run
                    .hyperlink
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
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
            "image/png"
                | "image/jpeg"
                | "image/jpg"
                | "image/gif"
                | "image/webp"
                | "image/bmp"
                | "image/tiff"
        ) {
            return true;
        }
    }
    if let Some(name) = res.filename.as_deref() {
        let ext = file_extension(name);
        return matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff"
        );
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
        let layer =
            canvas_theme::image_layer(&src_path, 0.0, 0.0, tw as f64, th as f64, "contain", 0.0);
        let rendered =
            render_canvas_to_file(tw, th, PAPER_BG, &out_path, "jpeg", quality, vec![layer]);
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
        let smaller = best
            .as_ref()
            .map(|(b, _)| bytes.len() < b.len())
            .unwrap_or(true);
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
            if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker)
            {
                continue;
            }
            if i + 2 > data.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
                && i + 7 <= data.len()
            {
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
    layers.push(rect_layer(
        0.0,
        0.0,
        w,
        4.0 * scale,
        Some(WORD_BLUE),
        None,
        0.0,
        0.0,
    ));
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
    layers.push(line_layer(
        pad_x,
        top_y - 2.0,
        w - pad_x,
        top_y - 2.0,
        0.8 * scale,
        CANVAS_DIVIDER,
    ));

    let mut cy = top_y + 18.0 * scale;

    for block in split_page_blocks(&page.markdown) {
        let trimmed = block.trim();
        if trimmed.is_empty() {
            continue;
        }
        if cy > bottom_y - 16.0 * scale {
            break;
        }
        if trimmed == "---" {
            layers.push(line_layer(
                pad_x,
                cy + 6.0 * scale,
                w - pad_x,
                cy + 6.0 * scale,
                0.9 * scale,
                CANVAS_DIVIDER,
            ));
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
                layers.push(line_layer(
                    pad_x,
                    cy + 2.0 * scale,
                    w - pad_x,
                    cy + 2.0 * scale,
                    1.0 * scale,
                    WORD_BLUE_SOFT,
                ));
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
                    layers.push(rect_layer(
                        pad_x,
                        cy,
                        body_w,
                        row_h,
                        Some(bg),
                        Some(CANVAS_DIVIDER),
                        0.7 * scale,
                        0.0,
                    ));
                    for ci in 0..cols {
                        let cx = pad_x + ci as f64 * col_w;
                        if ci > 0 {
                            layers.push(line_layer(
                                cx,
                                cy,
                                cx,
                                cy + row_h,
                                0.6 * scale,
                                CANVAS_DIVIDER,
                            ));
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

        if trimmed.starts_with("```") {
            let lines: Vec<&str> = trimmed.lines().collect();
            let body_end = if lines.len() > 1
                && lines
                    .last()
                    .is_some_and(|line| line.trim().chars().all(|ch| ch == '`'))
            {
                lines.len() - 1
            } else {
                lines.len()
            };
            let body: Vec<&str> = lines
                .iter()
                .enumerate()
                .filter(|(idx, _)| *idx > 0 && *idx < body_end)
                .map(|(_, line)| *line)
                .collect();
            let fs = 10.5 * scale;
            let line_h = fs * 1.42;
            let box_h = body.len().max(1) as f64 * line_h + 12.0 * scale;
            if cy + box_h > bottom_y {
                cy += 8.0 * scale;
                continue;
            }
            layers.push(rect_layer(
                pad_x,
                cy,
                body_w,
                box_h,
                Some(CANVAS_HEADER_BG),
                Some(CANVAS_DIVIDER),
                0.7 * scale,
                4.0 * scale,
            ));
            let mut code_y = cy + 6.0 * scale;
            for line in body {
                let mut layer = text_layer(
                    line,
                    pad_x + 8.0 * scale,
                    code_y,
                    fs,
                    "regular",
                    CANVAS_INK,
                    "left",
                    Some(body_w - 16.0 * scale),
                );
                layer["fontFamily"] = json!("Menlo, SF Mono, Consolas, monospace");
                layers.push(layer);
                code_y += line_h;
            }
            cy += box_h + 10.0 * scale;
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
            layers.push(rect_layer(
                pad_x,
                cy,
                body_w,
                box_h,
                Some(CANVAS_HEADER_BG),
                None,
                0.0,
                4.0 * scale,
            ));
            layers.push(rect_layer(
                pad_x,
                cy,
                3.5 * scale,
                box_h,
                Some(WORD_BLUE),
                None,
                0.0,
                2.0 * scale,
            ));
            let mut qy = cy + 6.0 * scale;
            for ln in lines {
                if qy + 16.0 * scale > bottom_y {
                    break;
                }
                layers.push(text_layer(
                    &ln,
                    pad_x + 12.0 * scale,
                    qy,
                    11.5 * scale,
                    "regular",
                    CANVAS_MUTED,
                    "left",
                    Some(body_w - 20.0 * scale),
                ));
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
            layers.push(text_layer(
                &ln,
                pad_x,
                cy,
                fs,
                "regular",
                CANVAS_INK,
                "left",
                Some(body_w),
            ));
            cy += fs * 1.5;
        }
        cy += 8.0 * scale;
    }

    layers.push(line_layer(
        pad_x,
        bottom_y + 6.0 * scale,
        w - pad_x,
        bottom_y + 6.0 * scale,
        0.7 * scale,
        CANVAS_DIVIDER,
    ));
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

fn split_page_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current = Vec::new();
    let mut in_fence = false;
    for line in markdown.lines() {
        let is_fence = line.trim_start().starts_with("```");
        if line.trim().is_empty() && !in_fence {
            if !current.is_empty() {
                blocks.push(current.join("\n"));
                current.clear();
            }
            continue;
        }
        current.push(line.to_string());
        if is_fence {
            in_fence = !in_fence;
        }
    }
    if !current.is_empty() {
        blocks.push(current.join("\n"));
    }
    blocks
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

pub(crate) fn count_words(text: &str) -> usize {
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
                if matches!(
                    next,
                    '\\' | '+'
                        | '-'
                        | '.'
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | '*'
                        | '_'
                        | '#'
                        | '|'
                        | '!'
                        | '{'
                        | '}'
                        | '>'
                        | '~'
                ) {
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
                let label = if alt.is_empty() {
                    "[图片]".to_string()
                } else {
                    format!("[图片: {alt}]")
                };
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
