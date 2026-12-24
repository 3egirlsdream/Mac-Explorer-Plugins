use undoc::model::{Block, Document, HeadingLevel, ListType};

/// Converts any document supported by `undoc` (`.doc`, fallback `.docx`, `.xlsx`, `.xls`, `.pptx`, `.ppt`)
/// into clean GFM Markdown blocks so the plugin can always degrade gracefully.
pub fn parse_to_markdown_blocks(bytes: &[u8], ext: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let doc = parse_document(bytes, ext)?;
    let mut blocks = Vec::new();
    let mut warnings = Vec::new();

    if doc.sections.is_empty() {
        warnings.push("未提取到正文内容。".to_string());
    }

    for (sec_idx, section) in doc.sections.iter().enumerate() {
        if sec_idx > 0 && doc.sections.len() > 1 {
            blocks.push("\u{000C}PAGE_BREAK".to_string());
        }
        if let Some(title) = section.name.as_deref().filter(|s| !s.trim().is_empty()) {
            if doc.sections.len() > 1 {
                blocks.push(format!("## {}", title.trim()));
            }
        }
        for block in &section.content {
            if let Some(md) = block_to_markdown(block) {
                if !md.trim().is_empty() {
                    blocks.push(md);
                }
            }
        }
    }

    Ok((blocks, warnings))
}

pub fn parse_document(bytes: &[u8], ext: &str) -> Result<Document, String> {
    match ext {
        "docx" => undoc::docx::DocxParser::from_bytes(bytes.to_vec())
            .and_then(|mut p| p.parse())
            .map_err(|e| format!("DOCX 兼容解析失败：{e}")),
        "doc" => undoc::doc::DocParser::from_bytes(bytes.to_vec())
            .and_then(|mut p| p.parse())
            .map_err(|e| format!("DOC 兼容解析失败：{e}")),
        "xlsx" | "xlsm" => undoc::xlsx::XlsxParser::from_bytes(bytes.to_vec())
            .and_then(|mut p| p.parse())
            .map_err(|e| format!("XLSX 兼容解析失败：{e}")),
        "xls" => undoc::xls::XlsParser::from_bytes(bytes.to_vec())
            .and_then(|mut p| p.parse())
            .map_err(|e| format!("XLS 兼容解析失败：{e}")),
        "pptx" => undoc::pptx::PptxParser::from_bytes(bytes.to_vec())
            .and_then(|mut p| p.parse())
            .map_err(|e| format!("PPTX 解析失败：{e}")),
        "ppt" => undoc::ppt::PptParser::from_bytes(bytes.to_vec())
            .and_then(|mut p| p.parse())
            .map_err(|e| format!("PPT 解析失败：{e}")),
        _ => Err(format!("不支持的文档格式：.{ext}")),
    }
}

pub fn block_to_markdown(block: &Block) -> Option<String> {
    match block {
        Block::Paragraph(p) => {
            let text = p.plain_text();
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            if p.heading != HeadingLevel::None {
                let hashes = "#".repeat(heading_depth(p.heading));
                return Some(format!("{hashes} {trimmed}"));
            }
            if let Some(list) = &p.list_info {
                if list.list_type != ListType::None {
                    let indent = "  ".repeat(list.level.min(6) as usize);
                    let marker = match list.list_type {
                        ListType::Numbered => format!("{}.", list.number.unwrap_or(1)),
                        ListType::Bullet | ListType::None => "-".to_string(),
                    };
                    return Some(format!("{indent}{marker} {trimmed}"));
                }
            }
            if p.code_block {
                return Some(format!("```\n{trimmed}\n```"));
            }
            Some(runs_to_markdown(&p.runs))
        }
        Block::Table(t) => {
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
                            c.plain_text()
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
            Some(out)
        }
        Block::PageBreak | Block::SectionBreak => Some("\u{000C}PAGE_BREAK".to_string()),
        _ => None,
    }
}

pub fn heading_depth(level: HeadingLevel) -> usize {
    match level {
        HeadingLevel::None => 0,
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn runs_to_markdown(runs: &[undoc::model::TextRun]) -> String {
    let mut out = String::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        let s = &run.text;
        let trimmed = s.trim();
        if trimmed.is_empty() {
            out.push_str(s);
            continue;
        }
        let leading_ws: String = s.chars().take_while(|c| c.is_whitespace()).collect();
        let trailing_ws: String = s.chars().rev().take_while(|c| c.is_whitespace()).collect::<Vec<_>>().into_iter().rev().collect();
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
        out.push_str(&leading_ws);
        out.push_str(&piece);
        out.push_str(&trailing_ws);
    }
    out
}
