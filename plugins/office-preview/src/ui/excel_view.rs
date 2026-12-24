use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};

use crate::canvas_theme::EXCEL_GREEN;
use crate::excel_engine::{
    build_sheet_window, ParsedWorkbook, EXCEL_GRID_COLS_PER_PAGE, EXCEL_GRID_ROWS_PER_PAGE,
};
use crate::ui::common::{format_badge, meta_text, meta_text_bound};

const SEND_KEYS: &[&str] = &[
    "activeSheet",
    "rowPage",
    "colPage",
    "searchQuery",
    "gridTheme",
    "renderSeq",
    "gridResetSeq",
];

pub fn build_excel_surface(
    wb: &ParsedWorkbook,
    active_sheet: usize,
    row_page: usize,
    col_page: usize,
    search_query: &str,
    grid_image_path: &str,
) -> PluginSurfaceV2Schema {
    let safe_idx = active_sheet.min(wb.sheets.len().saturating_sub(1));
    let sheet = &wb.sheets[safe_idx];
    let window = build_sheet_window(
        sheet,
        row_page,
        EXCEL_GRID_ROWS_PER_PAGE,
        col_page,
        EXCEL_GRID_COLS_PER_PAGE,
        search_query,
    );

    let sheet_items: Vec<Value> = wb
        .sheets
        .iter()
        .map(|s| {
            json!({
                "id": s.meta.index.to_string(),
                "index": s.meta.index,
                "name": s.meta.name,
                "visible": s.meta.visible,
                "badge": if !s.meta.visible { "隐" } else if s.meta.is_chart { "图" } else { "" },
            })
        })
        .collect();

    let sheet_select_options: Vec<Value> = wb
        .sheets
        .iter()
        .map(|s| {
            let suffix = if !s.meta.visible { "（隐藏）" } else { "" };
            json!({
                "value": s.meta.index.to_string(),
                "label": format!("{}{suffix}", s.meta.name),
            })
        })
        .collect();

    let theme_options = vec![
        json!({ "value": "light", "label": "浅色" }),
        json!({ "value": "dark", "label": "深色" }),
    ];

    // ── Header toolbar (single traditional Excel mode + sheet theme toggle) ──
    let header = ui_v2::pane_header(vec![ui_v2::flex_row(
        8.0,
        vec![
            format_badge(&wb.format_badge, EXCEL_GREEN),
            ui_v2::text(&wb.title)
                .font_size(13.5)
                .font_weight("semibold")
                .max_lines(1)
                .grow(1.0),
            ui_v2::search_input("筛选当前工作表…", "searchQuery")
                .width(210.0)
                .debounce_ms(220)
                .on("change", "excel_search"),
            ui_v2::segmented(theme_options, "gridTheme").on("change", "excel_theme"),
        ],
    )])
    .padding("12,8");

    // ── Formula / window info bar ────────────────────────────────────────────
    let info_bar = ui_v2::box_node(vec![ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::text("fx")
                .font_family("Menlo, SF Mono, Consolas, monospace")
                .font_weight("bold")
                .font_size(12.0)
                .color("SuccessBrush"),
            ui_v2::divider(true).height(14.0),
            meta_text_bound(PluginUiV2Binding::path("windowSummary")).grow(1.0),
            ui_v2::row(
                4.0,
                vec![
                    ui_v2::button("‹ 列", "ghost", "excel_col_prev")
                        .prop("size", json!("compact"))
                        .enabled(PluginUiV2Binding::gt("colPage", 0.0)),
                    ui_v2::box_node(vec![
                        ui_v2::text_bind(PluginUiV2Binding::path("colRangeLabel"))
                            .color("SuccessBrush")
                            .font_weight("semibold")
                            .font_size(11.0),
                    ])
                    .bg("InteractionSelectedBrush")
                    .radius(4.0)
                    .padding("6,2")
                    .align_v("center"),
                    ui_v2::button("列 ›", "ghost", "excel_col_next")
                        .prop("size", json!("compact"))
                        .enabled(PluginUiV2Binding::expr("colPage + 1 < colPageCount")),
                ],
            )
            .visible(PluginUiV2Binding::expr("colPageCount > 1")),
            ui_v2::row(
                4.0,
                vec![
                    ui_v2::button("‹", "ghost", "excel_row_prev")
                        .prop("size", json!("compact"))
                        .enabled(PluginUiV2Binding::gt("rowPage", 0.0)),
                    meta_text_bound(PluginUiV2Binding::path("rowRangeLabel")),
                    ui_v2::button("›", "ghost", "excel_row_next")
                        .prop("size", json!("compact"))
                        .enabled(PluginUiV2Binding::expr("rowPage + 1 < rowPageCount")),
                ],
            ),
        ],
    )])
    .bg("SurfaceMutedBrush")
    .padding("12,5");

    // ── Single unified full-bleed Excel spreadsheet grid (theme-aware outer bg) ──
    let grid_view = ui_v2::box_node(vec![ui_v2::zoom_viewport(
        "gridZoom",
        "gridResetSeq",
        vec![ui_v2::image_path("contain", PluginUiV2Binding::path("gridImagePath"))],
    )])
    .bg("WorkspaceContentBrush")
    .padding("0")
    .grow(1.0);

    // ── Authentic traditional Excel bottom sheet tab bar ─────────────────────
    let sheet_tab = PluginUiV2Node::new("box")
        .padding("14,0")
        .height(30.0)
        .cursor("hand")
        .bind(
            "background",
            PluginUiV2Binding::expr("$item.index == activeSheet ? 'SurfaceElevatedBrush' : 'transparent'"),
        )
        .on("click", "excel_sheet_select")
        .prop("payload", json!({ "sheetIndex": { "$bind": "$item.index" } }))
        .children(vec![ui_v2::dock(vec![
            ui_v2::box_node(vec![ui_v2::spacer(0.0, 2.5)])
                .height(2.5)
                .bg("SuccessBrush")
                .visible(PluginUiV2Binding::expr("$item.index == activeSheet"))
                .dock("bottom"),
            ui_v2::box_node(vec![ui_v2::row(
                5.0,
                vec![
                    ui_v2::text_bind(PluginUiV2Binding::path("$item.name"))
                        .font_size(12.0)
                        .bind(
                            "fontWeight",
                            PluginUiV2Binding::expr("$item.index == activeSheet ? 'semibold' : 'regular'"),
                        )
                        .bind(
                            "color",
                            PluginUiV2Binding::expr("$item.index == activeSheet ? 'SuccessBrush' : 'TextSecondaryBrush'"),
                        ),
                    ui_v2::badge("", "warning")
                        .bind("text", PluginUiV2Binding::path("$item.badge"))
                        .visible(PluginUiV2Binding::not_empty("$item.badge"))
                        .font_size(10.0),
                ],
            )])
            .align_v("center")
            .padding("0,2"),
        ])]);

    let sheet_strip = PluginUiV2Node::new("repeat")
        .prop("layout", json!("row"))
        .prop("gap", json!(2.0))
        .prop("keyField", json!("id"))
        .prop("scrollable", json!(true))
        .bind("items", PluginUiV2Binding::path("sheets"))
        .template(sheet_tab)
        .grow(1.0);

    let mut footer_items = vec![
        ui_v2::button("‹", "ghost", "excel_sheet_prev")
            .prop("size", json!("compact"))
            .enabled(PluginUiV2Binding::gt("activeSheet", 0.0)),
        ui_v2::button("›", "ghost", "excel_sheet_next")
            .prop("size", json!("compact"))
            .enabled(PluginUiV2Binding::expr("activeSheet + 1 < sheetCount")),
        ui_v2::divider(true).height(16.0),
        sheet_strip,
    ];
    if wb.sheets.len() > 6 {
        footer_items.push(
            ui_v2::select(sheet_select_options, "activeSheetStr")
                .width(140.0)
                .on("change", "excel_sheet_jump"),
        );
    }
    footer_items.push(meta_text_bound(PluginUiV2Binding::template(
        "{activeSheetNum} / {sheetCount}",
    )));

    let footer = ui_v2::pane_footer(vec![ui_v2::flex_row(6.0, footer_items)]).padding("10,0");

    let warning_banner = if !wb.warnings.is_empty() {
        Some(ui_v2::banner("warning", "提示", &wb.warnings[0]).margin("10,4,10,0"))
    } else {
        None
    };

    let mut main_children = vec![header.dock("top")];
    if let Some(b) = warning_banner {
        main_children.push(b.dock("top"));
    }
    main_children.push(info_bar.dock("top"));
    main_children.push(ui_v2::divider(false).dock("top"));
    main_children.push(footer.dock("bottom"));
    main_children.push(ui_v2::divider(false).dock("bottom"));
    main_children.push(grid_view);

    let root = ui_v2::pane(vec![ui_v2::dock(main_children)]);
    let summary = build_window_summary(wb, safe_idx, &window);

    let mut schema = PluginSurfaceV2Schema::new("office-excel", &wb.title)
        .presentation("tab")
        .size(1160, 740)
        .send_data_keys(SEND_KEYS)
        .data("activeSheet", json!(safe_idx))
        .data("activeSheetNum", json!(safe_idx + 1))
        .data("activeSheetStr", json!(safe_idx.to_string()))
        .data("sheetCount", json!(wb.sheets.len()))
        .data("sheets", Value::Array(sheet_items))
        .data("rowPage", json!(window.row_page))
        .data("rowPageCount", json!(window.row_page_count))
        .data("colPage", json!(window.col_page))
        .data("colPageCount", json!(window.col_page_count))
        .data("colRangeLabel", json!(window.col_range_label))
        .data("rowRangeLabel", json!(window.row_range_label))
        .data("windowSummary", json!(summary))
        .data("searchQuery", json!(search_query))
        .data("gridTheme", json!("light"))
        .data("gridImagePath", json!(grid_image_path))
        .data("gridZoom", json!(1.0))
        .data("gridResetSeq", json!(0))
        .data("renderSeq", json!(0))
        .root(root);

    if wb.sheets.is_empty() {
        schema = schema.data("sheetCount", json!(0));
    }
    schema
}

pub fn build_window_summary(
    wb: &ParsedWorkbook,
    sheet_idx: usize,
    window: &crate::excel_engine::SheetWindow,
) -> String {
    let sheet = &wb.sheets[sheet_idx];
    let mut parts = vec![format!(
        "{} · {} 行 × {} 列",
        sheet.meta.name, sheet.meta.total_rows, sheet.meta.total_cols
    )];
    if sheet.meta.merge_count > 0 {
        parts.push(format!("{} 个合并单元格", sheet.meta.merge_count));
    }
    if sheet.meta.formula_count > 0 {
        parts.push(format!("{} 个公式", sheet.meta.formula_count));
    }
    if window.filtered_rows != window.total_rows {
        parts.push(format!("筛选命中 {} 行", window.filtered_rows));
    }
    if !window.formula_hint.is_empty() {
        parts.push(window.formula_hint.clone());
    }
    parts.join("  ·  ")
}

pub fn build_excel_patch(
    wb: &ParsedWorkbook,
    sheet_idx: usize,
    row_page: usize,
    col_page: usize,
    search_query: &str,
    grid_theme: &str,
    grid_image_path: &str,
    render_seq: i64,
    reset_zoom: bool,
    reset_seq: i64,
) -> SurfaceV2Patch {
    let safe_idx = sheet_idx.min(wb.sheets.len().saturating_sub(1));
    let sheet = &wb.sheets[safe_idx];
    let window = build_sheet_window(
        sheet,
        row_page,
        EXCEL_GRID_ROWS_PER_PAGE,
        col_page,
        EXCEL_GRID_COLS_PER_PAGE,
        search_query,
    );
    let summary = build_window_summary(wb, safe_idx, &window);

    let mut patch = SurfaceV2Patch::new()
        .set("activeSheet", json!(safe_idx))
        .set("activeSheetNum", json!(safe_idx + 1))
        .set("activeSheetStr", json!(safe_idx.to_string()))
        .set("rowPage", json!(window.row_page))
        .set("rowPageCount", json!(window.row_page_count))
        .set("colPage", json!(window.col_page))
        .set("colPageCount", json!(window.col_page_count))
        .set("colRangeLabel", json!(window.col_range_label))
        .set("rowRangeLabel", json!(window.row_range_label))
        .set("windowSummary", json!(summary))
        .set("gridTheme", json!(grid_theme))
        .set("gridImagePath", json!(grid_image_path))
        .set("renderSeq", json!(render_seq));

    if reset_zoom {
        patch = patch.set("gridResetSeq", json!(reset_seq));
    }
    patch
}

#[allow(dead_code)]
fn _keep_meta_text_used() {
    let _ = meta_text("");
}
