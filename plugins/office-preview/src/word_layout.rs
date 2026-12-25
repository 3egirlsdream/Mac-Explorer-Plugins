use crate::canvas_theme::{char_visual_width, visual_width};
use crate::word_engine::{
    render_code_fence, CachedWordDocument, PageDensity, ParsedWordDocument, StyledTextFragment,
    TocItem, WordBlockKind, WordPage,
};

#[derive(Debug, Clone)]
struct LayoutLine {
    markdown: String,
    weight: f64,
}

#[derive(Debug, Clone)]
enum PreparedBlock {
    Text {
        lines: Vec<LayoutLine>,
        omitted: usize,
        heading: Option<usize>,
        heading_title: Option<String>,
        hard_break_before: bool,
    },
    Code {
        lines: Vec<LayoutLine>,
        omitted: usize,
        hard_break_before: bool,
    },
    Table {
        header: String,
        separator: String,
        header_weight: f64,
        rows: Vec<LayoutLine>,
        omitted: usize,
        hard_break_before: bool,
    },
    Box {
        markdown: String,
        weight: f64,
        omitted: usize,
        hard_break_before: bool,
    },
}

impl PreparedBlock {
    fn hard_break_before(&self) -> bool {
        match self {
            Self::Text {
                hard_break_before, ..
            }
            | Self::Code {
                hard_break_before, ..
            }
            | Self::Table {
                hard_break_before, ..
            }
            | Self::Box {
                hard_break_before, ..
            } => *hard_break_before,
        }
    }

    fn heading_level(&self) -> Option<usize> {
        match self {
            Self::Text { heading, .. } => *heading,
            _ => None,
        }
    }

    fn leading_weight(&self) -> f64 {
        match self {
            Self::Text { lines, .. } => lines.first().map(|line| line.weight).unwrap_or(0.0),
            Self::Code { lines, .. } => lines.first().map(|line| line.weight).unwrap_or(1.1),
            Self::Table {
                header_weight,
                rows,
                ..
            } => *header_weight + rows.first().map(|row| row.weight).unwrap_or(0.0),
            Self::Box { weight, .. } => *weight,
        }
    }
}

struct PageBuilder {
    blocks: Vec<String>,
    weight: f64,
    omitted: usize,
    hard_break_before: bool,
}

impl PageBuilder {
    fn new() -> Self {
        Self {
            blocks: Vec::new(),
            weight: 0.0,
            omitted: 0,
            hard_break_before: false,
        }
    }

    fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    fn push(&mut self, markdown: String, weight: f64, omitted: usize) {
        if markdown.trim().is_empty() {
            return;
        }
        self.blocks.push(markdown);
        self.weight += weight;
        self.omitted += omitted;
    }

    fn flush(&mut self, pages: &mut Vec<WordPage>) {
        if self.blocks.is_empty() {
            return;
        }
        let markdown = self.blocks.join("\n\n");
        let index = pages.len();
        pages.push(WordPage {
            index,
            word_count: crate::word_engine::count_words(&markdown),
            markdown,
            has_hard_break_before: self.hard_break_before,
            omitted_images: self.omitted,
        });
        *self = Self::new();
    }
}

pub fn paginate_cached_with_layout(
    cached: &CachedWordDocument,
    density: PageDensity,
) -> ParsedWordDocument {
    let prepared = prepare_blocks(cached, density);
    let budget = density.line_budget();
    let mut pages = Vec::new();
    let mut page = PageBuilder::new();
    let mut toc = Vec::new();
    let mut next_hard_break = false;

    for (block_index, block) in prepared.iter().enumerate() {
        let hard_break = block.hard_break_before();
        if hard_break && !page.is_empty() {
            page.flush(&mut pages);
            next_hard_break = true;
        } else if hard_break && page.is_empty() && !pages.is_empty() {
            next_hard_break = true;
        }
        if next_hard_break {
            page.hard_break_before = true;
            next_hard_break = false;
        }

        if let Some(level) = block.heading_level() {
            let title = match block {
                PreparedBlock::Text { heading_title, .. } => {
                    heading_title.clone().unwrap_or_default()
                }
                _ => String::new(),
            };
            if !page.is_empty() {
                let next = prepared
                    .get(block_index + 1)
                    .map(PreparedBlock::leading_weight)
                    .unwrap_or(0.0);
                if page.weight + block.leading_weight() + next > budget {
                    page.flush(&mut pages);
                    if next_hard_break {
                        page.hard_break_before = true;
                        next_hard_break = false;
                    }
                }
            }
            if level <= 3 && toc.len() < 160 {
                toc.push(TocItem {
                    id: format!("toc:{}:{}", pages.len(), toc.len()),
                    level,
                    title: crate::canvas_theme::truncate_to_width(&title, 120.0),
                    page_index: pages.len(),
                });
            }
        }

        match block {
            PreparedBlock::Text { lines, omitted, .. } => {
                append_text_lines(&mut page, &mut pages, lines, *omitted, budget);
            }
            PreparedBlock::Code { lines, omitted, .. } => {
                append_code_lines(&mut page, &mut pages, lines, *omitted, budget);
            }
            PreparedBlock::Table {
                header,
                separator,
                header_weight,
                rows,
                omitted,
                ..
            } => {
                append_table(
                    &mut page,
                    &mut pages,
                    header,
                    separator,
                    *header_weight,
                    rows,
                    *omitted,
                    budget,
                );
            }
            PreparedBlock::Box {
                markdown,
                weight,
                omitted,
                ..
            } => {
                if !page.is_empty() && page.weight + *weight > budget {
                    page.flush(&mut pages);
                }
                page.push(markdown.clone(), *weight, *omitted);
            }
        }
    }

    page.flush(&mut pages);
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
        title: cached.title.clone(),
        format_badge: cached.format_badge.clone(),
        density: density.as_str().to_string(),
        pages,
        toc,
        total_words: cached
            .blocks
            .iter()
            .map(|block| crate::word_engine::count_words(&block.markdown))
            .sum(),
        total_tables: cached.total_tables,
        total_images: cached.total_images,
        warnings: Vec::new(),
        compat_mode: cached.compat_mode,
    }
}

fn append_text_lines(
    page: &mut PageBuilder,
    pages: &mut Vec<WordPage>,
    lines: &[LayoutLine],
    omitted: usize,
    budget: f64,
) {
    let mut chunk: Vec<&str> = Vec::new();
    let mut chunk_weight = 0.0;
    let mut omitted_remaining = omitted;
    for line in lines {
        let would_overflow = (!page.is_empty() || !chunk.is_empty())
            && page.weight + chunk_weight + line.weight > budget;
        if would_overflow {
            if !chunk.is_empty() {
                page.push(chunk.join("  \n"), chunk_weight, omitted_remaining);
                omitted_remaining = 0;
                chunk.clear();
                chunk_weight = 0.0;
            }
            page.flush(pages);
        }
        chunk.push(line.markdown.as_str());
        chunk_weight += line.weight;
    }
    if !chunk.is_empty() {
        page.push(chunk.join("  \n"), chunk_weight, omitted_remaining);
    }
}

fn append_code_lines(
    page: &mut PageBuilder,
    pages: &mut Vec<WordPage>,
    lines: &[LayoutLine],
    omitted: usize,
    budget: f64,
) {
    let mut segment: Vec<String> = Vec::new();
    let mut segment_weight = 0.0;
    let mut omitted_remaining = omitted;
    for line in lines {
        let would_overflow = (!page.is_empty() || !segment.is_empty())
            && page.weight + segment_weight + line.weight > budget;
        if would_overflow {
            if !segment.is_empty() {
                let markdown = render_code_fence(&segment);
                page.push(markdown, segment_weight, omitted_remaining);
                omitted_remaining = 0;
                segment.clear();
                segment_weight = 0.0;
            }
            page.flush(pages);
        }
        segment.push(line.markdown.clone());
        segment_weight += line.weight;
    }
    if !segment.is_empty() {
        let markdown = render_code_fence(&segment);
        page.push(markdown, segment_weight, omitted_remaining);
    }
}

#[allow(clippy::too_many_arguments)]
fn append_table(
    page: &mut PageBuilder,
    pages: &mut Vec<WordPage>,
    header: &str,
    separator: &str,
    header_weight: f64,
    rows: &[LayoutLine],
    omitted: usize,
    budget: f64,
) {
    if rows.is_empty() {
        if !page.is_empty() && page.weight + header_weight > budget {
            page.flush(pages);
        }
        page.push(format!("{header}\n{separator}"), header_weight, omitted);
        return;
    }

    let mut segment_rows: Vec<&str> = Vec::new();
    let mut segment_weight = 0.0;
    let mut omitted_remaining = omitted;
    for row in rows {
        let total_weight = header_weight + segment_weight + row.weight;
        let would_overflow =
            (!page.is_empty() || !segment_rows.is_empty()) && page.weight + total_weight > budget;
        if would_overflow {
            if !segment_rows.is_empty() {
                let mut markdown = format!("{header}\n{separator}");
                for line in &segment_rows {
                    markdown.push('\n');
                    markdown.push_str(line);
                }
                page.push(markdown, header_weight + segment_weight, omitted_remaining);
                omitted_remaining = 0;
                segment_rows.clear();
                segment_weight = 0.0;
            }
            page.flush(pages);
        }
        segment_rows.push(row.markdown.as_str());
        segment_weight += row.weight;
    }
    if !segment_rows.is_empty() {
        let mut markdown = format!("{header}\n{separator}");
        for line in segment_rows {
            markdown.push('\n');
            markdown.push_str(line);
        }
        page.push(markdown, header_weight + segment_weight, omitted_remaining);
    }
}

fn prepare_blocks(cached: &CachedWordDocument, density: PageDensity) -> Vec<PreparedBlock> {
    cached
        .blocks
        .iter()
        .filter_map(|block| match block.kind {
            WordBlockKind::Code => Some(prepare_code_block(block, density)),
            WordBlockKind::Table => block
                .table
                .as_ref()
                .map(|table| prepare_table_block(block, table, density)),
            WordBlockKind::Image => Some(prepare_image_block(block, density)),
            WordBlockKind::Text | WordBlockKind::Note => Some(prepare_text_block(block, density)),
        })
        .collect()
}

fn prepare_text_block(
    block: &crate::word_engine::SemanticWordBlock,
    density: PageDensity,
) -> PreparedBlock {
    let mut lines = if block.fragments.is_empty() {
        let estimated = crate::canvas_theme::estimate_wrapped_lines(
            &block.markdown,
            density.line_width_chars(),
        ) as f64;
        vec![LayoutLine {
            markdown: block.markdown.clone(),
            weight: estimated.max(1.0) * block.font_scale.max(0.75),
        }]
    } else {
        layout_fragments(
            &block.fragments,
            &block.prefix,
            &block.continuation_prefix,
            density.line_width_chars(),
        )
    };
    if let Some(last) = lines.last_mut() {
        last.weight += block.paragraph_spacing.max(0.0) * density.spacing_factor();
    }
    PreparedBlock::Text {
        lines,
        omitted: block.omitted_images,
        heading: block.heading_level,
        heading_title: block.heading_title.clone(),
        hard_break_before: block.hard_break_before,
    }
}

fn prepare_code_block(
    block: &crate::word_engine::SemanticWordBlock,
    density: PageDensity,
) -> PreparedBlock {
    let scale = block.font_scale.clamp(0.75, 2.5);
    let capacity = (density.line_width_chars() * 0.9).max(16.0);
    let lines = block
        .code_lines
        .iter()
        .map(|line| {
            let width = line
                .chars()
                .map(|ch| {
                    if ch == '\t' {
                        4.0 * 0.62
                    } else if ch.is_ascii() {
                        0.62
                    } else {
                        1.0
                    }
                })
                .sum::<f64>()
                * scale;
            let wraps = if width <= 0.1 {
                1.0
            } else {
                (width / capacity).ceil().max(1.0)
            };
            LayoutLine {
                markdown: line.clone(),
                weight: wraps * 1.15 * scale,
            }
        })
        .collect();
    PreparedBlock::Code {
        lines,
        omitted: block.omitted_images,
        hard_break_before: block.hard_break_before,
    }
}

fn prepare_image_block(
    block: &crate::word_engine::SemanticWordBlock,
    density: PageDensity,
) -> PreparedBlock {
    let max_width = density.line_width_chars() * 6.0;
    let max_height = density.line_budget() * 16.5;
    let width = if block.image_width_pt > 0.0 {
        block.image_width_pt
    } else {
        320.0
    };
    let height = if block.image_height_pt > 0.0 {
        block.image_height_pt
    } else {
        240.0
    };
    let scale = (max_width / width)
        .min(max_height / height)
        .min(1.0)
        .max(0.05);
    PreparedBlock::Box {
        markdown: block.markdown.clone(),
        weight: ((height * scale) / 16.5).max(1.0) + 0.35,
        omitted: block.omitted_images,
        hard_break_before: block.hard_break_before,
    }
}

fn layout_fragments(
    fragments: &[StyledTextFragment],
    prefix: &str,
    continuation_prefix: &str,
    line_width: f64,
) -> Vec<LayoutLine> {
    #[derive(Clone)]
    struct StyledChar {
        ch: char,
        open: usize,
        width: f64,
        scale: f64,
    }

    let mut open_markers: Vec<String> = Vec::new();
    let mut close_markers: Vec<String> = Vec::new();
    let mut marker_index: Vec<(String, String)> = Vec::new();
    let mut chars: Vec<StyledChar> = Vec::new();
    for fragment in fragments {
        let scale = fragment.font_scale.clamp(0.75, 2.5);
        let key = (fragment.open.clone(), fragment.close.clone());
        let index = marker_index
            .iter()
            .position(|existing| existing == &key)
            .unwrap_or_else(|| {
                let idx = marker_index.len();
                marker_index.push(key.clone());
                open_markers.push(key.0);
                close_markers.push(key.1);
                idx
            });
        for ch in fragment.text.chars() {
            chars.push(StyledChar {
                ch,
                open: index,
                width: char_visual_width(ch) * scale,
                scale,
            });
        }
    }

    let mut visual_lines: Vec<Vec<StyledChar>> = Vec::new();
    let mut current: Vec<StyledChar> = Vec::new();
    let mut width = 0.0;
    let mut i = 0usize;
    while i < chars.len() {
        let item = chars[i].clone();
        if item.ch == '\r' {
            i += 1;
            continue;
        }
        if item.ch == '\n' {
            visual_lines.push(std::mem::take(&mut current));
            width = 0.0;
            i += 1;
            continue;
        }
        if !current.is_empty() && width + item.width > line_width {
            let split_at = current
                .iter()
                .rposition(|existing| existing.ch.is_whitespace())
                .filter(|index| *index > 0)
                .map(|index| index + 1)
                .unwrap_or(current.len());
            let remainder = current.split_off(split_at);
            visual_lines.push(current);
            current = remainder;
            width = current.iter().map(|styled| styled.width).sum();
        }
        width += item.width;
        current.push(item);
        i += 1;
    }
    visual_lines.push(current);

    let mut result = Vec::new();
    for (line_idx, line) in visual_lines.into_iter().enumerate() {
        let mut line_prefix = if line_idx == 0 {
            prefix
        } else {
            continuation_prefix
        };
        let mut content = String::new();
        let mut active_marker: Option<usize> = None;
        let mut max_scale = 1.0f64;
        for item in &line {
            if item.ch == '\n' {
                continue;
            }
            if active_marker != Some(item.open) {
                if let Some(previous) = active_marker {
                    content.push_str(&close_markers[previous]);
                }
                if !open_markers[item.open].is_empty() {
                    content.push_str(&open_markers[item.open]);
                }
                active_marker = Some(item.open);
            }
            content.push(item.ch);
            max_scale = max_scale.max(item.scale);
        }
        if let Some(previous) = active_marker {
            content.push_str(&close_markers[previous]);
        }
        if line_idx > 0 && content.trim().is_empty() {
            line_prefix = "";
        }
        let markdown = if content.is_empty() {
            line_prefix.to_string()
        } else {
            format!("{line_prefix}{content}")
        };
        result.push(LayoutLine {
            markdown,
            weight: max_scale * 1.45,
        });
    }
    if result.is_empty() {
        result.push(LayoutLine {
            markdown: String::new(),
            weight: 1.0,
        });
    }
    result
}

fn prepare_table_block(
    block: &crate::word_engine::SemanticWordBlock,
    table: &crate::word_engine::SemanticTableData,
    density: PageDensity,
) -> PreparedBlock {
    let col_count = table
        .rows
        .iter()
        .map(|row| {
            row.start_columns
                .iter()
                .zip(row.cells.iter())
                .map(|(start, cell)| start + cell.col_span.max(1) as usize)
                .max()
                .unwrap_or(row.cells.len())
        })
        .max()
        .unwrap_or(1)
        .max(1);
    let mut widths = if table.column_widths.len() == col_count {
        table
            .column_widths
            .iter()
            .map(|w| *w as f64)
            .collect::<Vec<_>>()
    } else {
        vec![1.0; col_count]
    };
    let total_width: f64 = widths.iter().sum::<f64>().max(1.0);
    for width in &mut widths {
        *width /= total_width;
    }

    let row_markdown = |row: &crate::word_engine::SemanticTableRow| {
        let mut slots = vec![String::new(); col_count];
        for (cell_idx, cell) in row.cells.iter().enumerate() {
            let column = row.start_columns.get(cell_idx).copied().unwrap_or(cell_idx);
            if column < col_count {
                slots[column] = cell.markdown.clone();
            }
        }
        format!("| {} |", slots.join(" | "))
    };
    let separator = format!("| {} |", vec!["---"; col_count].join(" | "));

    let Some(first) = table.rows.first() else {
        return PreparedBlock::Table {
            header: String::new(),
            separator,
            header_weight: 0.0,
            rows: Vec::new(),
            omitted: 0,
            hard_break_before: block.hard_break_before,
        };
    };
    let header = row_markdown(first);
    let header_weight = measure_table_row(first, &widths, density);
    let rows = table
        .rows
        .iter()
        .skip(1)
        .map(|row| LayoutLine {
            markdown: row_markdown(row),
            weight: measure_table_row(row, &widths, density),
        })
        .collect();
    PreparedBlock::Table {
        header,
        separator,
        header_weight,
        rows,
        omitted: block.omitted_images,
        hard_break_before: block.hard_break_before,
    }
}

fn measure_table_row(
    row: &crate::word_engine::SemanticTableRow,
    column_widths: &[f64],
    density: PageDensity,
) -> f64 {
    if let Some(twips) = row.height_twips.filter(|height| *height > 0) {
        return (twips as f64 / 319.0).max(1.0);
    }
    let mut tallest = 1.0f64;
    for (cell_idx, cell) in row.cells.iter().enumerate() {
        let column = row.start_columns.get(cell_idx).copied().unwrap_or(cell_idx);
        let span = cell.col_span.max(1) as usize;
        let fraction: f64 = column_widths
            .iter()
            .skip(column)
            .take(span)
            .sum::<f64>()
            .max(1.0 / column_widths.len().max(1) as f64);
        let capacity = (density.line_width_chars() * fraction).max(4.0);
        let scale = cell.font_scale.clamp(0.75, 2.5);
        let wrapped_lines = cell
            .plain
            .split('\n')
            .map(|line| {
                let width = visual_width(line) * scale;
                if width <= 0.1 {
                    1usize
                } else {
                    (width / capacity).ceil().max(1.0) as usize
                }
            })
            .sum::<usize>()
            .max(1);
        tallest = tallest.max(wrapped_lines as f64 * scale * 1.05 + 0.25);
    }
    tallest
}
