use calamine::{open_workbook_auto_from_rs, Data, Range, Reader, Sheet, SheetType, SheetVisible};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

use crate::canvas_theme::{
    self, line_layer, rect_layer, render_canvas_to_file, text_layer, truncate_to_width,
    CANVAS_DIVIDER, CANVAS_HEADER_BG, CANVAS_INK, CANVAS_MUTED, CANVAS_SUBTLE, CANVAS_ZEBRA_BG,
    EXCEL_GREEN, EXCEL_GREEN_SOFT, PAPER_BG,
};
use crate::router::{file_extension, file_name_of};

pub const DEFAULT_ROW_PAGE_SIZE: usize = 100;
pub const DEFAULT_COL_WINDOW_SIZE: usize = 8;
pub const EXCEL_TABLE_ROWS_PER_PAGE: usize = 100;
pub const EXCEL_TABLE_COLS_PER_PAGE: usize = 26;
pub const EXCEL_COMPACT_ROWS_PER_PAGE: usize = 30;
pub const MAX_PARSED_ROWS_PER_SHEET: usize = 5000;
pub const MAX_PARSED_COLS_PER_SHEET: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetMeta {
    pub index: usize,
    pub name: String,
    pub visible: bool,
    pub is_chart: bool,
    pub total_rows: usize,
    pub total_cols: usize,
    pub truncated: bool,
    pub merge_count: usize,
    pub formula_count: usize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MergedRange {
    pub r1: usize,
    pub c1: usize,
    pub r2: usize,
    pub c2: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedSheet {
    pub meta: SheetMeta,
    /// Matrix of formatted display strings (row-major).
    pub rows: Vec<Vec<String>>,
    /// Numeric sort keys / alignment flags: `"n"` number, `"b"` bool, `"e"` error, `"d"` date, `"s"` text.
    pub cell_kinds: Vec<Vec<char>>,
    /// Non-empty formulas keyed by `"r,c"`.
    pub formulas: BTreeMap<String, String>,
    pub merges: Vec<MergedRange>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedWorkbook {
    pub title: String,
    pub format_badge: String,
    pub sheets: Vec<ParsedSheet>,
    pub warnings: Vec<String>,
    pub compat_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetWindow {
    pub columns: Vec<Value>,
    pub rows: Vec<Value>,
    pub col_start: usize,
    pub col_end: usize,
    pub total_cols: usize,
    pub row_start: usize,
    pub row_end: usize,
    pub filtered_rows: usize,
    pub total_rows: usize,
    pub row_page: usize,
    pub row_page_count: usize,
    pub col_page: usize,
    pub col_page_count: usize,
    pub col_range_label: String,
    pub row_range_label: String,
    pub formula_hint: String,
}

pub fn parse_workbook(bytes: &[u8], file_name: &str) -> Result<ParsedWorkbook, String> {
    let ext = file_extension(file_name);
    let badge = if ext.is_empty() {
        "XLSX".to_string()
    } else {
        ext.to_ascii_uppercase()
    };
    let merges_by_sheet = if matches!(ext.as_str(), "xlsx" | "xlsm") {
        extract_xlsx_merged_regions(bytes)
    } else {
        HashMap::new()
    };

    match parse_with_calamine(bytes, file_name, &badge, &merges_by_sheet) {
        Ok(wb) if !wb.sheets.is_empty() => Ok(wb),
        Ok(_) => Err("工作簿不包含任何工作表。".to_string()),
        Err(cal_err) => {
            // Fall back to `undoc` for quirky legacy spreadsheets if possible.
            match parse_with_undoc_fallback(bytes, &ext, file_name, &badge) {
                Ok(mut wb) => {
                    wb.warnings.push(format!("已自动启用兼容模式解析（原引擎提示：{cal_err}）"));
                    Ok(wb)
                }
                Err(_) => Err(format!("无法读取电子表格：{cal_err}")),
            }
        }
    }
}

fn parse_with_calamine(
    bytes: &[u8],
    file_name: &str,
    badge: &str,
    merges_by_sheet: &HashMap<String, Vec<MergedRange>>,
) -> Result<ParsedWorkbook, String> {
    let cursor = Cursor::new(bytes);
    let mut wb = open_workbook_auto_from_rs(cursor).map_err(|e| e.to_string())?;
    let meta_list: Vec<Sheet> = wb.sheets_metadata().to_vec();
    let mut sheets = Vec::with_capacity(meta_list.len());
    let mut warnings = Vec::new();

    for (idx, sm) in meta_list.iter().enumerate() {
        let is_chart = matches!(sm.typ, SheetType::ChartSheet);
        let visible = matches!(sm.visible, SheetVisible::Visible);
        let merges = merges_by_sheet.get(&sm.name).cloned().unwrap_or_default();

        if is_chart {
            sheets.push(ParsedSheet {
                meta: SheetMeta {
                    index: idx,
                    name: sm.name.clone(),
                    visible,
                    is_chart: true,
                    total_rows: 0,
                    total_cols: 0,
                    truncated: false,
                    merge_count: 0,
                    formula_count: 0,
                },
                rows: Vec::new(),
                cell_kinds: Vec::new(),
                formulas: BTreeMap::new(),
                merges: Vec::new(),
            });
            continue;
        }

        let range = match wb.worksheet_range(&sm.name) {
            Ok(r) => r,
            Err(e) => {
                warnings.push(format!("工作表「{}」读取失败：{e}", sm.name));
                Range::empty()
            }
        };

        let (raw_rows, raw_cols) = range.get_size();
        let row_cap = raw_rows.min(MAX_PARSED_ROWS_PER_SHEET);
        let col_cap = raw_cols.min(MAX_PARSED_COLS_PER_SHEET);
        let truncated = raw_rows > MAX_PARSED_ROWS_PER_SHEET || raw_cols > MAX_PARSED_COLS_PER_SHEET;
        if truncated {
            warnings.push(format!(
                "工作表「{}」体量较大（{}×{}），已预览前 {}×{}。",
                sm.name, raw_rows, raw_cols, row_cap, col_cap
            ));
        }

        let mut rows = Vec::with_capacity(row_cap);
        let mut cell_kinds = Vec::with_capacity(row_cap);
        for r in 0..row_cap {
            let mut row_vals = Vec::with_capacity(col_cap);
            let mut row_kinds = Vec::with_capacity(col_cap);
            for c in 0..col_cap {
                if let Some(cell) = range.get((r, c)) {
                    let (txt, kind) = format_cell(cell);
                    row_vals.push(txt);
                    row_kinds.push(kind);
                } else {
                    row_vals.push(String::new());
                    row_kinds.push('s');
                }
            }
            rows.push(row_vals);
            cell_kinds.push(row_kinds);
        }

        clear_covered_merge_cells(&mut rows, &mut cell_kinds, &merges);

        let mut formulas = BTreeMap::new();
        if let Ok(frange) = wb.worksheet_formula(&sm.name) {
            let (start_r, start_c) = frange.start().unwrap_or((0, 0));
            let (fr_rows, fr_cols) = frange.get_size();
            for r in 0..fr_rows.min(row_cap) {
                for c in 0..fr_cols.min(col_cap) {
                    if let Some(f) = frange.get((r, c)) {
                        let s = f.trim();
                        if !s.is_empty() && formulas.len() < 512 {
                            let abs_r = start_r as usize + r;
                            let abs_c = start_c as usize + c;
                            formulas.insert(format!("{abs_r},{abs_c}"), format!("={s}"));
                        }
                    }
                }
            }
        }

        let total_rows = trim_trailing_empty_rows(&mut rows, &mut cell_kinds, raw_rows);
        let total_cols = trim_trailing_empty_cols(&mut rows, &mut cell_kinds, raw_cols);

        sheets.push(ParsedSheet {
            meta: SheetMeta {
                index: idx,
                name: sm.name.clone(),
                visible,
                is_chart: false,
                total_rows,
                total_cols,
                truncated,
                merge_count: merges.len(),
                formula_count: formulas.len(),
            },
            rows,
            cell_kinds,
            formulas,
            merges,
        });
    }

    Ok(ParsedWorkbook {
        title: file_name_of(file_name),
        format_badge: badge.to_string(),
        sheets,
        warnings,
        compat_mode: false,
    })
}

pub(crate) fn clear_covered_merge_cells(
    rows: &mut [Vec<String>],
    cell_kinds: &mut [Vec<char>],
    merges: &[MergedRange],
) {
    let row_cap = rows.len();
    let col_cap = rows.iter().map(Vec::len).max().unwrap_or(0);
    if row_cap == 0 || col_cap == 0 {
        return;
    }
    for merge in merges {
        let r_start = merge.r1.min(row_cap - 1);
        let r_end = merge.r2.min(row_cap - 1);
        let c_start = merge.c1.min(col_cap - 1);
        let c_end = merge.c2.min(col_cap - 1);
        for r in r_start..=r_end {
            for c in c_start..=c_end {
                if r == merge.r1 && c == merge.c1 {
                    continue;
                }
                if let Some(value) = rows.get_mut(r).and_then(|row| row.get_mut(c)) {
                    value.clear();
                }
                if let Some(kind) = cell_kinds.get_mut(r).and_then(|row| row.get_mut(c)) {
                    *kind = 's';
                }
            }
        }
    }
}

fn parse_with_undoc_fallback(
    bytes: &[u8],
    ext: &str,
    file_name: &str,
    badge: &str,
) -> Result<ParsedWorkbook, String> {
    let doc = crate::undoc_fallback::parse_document(bytes, ext)?;
    let mut sheets = Vec::new();
    for (idx, sec) in doc.sections.iter().enumerate() {
        let name = sec
            .name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Sheet{}", idx + 1));
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut cell_kinds: Vec<Vec<char>> = Vec::new();
        let mut max_cols = 0usize;
        for blk in &sec.content {
            if let undoc::model::Block::Table(t) = blk {
                for tr in &t.rows {
                    if rows.len() >= MAX_PARSED_ROWS_PER_SHEET {
                        break;
                    }
                    let rv: Vec<String> = tr
                        .cells
                        .iter()
                        .take(MAX_PARSED_COLS_PER_SHEET)
                        .map(|c| c.plain_text().trim().to_string())
                        .collect();
                    max_cols = max_cols.max(rv.len());
                    let rk = rv
                        .iter()
                        .map(|s| if is_numeric_string(s) { 'n' } else { 's' })
                        .collect();
                    rows.push(rv);
                    cell_kinds.push(rk);
                }
            }
        }
        for r in &mut rows {
            r.resize(max_cols, String::new());
        }
        for rk in &mut cell_kinds {
            rk.resize(max_cols, 's');
        }
        sheets.push(ParsedSheet {
            meta: SheetMeta {
                index: idx,
                name,
                visible: true,
                is_chart: false,
                total_rows: rows.len(),
                total_cols: max_cols,
                truncated: false,
                merge_count: 0,
                formula_count: 0,
            },
            rows,
            cell_kinds,
            formulas: BTreeMap::new(),
            merges: Vec::new(),
        });
    }
    if sheets.is_empty() {
        return Err("兼容模式未提取到表格数据。".to_string());
    }
    Ok(ParsedWorkbook {
        title: file_name_of(file_name),
        format_badge: badge.to_string(),
        sheets,
        warnings: Vec::new(),
        compat_mode: true,
    })
}

fn trim_trailing_empty_rows(
    rows: &mut Vec<Vec<String>>,
    kinds: &mut Vec<Vec<char>>,
    raw_rows: usize,
) -> usize {
    while let Some(last) = rows.last() {
        if last.iter().all(|c| c.is_empty()) {
            rows.pop();
            kinds.pop();
        } else {
            break;
        }
    }
    if rows.is_empty() {
        0
    } else if raw_rows > MAX_PARSED_ROWS_PER_SHEET {
        raw_rows
    } else {
        rows.len()
    }
}

fn trim_trailing_empty_cols(
    rows: &mut [Vec<String>],
    kinds: &mut [Vec<char>],
    raw_cols: usize,
) -> usize {
    let mut max_used = 0usize;
    for r in rows.iter() {
        for (c, val) in r.iter().enumerate() {
            if !val.is_empty() {
                max_used = max_used.max(c + 1);
            }
        }
    }
    let keep = max_used.max(if rows.is_empty() { 0 } else { 1 });
    for r in rows.iter_mut() {
        r.truncate(keep);
    }
    for k in kinds.iter_mut() {
        k.truncate(keep);
    }
    if raw_cols > MAX_PARSED_COLS_PER_SHEET {
        raw_cols
    } else {
        keep
    }
}

pub fn format_cell(cell: &Data) -> (String, char) {
    match cell {
        Data::Empty => (String::new(), 's'),
        Data::String(s) => (s.trim().to_string(), 's'),
        Data::Int(i) => (format_int_with_commas(*i), 'n'),
        Data::Float(f) => (format_float_clean(*f), 'n'),
        Data::Bool(b) => (if *b { "TRUE".to_string() } else { "FALSE".to_string() }, 'b'),
        Data::DateTime(dt) => {
            if let Some(naive) = dt.as_datetime() {
                let raw = naive.to_string();
                let s = if let Some(date_only) = raw.strip_suffix(" 00:00:00") {
                    date_only.to_string()
                } else {
                    raw.chars().take(16).collect()
                };
                (s, 'd')
            } else {
                (format_float_clean(dt.as_f64()), 'd')
            }
        }
        Data::DateTimeIso(s) | Data::DurationIso(s) => (s.clone(), 'd'),
        Data::Error(e) => (format!("{e:?}"), 'e'),
    }
}

pub fn format_int_with_commas(v: i64) -> String {
    let neg = v < 0;
    let s = v.unsigned_abs().to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3 + 1);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if neg {
        format!("-{out}")
    } else {
        out
    }
}

pub fn format_float_clean(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let rounded = (v * 1e9).round() / 1e9;
    if (rounded - rounded.round()).abs() < 1e-9 && rounded.abs() < 9e15 {
        return format_int_with_commas(rounded.round() as i64);
    }
    let formatted = format!("{rounded:.4}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if let Some((int_part, frac)) = trimmed.split_once('.') {
        if let Ok(iv) = int_part.parse::<i64>() {
            return format!("{}.{}", format_int_with_commas(iv), frac);
        }
    }
    trimmed.to_string()
}

fn is_numeric_string(s: &str) -> bool {
    let clean = s.replace(',', "").replace('%', "");
    !clean.is_empty() && clean.parse::<f64>().is_ok()
}

/// Converts 0-based column index to Excel column letters: `0 -> A`, `25 -> Z`, `26 -> AA`.
pub fn column_letter(mut idx: usize) -> String {
    let mut buf = Vec::new();
    loop {
        buf.push((b'A' + (idx % 26) as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    buf.into_iter().rev().collect()
}

/// Builds a windowed table payload (`columns` + `rows`) for the A2UI v2 `table` control.
pub fn build_sheet_window(
    sheet: &ParsedSheet,
    row_page: usize,
    row_page_size: usize,
    col_page: usize,
    col_window_size: usize,
    query: &str,
) -> SheetWindow {
    build_sheet_window_with_mode(
        sheet,
        row_page,
        row_page_size,
        col_page,
        col_window_size,
        query,
        false,
    )
}

/// Builds a windowed native Excel `table` payload with clean `A/B/C` column letters and
/// overflow-aware column widths (`"*"` when columns fit comfortably, fixed px when wide).
pub fn build_sheet_window_with_mode(
    sheet: &ParsedSheet,
    row_page: usize,
    row_page_size: usize,
    col_page: usize,
    col_window_size: usize,
    query: &str,
    compact: bool,
) -> SheetWindow {
    let q = query.trim().to_lowercase();
    let total_cols = sheet.rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let total_rows = sheet.rows.len();

    let matching_indices: Vec<usize> = if q.is_empty() {
        (0..total_rows).collect()
    } else {
        sheet
            .rows
            .iter()
            .enumerate()
            .filter(|(i, row)| *i == 0 || row.iter().any(|cell| cell.to_lowercase().contains(&q)))
            .map(|(i, _)| i)
            .collect()
    };

    let filtered_rows = matching_indices.len();
    let r_size = row_page_size.max(10);
    let c_size = col_window_size.max(1);
    let row_page_count = (filtered_rows.max(1) + r_size - 1) / r_size;
    let col_page_count = if total_cols == 0 {
        1
    } else {
        (total_cols + c_size - 1) / c_size
    };

    let rp = row_page.min(row_page_count.saturating_sub(1));
    let cp = col_page.min(col_page_count.saturating_sub(1));

    let col_start = cp * c_size;
    let col_end = (col_start + c_size).min(total_cols);
    let visible_cols = col_end.saturating_sub(col_start);
    let row_start = rp * r_size;
    let row_end = (row_start + r_size).min(filtered_rows);

    let fit_width = if compact { visible_cols <= 4 } else { visible_cols <= 12 };
    let data_col_width = if fit_width {
        "*"
    } else if compact {
        "96"
    } else {
        "116"
    };

    let mut columns = Vec::with_capacity(visible_cols + 1);
    columns.push(json!({
        "key": "_row",
        "title": "",
        "width": if compact { "36" } else { "44" },
        "sortable": false,
        "align": "center"
    }));
    for c in col_start..col_end {
        let letter = column_letter(c);
        let is_num_col = sheet
            .cell_kinds
            .iter()
            .skip(1)
            .take(12)
            .filter_map(|rk| rk.get(c))
            .any(|k| *k == 'n');
        let is_bool_or_err = sheet
            .cell_kinds
            .iter()
            .skip(1)
            .take(12)
            .filter_map(|rk| rk.get(c))
            .any(|k| *k == 'b' || *k == 'e');
        let align = if is_num_col {
            "right"
        } else if is_bool_or_err {
            "center"
        } else {
            "left"
        };
        columns.push(json!({
            "key": format!("c{c}"),
            "title": letter,
            "width": data_col_width,
            "sortable": true,
            "align": align
        }));
    }

    let mut rows = Vec::with_capacity(row_end.saturating_sub(row_start));
    let mut formula_hint = String::new();
    for &src_r in matching_indices.iter().skip(row_start).take(row_end.saturating_sub(row_start)) {
        let src_row = &sheet.rows[src_r];
        let mut obj = serde_json::Map::new();
        obj.insert("id".to_string(), json!(format!("r{src_r}")));
        obj.insert("_row".to_string(), json!((src_r + 1).to_string()));
        for c in col_start..col_end {
            let val = src_row.get(c).cloned().unwrap_or_default();
            if formula_hint.is_empty() {
                if let Some(f) = sheet.formulas.get(&format!("{src_r},{c}")) {
                    formula_hint = format!("{}{}: {}", column_letter(c), src_r + 1, f);
                }
            }
            obj.insert(format!("c{c}"), json!(val));
        }
        rows.push(Value::Object(obj));
    }

    let col_range_label = if total_cols == 0 {
        "空".to_string()
    } else {
        format!("{}–{}", column_letter(col_start), column_letter(col_end.saturating_sub(1)))
    };
    let row_range_label = if filtered_rows == 0 {
        "0 行".to_string()
    } else {
        format!("{}–{} / {}", row_start + 1, row_end, filtered_rows)
    };

    SheetWindow {
        columns,
        rows,
        col_start,
        col_end,
        total_cols,
        row_start,
        row_end,
        filtered_rows,
        total_rows,
        row_page: rp,
        row_page_count,
        col_page: cp,
        col_page_count,
        col_range_label,
        row_range_label,
        formula_hint,
    }
}

/// Rows shown per rendered traditional Excel grid page.
pub const EXCEL_GRID_ROWS_PER_PAGE: usize = 30;
/// Columns shown per rendered traditional Excel grid page.
pub const EXCEL_GRID_COLS_PER_PAGE: usize = 12;

/// Renders a chromeless traditional Excel spreadsheet grid (column letters A/B/C, row numbers 1/2/3,
/// crisp full gridlines, merged cells, header tint) for embedding inside the A2UI Excel shell.
/// `dark_mode` switches the spreadsheet canvas cleanly between classic light paper and dark mode.
#[allow(clippy::too_many_arguments)]
pub fn render_sheet_grid_only(
    wb: &ParsedWorkbook,
    sheet_index: usize,
    width: i32,
    height: i32,
    output_path: &str,
    row_offset: usize,
    col_offset: usize,
    search_query: &str,
    dark_mode: bool,
) -> Result<(i32, i32), String> {
    render_sheet_canvas_impl(
        wb,
        sheet_index,
        width,
        height,
        output_path,
        row_offset,
        col_offset,
        search_query,
        false,
        dark_mode,
        1.0,
    )
}

/// Renders an authentic standalone Excel-styled grid PNG (with title strip, formula bar,
/// and bottom sheet tab strip) for stateless HiDPI `preview-v1` Quick Look.
pub fn render_sheet_canvas(
    wb: &ParsedWorkbook,
    sheet_index: usize,
    width: i32,
    height: i32,
    output_path: &str,
    row_offset: usize,
    scale_factor: f64,
) -> Result<(i32, i32), String> {
    render_sheet_canvas_impl(
        wb,
        sheet_index,
        width,
        height,
        output_path,
        row_offset,
        0,
        "",
        true,
        false,
        scale_factor,
    )
}

struct ExcelCanvasPalette {
    bg: &'static str,
    header_bg: &'static str,
    header_text: &'static str,
    header_border: &'static str,
    corner_mark: &'static str,
    row_num_text: &'static str,
    grid_line: &'static str,
    zebra_bg: &'static str,
    first_row_bg: &'static str,
    merge_bg: &'static str,
    merge_border: &'static str,
    ink: &'static str,
    muted: &'static str,
    subtle: &'static str,
    accent: &'static str,
    error_text: &'static str,
    selection_handle_border: &'static str,
}

impl ExcelCanvasPalette {
    fn light() -> Self {
        Self {
            bg: PAPER_BG,
            header_bg: "#F3F4F6",
            header_text: "#525866",
            header_border: "#C7CDD6",
            corner_mark: "#B8C0CC",
            row_num_text: "#64707D",
            grid_line: "#E3E6EC",
            zebra_bg: CANVAS_ZEBRA_BG,
            first_row_bg: EXCEL_GREEN_SOFT,
            merge_bg: "#F8FAFC",
            merge_border: "#CBD5E1",
            ink: CANVAS_INK,
            muted: CANVAS_MUTED,
            subtle: CANVAS_SUBTLE,
            accent: EXCEL_GREEN,
            error_text: "#DC2626",
            selection_handle_border: "#FFFFFF",
        }
    }

    fn dark() -> Self {
        Self {
            bg: "#1B1D21",
            header_bg: "#24272D",
            header_text: "#B8BEC8",
            header_border: "#3B414D",
            corner_mark: "#5C6472",
            row_num_text: "#8B93A1",
            grid_line: "#2C313A",
            zebra_bg: "#1F2227",
            first_row_bg: "#1E2E26",
            merge_bg: "#23272E",
            merge_border: "#3B414D",
            ink: "#ECEEF2",
            muted: "#B8BEC8",
            subtle: "#7F8896",
            accent: "#7AC99A",
            error_text: "#F87171",
            selection_handle_border: "#1B1D21",
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_sheet_canvas_impl(
    wb: &ParsedWorkbook,
    sheet_index: usize,
    width: i32,
    height: i32,
    output_path: &str,
    row_offset: usize,
    col_offset: usize,
    search_query: &str,
    include_chrome: bool,
    dark_mode: bool,
    scale_factor: f64,
) -> Result<(i32, i32), String> {
    let pal = if dark_mode {
        ExcelCanvasPalette::dark()
    } else {
        ExcelCanvasPalette::light()
    };
    let w = width.clamp(480, 4096) as f64;
    let h = height.clamp(360, 4096) as f64;
    let sf = scale_factor.clamp(1.0, 3.0).max((w / 1600.0).clamp(1.0, 2.5));
    let sheet = wb
        .sheets
        .get(sheet_index)
        .or_else(|| wb.sheets.first())
        .ok_or_else(|| "工作簿无可用工作表。".to_string())?;

    let mut layers: Vec<Value> = Vec::new();
    let (header_h, formula_h, footer_h) = if include_chrome {
        (34.0 * sf, 28.0 * sf, 36.0 * sf)
    } else {
        (0.0, 0.0, 0.0)
    };

    if include_chrome {
        // Standalone Excel chrome for `preview-v1` Spacebar Quick Look
        layers.push(rect_layer(0.0, 0.0, w, header_h, Some(EXCEL_GREEN), None, 0.0, 0.0));
        layers.push(text_layer(
            &format!("{}  —  {}", truncate_to_width(&wb.title, 44.0), sheet.meta.name),
            14.0 * sf,
            9.0 * sf,
            13.5 * sf,
            "semibold",
            "#FFFFFF",
            "left",
            Some(w - 160.0 * sf),
        ));
        layers.push(text_layer(
            &format!("{} 行 × {} 列", sheet.meta.total_rows, sheet.meta.total_cols),
            w - 14.0 * sf,
            10.0 * sf,
            11.5 * sf,
            "regular",
            "#DCFCE7",
            "right",
            None,
        ));

        // Formula bar
        layers.push(rect_layer(0.0, header_h, w, formula_h, Some(CANVAS_HEADER_BG), None, 0.0, 0.0));
        layers.push(line_layer(0.0, header_h + formula_h, w, header_h + formula_h, 1.0 * sf, CANVAS_DIVIDER));
        layers.push(text_layer("fx", 18.0 * sf, header_h + 7.0 * sf, 12.0 * sf, "bold", EXCEL_GREEN, "left", None));
        layers.push(line_layer(44.0 * sf, header_h + 5.0 * sf, 44.0 * sf, header_h + formula_h - 5.0 * sf, 1.0 * sf, CANVAS_DIVIDER));
        let fx_summary = if let Some((k, v)) = sheet.formulas.iter().next() {
            let label = k
                .split_once(',')
                .and_then(|(rs, cs)| Some(format!("{}{}", column_letter(cs.parse::<usize>().ok()?), rs.parse::<usize>().ok()? + 1)))
                .unwrap_or_else(|| k.clone());
            format!("{label}: {v}")
        } else if sheet.meta.is_chart {
            "图表工作表（请使用桌面端 Excel 查看完整交互图表）".to_string()
        } else {
            format!(
                "工作表 {} / {}  ·  {} 个合并区域  ·  {} 个公式",
                sheet_index + 1,
                wb.sheets.len(),
                sheet.meta.merge_count,
                sheet.meta.formula_count
            )
        };
        layers.push(text_layer(
            &truncate_to_width(&fx_summary, (w / (7.5 * sf)).max(30.0)),
            54.0 * sf,
            header_h + 7.5 * sf,
            11.5 * sf,
            "regular",
            pal.muted,
            "left",
            Some(w - 70.0 * sf),
        ));
    }

    // Grid region
    let grid_top = header_h + formula_h;
    let grid_bottom = h - footer_h;
    let grid_h = (grid_bottom - grid_top).max(120.0 * sf);
    let row_hdr_w = 50.0 * sf;
    let col_hdr_h = 26.0 * sf;
    let row_h = 26.0 * sf;

    let q = search_query.trim().to_ascii_lowercase();
    let is_filtered = !q.is_empty();
    let matching_indices: Vec<usize> = if !is_filtered {
        (0..sheet.rows.len()).collect()
    } else {
        sheet
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                if i == 0 || row.iter().any(|c| c.to_ascii_lowercase().contains(&q)) {
                    Some(i)
                } else {
                    None
                }
            })
            .collect()
    };

    let total_cols = sheet.rows.iter().map(|r| r.len()).max().unwrap_or(sheet.meta.total_cols).max(1);
    let col_start = col_offset.min(total_cols.saturating_sub(1));
    let visible_cols = (total_cols - col_start).clamp(1, EXCEL_GRID_COLS_PER_PAGE);
    let col_w = ((w - row_hdr_w) / visible_cols as f64).clamp(78.0 * sf, 260.0 * sf);
    let max_vis_rows = (((grid_h - col_hdr_h) / row_h).floor() as usize).clamp(1, EXCEL_GRID_ROWS_PER_PAGE + 24);

    // Traditional Excel header row & row-number gutter
    layers.push(rect_layer(0.0, grid_top, w, col_hdr_h, Some(pal.header_bg), None, 0.0, 0.0));
    layers.push(rect_layer(0.0, grid_top + col_hdr_h, row_hdr_w, grid_h - col_hdr_h, Some(pal.header_bg), None, 0.0, 0.0));
    // Subtle corner triangle in top-left select-all box
    layers.push(line_layer(row_hdr_w - 10.0 * sf, grid_top + col_hdr_h - 4.0 * sf, row_hdr_w - 4.0 * sf, grid_top + col_hdr_h - 4.0 * sf, 1.5 * sf, pal.corner_mark));
    layers.push(line_layer(row_hdr_w - 4.0 * sf, grid_top + col_hdr_h - 10.0 * sf, row_hdr_w - 4.0 * sf, grid_top + col_hdr_h - 4.0 * sf, 1.5 * sf, pal.corner_mark));

    for vc in 0..visible_cols {
        let c = col_start + vc;
        let cx = row_hdr_w + vc as f64 * col_w;
        if cx >= w {
            break;
        }
        layers.push(line_layer(cx, grid_top, cx, grid_bottom, 0.9 * sf, pal.grid_line));
        layers.push(text_layer(
            &column_letter(c),
            cx + col_w * 0.5,
            grid_top + 6.5 * sf,
            11.0 * sf,
            "semibold",
            pal.header_text,
            "center",
            None,
        ));
    }
    let last_grid_x = (row_hdr_w + visible_cols as f64 * col_w).min(w);
    layers.push(line_layer(last_grid_x, grid_top, last_grid_x, grid_bottom, 0.9 * sf, pal.grid_line));
    layers.push(line_layer(0.0, grid_top + col_hdr_h, w, grid_top + col_hdr_h, 1.0 * sf, pal.header_border));
    layers.push(line_layer(row_hdr_w, grid_top, row_hdr_w, grid_bottom, 1.0 * sf, pal.header_border));

    // Draw full horizontal gridlines across the entire viewport so empty Excel space still looks like a sheet
    for vis_r in 0..max_vis_rows {
        let ry = grid_top + col_hdr_h + vis_r as f64 * row_h;
        if ry + row_h > grid_bottom + 1.0 {
            break;
        }
        layers.push(line_layer(0.0, ry + row_h, w, ry + row_h, 0.8 * sf, pal.grid_line));
        let display_num = matching_indices
            .get(row_offset + vis_r)
            .map(|r| r + 1)
            .unwrap_or(row_offset + vis_r + 1);
        layers.push(text_layer(
            &display_num.to_string(),
            row_hdr_w * 0.5,
            ry + 6.5 * sf,
            10.5 * sf,
            "regular",
            pal.row_num_text,
            "center",
            None,
        ));
    }

    // Build merge map for visible window (when unfiltered)
    let mut covered: HashMap<(usize, usize), bool> = HashMap::new();
    let mut merge_origin: HashMap<(usize, usize), MergedRange> = HashMap::new();
    if !is_filtered {
        let col_end = col_start + visible_cols;
        let row_end = row_offset + max_vis_rows;
        for m in &sheet.merges {
            if m.c2 >= col_start && m.c1 < col_end && m.r1 >= row_offset && m.r1 < row_end {
                let oc1 = m.c1.max(col_start);
                let oc2 = m.c2.min(col_end - 1);
                let or2 = m.r2.min(row_end - 1);
                merge_origin.insert(
                    (m.r1, oc1),
                    MergedRange { r1: m.r1, c1: oc1, r2: or2, c2: oc2 },
                );
                for rr in m.r1..=or2 {
                    for cc in oc1..=oc2 {
                        if (rr, cc) != (m.r1, oc1) {
                            covered.insert((rr, cc), true);
                        }
                    }
                }
            }
        }
    }

    if sheet.rows.is_empty() || matching_indices.is_empty() {
        layers.push(text_layer(
            if sheet.meta.is_chart {
                "图表工作表"
            } else if is_filtered {
                "没有匹配筛选条件的行"
            } else {
                "此工作表为空"
            },
            row_hdr_w + (w - row_hdr_w) * 0.5,
            grid_top + grid_h * 0.5 - 8.0 * sf,
            15.0 * sf,
            "medium",
            pal.subtle,
            "center",
            None,
        ));
    } else {
        let mut active_cell_rect: Option<(f64, f64, f64, f64)> = None;
        for vis_r in 0..max_vis_rows {
            let Some(&src_r) = matching_indices.get(row_offset + vis_r) else {
                break;
            };
            let ry = grid_top + col_hdr_h + vis_r as f64 * row_h;
            if ry + row_h > grid_bottom + 1.0 {
                break;
            }
            let is_header_row = src_r == 0;
            if is_header_row {
                layers.push(rect_layer(row_hdr_w + 0.5 * sf, ry + 0.5 * sf, last_grid_x - row_hdr_w - 1.0 * sf, row_h - 1.0 * sf, Some(pal.first_row_bg), None, 0.0, 0.0));
            } else if vis_r % 2 == 1 {
                layers.push(rect_layer(row_hdr_w + 0.5 * sf, ry + 0.5 * sf, last_grid_x - row_hdr_w - 1.0 * sf, row_h - 1.0 * sf, Some(pal.zebra_bg), None, 0.0, 0.0));
            }

            let row_vals = &sheet.rows[src_r];
            let row_kinds = &sheet.cell_kinds[src_r];
            for vc in 0..visible_cols {
                let c = col_start + vc;
                if covered.contains_key(&(src_r, c)) {
                    continue;
                }
                let cx = row_hdr_w + vc as f64 * col_w;
                if cx >= w {
                    break;
                }
                let (span_w, span_h) = if let Some(m) = merge_origin.get(&(src_r, c)) {
                    let cols_span = (m.c2 - m.c1 + 1) as f64;
                    let rows_span = (m.r2 - m.r1 + 1) as f64;
                    let sw = cols_span * col_w;
                    let sh = rows_span * row_h;
                    let m_bg = if is_header_row { pal.first_row_bg } else { pal.merge_bg };
                    layers.push(rect_layer(cx + 0.5 * sf, ry + 0.5 * sf, sw - 1.0 * sf, sh - 1.0 * sf, Some(m_bg), Some(pal.merge_border), 0.8 * sf, 0.0));
                    (sw, sh)
                } else {
                    (col_w, row_h)
                };

                if active_cell_rect.is_none() && sheet.formulas.contains_key(&format!("{src_r},{c}")) {
                    active_cell_rect = Some((cx, ry, span_w, span_h));
                }

                let val = row_vals.get(c).map(|s| s.as_str()).unwrap_or("");
                if val.is_empty() {
                    continue;
                }
                let kind = row_kinds.get(c).copied().unwrap_or('s');
                let (tx, align, color, weight) = if is_header_row {
                    (cx + 8.0 * sf, "left", pal.ink, "semibold")
                } else {
                    match kind {
                        'n' => (cx + span_w - 8.0 * sf, "right", pal.ink, "regular"),
                        'b' => (cx + span_w * 0.5, "center", pal.accent, "semibold"),
                        'e' => (cx + span_w * 0.5, "center", pal.error_text, "semibold"),
                        _ => (cx + 8.0 * sf, "left", pal.ink, "regular"),
                    }
                };
                let max_chars = ((span_w - 14.0 * sf) / (6.8 * sf)).max(4.0);
                layers.push(text_layer(
                    &truncate_to_width(val, max_chars),
                    tx,
                    ry + (span_h - 13.0 * sf) * 0.5,
                    11.5 * sf,
                    weight,
                    color,
                    align,
                    Some(span_w - 12.0 * sf),
                ));
            }
        }

        // Authentic Excel active-cell green selection box on first visible formula cell (or A1)
        let (ax, ay, aw, ah) = active_cell_rect.unwrap_or((row_hdr_w, grid_top + col_hdr_h, col_w, row_h));
        layers.push(rect_layer(ax + 0.5 * sf, ay + 0.5 * sf, aw - 1.0 * sf, ah - 1.0 * sf, None, Some(pal.accent), 2.0 * sf, 0.0));
        // Tiny Excel fill handle square in bottom-right corner
        layers.push(rect_layer(ax + aw - 4.0 * sf, ay + ah - 4.0 * sf, 5.0 * sf, 5.0 * sf, Some(pal.accent), Some(pal.selection_handle_border), 0.8 * sf, 0.0));
    }

    if include_chrome {
        // Authentic Excel bottom sheet tab bar for standalone `preview-v1` output
        layers.push(rect_layer(0.0, grid_bottom, w, footer_h, Some("#F1F5F9"), None, 0.0, 0.0));
        layers.push(line_layer(0.0, grid_bottom, w, grid_bottom, 1.0 * sf, "#CBD5E1"));
        let mut tab_x = 12.0 * sf;
        for (idx, sm) in wb.sheets.iter().enumerate() {
            let label = truncate_to_width(&sm.meta.name, 16.0);
            let tw = (canvas_theme::visual_width(&label) * 6.8 * sf + 26.0 * sf).clamp(58.0 * sf, 160.0 * sf);
            if tab_x + tw > w - 12.0 * sf {
                layers.push(text_layer(
                    &format!("+{} 个工作表", wb.sheets.len() - idx),
                    tab_x + 4.0 * sf,
                    grid_bottom + 11.0 * sf,
                    11.0 * sf,
                    "medium",
                    CANVAS_MUTED,
                    "left",
                    None,
                ));
                break;
            }
            let active = idx == sheet_index;
            if active {
                layers.push(rect_layer(tab_x, grid_bottom + 1.0 * sf, tw, footer_h - 6.0 * sf, Some(PAPER_BG), Some("#CBD5E1"), 0.8 * sf, 0.0));
                layers.push(rect_layer(tab_x, grid_bottom + footer_h - 6.0 * sf, tw, 3.0 * sf, Some(EXCEL_GREEN), None, 0.0, 0.0));
            }
            layers.push(text_layer(
                &label,
                tab_x + tw * 0.5,
                grid_bottom + 10.0 * sf,
                11.5 * sf,
                if active { "semibold" } else { "regular" },
                if active { EXCEL_GREEN } else { CANVAS_MUTED },
                "center",
                Some(tw - 10.0 * sf),
            ));
            tab_x += tw + 2.0 * sf;
        }
    }

    render_canvas_to_file(
        w.round() as i32,
        h.round() as i32,
        pal.bg,
        output_path,
        "png",
        92,
        layers,
    )
}

/// Extracts `<mergeCell ref="A1:C2"/>` regions from `.xlsx`/`.xlsm` worksheets.
fn extract_xlsx_merged_regions(bytes: &[u8]) -> HashMap<String, Vec<MergedRange>> {
    let mut map = HashMap::new();
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return map;
    };

    // Map sheet names to target xml paths via workbook.xml + workbook.xml.rels
    let rels = read_zip_text(&mut zip, "xl/_rels/workbook.xml.rels")
        .map(|s| parse_rels(&s))
        .unwrap_or_default();
    let sheet_targets = read_zip_text(&mut zip, "xl/workbook.xml")
        .map(|s| parse_workbook_sheet_targets(&s, &rels))
        .unwrap_or_default();

    for (name, target) in sheet_targets {
        let xml_path = if target.starts_with('/') {
            target.trim_start_matches('/').to_string()
        } else if target.starts_with("xl/") {
            target
        } else {
            format!("xl/{target}")
        };
        if let Some(xml) = read_zip_text(&mut zip, &xml_path) {
            let merges = parse_merge_cells(&xml);
            if !merges.is_empty() {
                map.insert(name, merges);
            }
        }
    }
    map
}

fn read_zip_text(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    let mut file = zip.by_name(name).ok()?;
    let mut buf = String::new();
    file.read_to_string(&mut buf).ok()?;
    Some(buf)
}

fn parse_rels(xml: &str) -> HashMap<String, String> {
    use quick_xml::events::Event;
    use quick_xml::{Reader, XmlVersion};
    let mut reader = Reader::from_str(xml);
    let mut out = HashMap::new();
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == "Relationship" => {
                let mut id = None;
                let mut target = None;
                for attr in e.attributes().flatten() {
                    match attr.key.as_ref() {
                        "Id" => id = attr.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.to_string()),
                        "Target" => target = attr.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.to_string()),
                        _ => {}
                    }
                }
                if let (Some(i), Some(t)) = (id, target) {
                    out.insert(i, t);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn parse_workbook_sheet_targets(xml: &str, rels: &HashMap<String, String>) -> Vec<(String, String)> {
    use quick_xml::events::Event;
    use quick_xml::{Reader, XmlVersion};
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == "sheet" => {
                let mut name = None;
                let mut rid = None;
                for attr in e.attributes().flatten() {
                    let key = attr.key.local_name();
                    match key.as_ref() {
                        "name" => name = attr.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.to_string()),
                        "id" => rid = attr.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.to_string()),
                        _ => {}
                    }
                }
                if let (Some(n), Some(r)) = (name, rid) {
                    if let Some(target) = rels.get(&r) {
                        out.push((n, target.clone()));
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn parse_merge_cells(xml: &str) -> Vec<MergedRange> {
    use quick_xml::events::Event;
    use quick_xml::{Reader, XmlVersion};
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == "mergeCell" => {
                for attr in e.attributes().flatten() {
                    if attr.key.as_ref() == "ref" {
                        if let Ok(r) = attr.normalized_value(XmlVersion::Implicit1_0) {
                            if let Some(parsed) = parse_cell_range(&r) {
                                out.push(parsed);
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
    out
}

pub fn parse_cell_range(raw: &str) -> Option<MergedRange> {
    let (start, end) = raw.split_once(':')?;
    let (r1, c1) = parse_cell_ref(start)?;
    let (r2, c2) = parse_cell_ref(end)?;
    Some(MergedRange {
        r1: r1.min(r2),
        c1: c1.min(c2),
        r2: r1.max(r2),
        c2: c1.max(c2),
    })
}

fn parse_cell_ref(s: &str) -> Option<(usize, usize)> {
    let mut col = 0usize;
    let mut has_col = false;
    let mut row_str = String::new();
    for ch in s.trim().chars() {
        if ch == '$' {
            continue;
        }
        if ch.is_ascii_alphabetic() && row_str.is_empty() {
            col = col * 26 + (ch.to_ascii_uppercase() as usize - b'A' as usize + 1);
            has_col = true;
        } else if ch.is_ascii_digit() {
            row_str.push(ch);
        }
    }
    if !has_col || row_str.is_empty() {
        return None;
    }
    let row = row_str.parse::<usize>().ok()?;
    if row == 0 {
        return None;
    }
    Some((row - 1, col - 1))
}
