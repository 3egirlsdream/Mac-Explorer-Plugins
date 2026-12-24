use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};

use crate::canvas_theme::WORD_BLUE;
use crate::ui::common::{format_badge, meta_text_bound};
use crate::word_engine::ParsedWordDocument;

const SEND_KEYS: &[&str] = &[
    "activePage",
    "viewMode",
    "density",
    "showOutline",
    "jumpPageText",
];

pub fn build_word_surface(
    doc: &ParsedWordDocument,
    active_page: usize,
    view_mode: &str,
    show_outline: bool,
    page_image_path: &str,
) -> PluginSurfaceV2Schema {
    let total_pages = doc.pages.len().max(1);
    let safe_page = active_page.min(total_pages - 1);
    let cur = &doc.pages[safe_page];

    let mode_options = vec![
        json!({ "value": "paged", "label": "分页纸张" }),
        json!({ "value": "continuous", "label": "连读" }),
        json!({ "value": "image", "label": "页面图" }),
    ];
    let density_options = vec![
        json!({ "value": "compact", "label": "紧凑" }),
        json!({ "value": "standard", "label": "标准" }),
        json!({ "value": "relaxed", "label": "宽松" }),
    ];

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

    let page_chips = build_page_chip_items(safe_page, total_pages);

    // ── Header toolbar ───────────────────────────────────────────────────────
    let header = ui_v2::pane_header(vec![ui_v2::flex_row(
        8.0,
        vec![
            format_badge(&doc.format_badge, WORD_BLUE),
            ui_v2::text(&doc.title)
                .font_size(13.5)
                .font_weight("semibold")
                .max_lines(1)
                .grow(1.0),
            meta_text_bound(PluginUiV2Binding::template(
                "{pageCount} 页 · {totalWords} 字",
            )),
            ui_v2::divider(true).height(16.0),
            ui_v2::local_button(
                "大纲",
                "secondary",
                vec![PluginLocalAction::toggle("showOutline")],
            )
            .prop("size", json!("compact"))
            .visible(PluginUiV2Binding::gt("tocCount", 0.0)),
            ui_v2::segmented(mode_options, "viewMode").on("change", "word_mode"),
            ui_v2::segmented(density_options, "density")
                .on("change", "word_density")
                .visible(PluginUiV2Binding::equals("viewMode", json!("paged"))),
        ],
    )])
    .padding("12,8");

    // ── Optional Outline / TOC rail ──────────────────────────────────────────
    let toc_row = PluginUiV2Node::new("box")
        .padding("8,5")
        .radius(6.0)
        .cursor("hand")
        .bind(
            "background",
            PluginUiV2Binding::expr("$item.pageIndex == activePage ? 'InteractionSelectedBrush' : 'transparent'"),
        )
        .on("click", "word_toc_jump")
        .prop("payload", json!({ "pageIndex": { "$bind": "$item.pageIndex" } }))
        .children(vec![ui_v2::flex_row(
            6.0,
            vec![
                ui_v2::text_bind(PluginUiV2Binding::path("$item.title"))
                    .font_size(12.0)
                    .max_lines(1)
                    .grow(1.0)
                    .bind(
                        "color",
                        PluginUiV2Binding::expr("$item.pageIndex == activePage ? 'AccentBrush' : 'TextPrimaryBrush'"),
                    )
                    .bind(
                        "fontWeight",
                        PluginUiV2Binding::expr("$item.level == 1 ? 'semibold' : 'regular'"),
                    ),
                ui_v2::text_bind(PluginUiV2Binding::path("$item.pageNum"))
                    .font_size(10.5)
                    .color("TextMutedBrush"),
            ],
        )]);

    let outline_rail = ui_v2::card("0", vec![ui_v2::dock(vec![
        ui_v2::text("文档大纲")
            .font_size(11.5)
            .font_weight("semibold")
            .color("TextMutedBrush")
            .padding("10,8,10,4")
            .dock("top"),
        ui_v2::scroll(vec![
            PluginUiV2Node::new("repeat")
                .prop("layout", json!("column"))
                .prop("gap", json!(2.0))
                .prop("keyField", json!("id"))
                .prop("emptyText", json!("未检测到标题层级"))
                .bind("items", PluginUiV2Binding::path("toc"))
                .template(toc_row)
                .padding("6,2,6,8"),
        ]),
    ])])
    .width(220.0)
    .margin("12,12,0,12")
    .shadow("surface")
    .radius(12.0)
    .visible(PluginUiV2Binding::expr("showOutline && tocCount > 0"));

    // ── Center desk surface + A4 paper sheet ─────────────────────────────────
    let paged_paper = ui_v2::scroll(vec![
        ui_v2::box_node(vec![
            ui_v2::card("0", vec![ui_v2::column(
                0.0,
                vec![
                    ui_v2::box_node(vec![ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text(&doc.title)
                                .font_size(11.0)
                                .color("TextMutedBrush")
                                .max_lines(1)
                                .grow(1.0),
                            ui_v2::box_node(vec![
                                ui_v2::text(&doc.format_badge)
                                    .color("AccentBrush")
                                    .font_weight("semibold")
                                    .font_size(10.0),
                            ])
                            .bg("InteractionSelectedBrush")
                            .radius(4.0)
                            .padding("6,1.5"),
                        ],
                    )])
                    .padding("24,14,24,10"),
                    ui_v2::divider(false).margin("24,0,24,0"),
                    ui_v2::box_node(vec![ui_v2::markdown("pageMarkdown")])
                        .padding("12,8")
                        .min_height(500.0),
                    ui_v2::divider(false).margin("24,0,24,0"),
                    ui_v2::box_node(vec![ui_v2::flex_row(
                        8.0,
                        vec![
                            meta_text_bound(PluginUiV2Binding::template(
                                "本页 {pageWordCount} 字",
                            ))
                            .grow(1.0),
                            meta_text_bound(PluginUiV2Binding::template(
                                "第 {activePageNum} 页 / 共 {pageCount} 页",
                            )),
                        ],
                    )])
                    .padding("24,10,24,14"),
                ],
            )])
            .max_width(820.0)
            .shadow("surface")
            .radius(10.0)
            .align_h("center"),
        ])
        .padding("24,18"),
    ])
    .visible(PluginUiV2Binding::equals("viewMode", json!("paged")));

    let continuous_paper = ui_v2::scroll(vec![
        ui_v2::box_node(vec![
            ui_v2::card("14,10", vec![ui_v2::markdown("continuousMarkdown")])
                .max_width(860.0)
                .shadow("surface")
                .radius(10.0)
                .align_h("center"),
        ])
        .padding("24,18"),
    ])
    .visible(PluginUiV2Binding::equals("viewMode", json!("continuous")));

    let image_paper = ui_v2::box_node(vec![ui_v2::zoom_viewport(
        "pageZoom",
        "pageResetSeq",
        vec![ui_v2::image_path("contain", PluginUiV2Binding::path("pageImagePath"))
            .radius(8.0)
            .shadow("surface")],
    )])
    .padding("20,16")
    .visible(PluginUiV2Binding::equals("viewMode", json!("image")));

    let desk = ui_v2::box_node(vec![PluginUiV2Node::new("overlay").children(vec![
        paged_paper,
        continuous_paper,
        image_paper,
    ])])
    .bg("SurfaceMutedBrush")
    .grow(1.0);

    let content_row = ui_v2::dock(vec![outline_rail.dock("left"), desk]);

    // ── Bottom pagination bar ────────────────────────────────────────────────
    let chip_tpl = PluginUiV2Node::new("box")
        .padding("9,3")
        .radius(6.0)
        .cursor("hand")
        .bind(
            "background",
            PluginUiV2Binding::expr("$item.active ? '#2B579A' : 'transparent'"),
        )
        .on("click", "word_page_jump_chip")
        .prop("payload", json!({ "pageIndex": { "$bind": "$item.index" } }))
        .children(vec![ui_v2::text_bind(PluginUiV2Binding::path("$item.label"))
            .font_size(11.5)
            .bind(
                "color",
                PluginUiV2Binding::expr("$item.active ? '#FFFFFF' : 'TextSecondaryBrush'"),
            )
            .bind(
                "fontWeight",
                PluginUiV2Binding::expr("$item.active ? 'semibold' : 'regular'"),
            )]);

    let footer = ui_v2::pane_footer(vec![ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::spacer(0.0, 0.0).grow(1.0),
            ui_v2::button("‹ 上一页", "ghost", "word_prev")
                .prop("size", json!("compact"))
                .enabled(PluginUiV2Binding::gt("activePage", 0.0)),
            PluginUiV2Node::new("repeat")
                .prop("layout", json!("row"))
                .prop("gap", json!(3.0))
                .prop("keyField", json!("id"))
                .bind("items", PluginUiV2Binding::path("pageChips"))
                .template(chip_tpl),
            ui_v2::button("下一页 ›", "ghost", "word_next")
                .prop("size", json!("compact"))
                .enabled(PluginUiV2Binding::expr("activePage + 1 < pageCount")),
            ui_v2::divider(true).height(14.0),
            ui_v2::text_input("页码", "jumpPageText")
                .width(58.0)
                .debounce_ms(0)
                .on("submit", "word_jump_input"),
            ui_v2::button("跳转", "secondary", "word_jump_input")
                .prop("size", json!("compact")),
            ui_v2::spacer(0.0, 0.0).grow(1.0),
        ],
    )])
    .padding("12,6")
    .visible(PluginUiV2Binding::expr("viewMode != 'continuous'"));

    let warning_banner = if !doc.warnings.is_empty() {
        Some(ui_v2::banner("info", "提示", &doc.warnings[0]).margin("10,4,10,0"))
    } else {
        None
    };

    let mut dock_children = vec![header.dock("top")];
    if let Some(b) = warning_banner {
        dock_children.push(b.dock("top"));
    }
    dock_children.push(footer.dock("bottom"));
    dock_children.push(content_row);

    PluginSurfaceV2Schema::new("office-word", &doc.title)
        .presentation("tab")
        .size(1140, 760)
        .send_data_keys(SEND_KEYS)
        .data("activePage", json!(safe_page))
        .data("activePageNum", json!(safe_page + 1))
        .data("pageCount", json!(total_pages))
        .data("pageWordCount", json!(cur.word_count))
        .data("totalWords", json!(doc.total_words))
        .data("viewMode", json!(view_mode))
        .data("density", json!(doc.density))
        .data("showOutline", json!(show_outline && !toc_items.is_empty()))
        .data("tocCount", json!(toc_items.len()))
        .data("toc", Value::Array(toc_items))
        .data("pageChips", Value::Array(page_chips))
        .data("pageMarkdown", json!(cur.markdown))
        .data("continuousMarkdown", json!(doc.continuous_markdown))
        .data("pageImagePath", json!(page_image_path))
        .data("pageZoom", json!(1.0))
        .data("pageResetSeq", json!(0))
        .data("jumpPageText", json!((safe_page + 1).to_string()))
        .shortcut(PluginSurfaceShortcut::action("ArrowLeft", "word_prev"))
        .shortcut(PluginSurfaceShortcut::action("ArrowRight", "word_next"))
        .root(ui_v2::pane(vec![ui_v2::dock(dock_children)]))
}

pub fn build_page_chip_items(active_page: usize, total_pages: usize) -> Vec<Value> {
    let total = total_pages.max(1);
    let safe = active_page.min(total - 1);
    let mut indices: Vec<usize> = Vec::new();
    if total <= 7 {
        indices.extend(0..total);
    } else {
        indices.push(0);
        let start = safe.saturating_sub(1).max(1);
        let end = (safe + 1).min(total - 2);
        for i in start..=end {
            if !indices.contains(&i) {
                indices.push(i);
            }
        }
        if !indices.contains(&(total - 1)) {
            indices.push(total - 1);
        }
    }
    indices
        .into_iter()
        .map(|i| {
            json!({
                "id": format!("p{i}"),
                "index": i,
                "label": (i + 1).to_string(),
                "active": i == safe,
            })
        })
        .collect()
}
