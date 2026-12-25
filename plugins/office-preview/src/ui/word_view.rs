use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

use crate::canvas_theme::WORD_BLUE;
use crate::ui::common::{format_badge, meta_text_bound};
use crate::word_engine::{
    materialize_page_markdown, CachedImageRef, ParsedWordDocument, SCROLL_WINDOW_PAGES,
};

const SEND_KEYS: &[&str] = &[
    "activePage",
    "activeTocId",
    "viewMode",
    "density",
    "showOutline",
    "jumpPageText",
    "clickedPage",
    "surfaceMode",
    "scrollWindowStart",
    "scrollSeq",
];

pub fn build_word_surface(
    doc: &ParsedWordDocument,
    active_page: usize,
    view_mode: &str,
    show_outline: bool,
    page_image_path: &str,
) -> PluginSurfaceV2Schema {
    build_word_surface_with_images(
        doc,
        &BTreeMap::new(),
        active_page,
        view_mode,
        show_outline,
        page_image_path,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_word_surface_with_images(
    doc: &ParsedWordDocument,
    images: &BTreeMap<String, CachedImageRef>,
    active_page: usize,
    view_mode: &str,
    show_outline: bool,
    page_image_path: &str,
    compact: bool,
) -> PluginSurfaceV2Schema {
    let total_pages = doc.pages.len().max(1);
    let safe_page = active_page.min(total_pages - 1);
    let cur = &doc.pages[safe_page];
    let cur_md = materialize_page_markdown(&cur.markdown, images, true);

    if compact {
        let compact_card = ui_v2::scroll(vec![
            ui_v2::box_node(vec![
                ui_v2::card("10,8", vec![ui_v2::markdown("pageMarkdown")])
                    .shadow("sm")
                    .radius(8.0),
            ])
            .padding("8,6"),
        ])
        .bg("SurfaceMutedBrush")
        .grow(1.0);

        let mini_footer = ui_v2::pane_footer(vec![ui_v2::flex_row(
            6.0,
            vec![
                ui_v2::button("‹", "ghost", "word_prev")
                    .prop("size", json!("compact"))
                    .enabled(PluginUiV2Binding::gt("activePage", 0.0)),
                ui_v2::text_bind(PluginUiV2Binding::template(
                    "{activePageNum} / {pageCount} 页（估算） · {totalWords} 字",
                ))
                .font_size(11.0)
                .color("TextMutedBrush")
                .text_align("center")
                .grow(1.0),
                ui_v2::button("›", "ghost", "word_next")
                    .prop("size", json!("compact"))
                    .enabled(PluginUiV2Binding::expr("activePage + 1 < pageCount")),
            ],
        )])
        .padding("6,4");

        return PluginSurfaceV2Schema::new("office-word", &doc.title)
            .presentation("tab")
            .send_data_keys(SEND_KEYS)
            .data("surfaceMode", json!("compact"))
            .data("activePage", json!(safe_page))
            .data("activePageNum", json!(safe_page + 1))
            .data("pageCount", json!(total_pages))
            .data("pageWordCount", json!(cur.word_count))
            .data("totalWords", json!(doc.total_words))
            .data("viewMode", json!("paged"))
            .data("density", json!(doc.density))
            .data("showOutline", json!(false))
            .data("tocCount", json!(0))
            .data("pageMarkdown", json!(cur_md))
            .data("jumpPageText", json!((safe_page + 1).to_string()))
            .data("clickedPage", json!(safe_page))
            .data("scrollWindowStart", json!(0))
            .data("scrollTargetId", json!(format!("sp-{safe_page}")))
            .data("scrollSeq", json!(0))
            .root(ui_v2::pane(vec![ui_v2::dock(vec![mini_footer.dock("bottom"), compact_card])]));
    }

    let mode_options = vec![
        json!({ "value": "scroll", "label": "分页滚动" }),
        json!({ "value": "paged", "label": "单页" }),
        json!({ "value": "image", "label": "页面图" }),
    ];
    let density_options = vec![
        json!({ "value": "compact", "label": "紧凑" }),
        json!({ "value": "standard", "label": "标准" }),
        json!({ "value": "relaxed", "label": "宽松" }),
    ];

    let initial_toc_id = doc.toc.first().map(|t| t.id.clone()).unwrap_or_default();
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
    let (scroll_start, scroll_end, scroll_items) =
        build_scroll_window_items(doc, images, safe_page);
    let has_prev_window = scroll_start > 0;
    let has_next_window = scroll_end < total_pages;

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
                "{pageCount} 页（估算） · {totalWords} 字",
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
                .tooltip("估算分页密度，可能与 Word 实际分页不同")
                .visible(PluginUiV2Binding::expr("viewMode != 'image'")),
        ],
    )])
    .padding("16,8");

    // ── Optional Outline / TOC rail ──────────────────────────────────────────
    let toc_row = PluginUiV2Node::new("box")
        .padding("8,5")
        .radius(6.0)
        .cursor("hand")
        .bind("tooltip", PluginUiV2Binding::path("$item.title"))
        .bind(
            "background",
            PluginUiV2Binding::expr("$item.id == activeTocId ? 'InteractionSelectedBrush' : 'transparent'"),
        )
        .on("click", "word_toc_jump")
        .local_on(
            "click",
            vec![
                PluginLocalAction::set_from("clickedPage", "$item.pageIndex"),
                PluginLocalAction::set_from("activeTocId", "$item.id"),
            ],
        )
        .prop("payload", json!({ "pageIndex": { "$bind": "$item.pageIndex" }, "tocId": { "$bind": "$item.id" } }))
        .children(vec![ui_v2::flex_row(
            6.0,
            vec![
                ui_v2::spacer(0.0, 0.0)
                    .width(10.0)
                    .visible(PluginUiV2Binding::expr("$item.level >= 2")),
                ui_v2::spacer(0.0, 0.0)
                    .width(10.0)
                    .visible(PluginUiV2Binding::expr("$item.level >= 3")),
                ui_v2::text_bind(PluginUiV2Binding::path("$item.title"))
                    .font_size(12.0)
                    .max_lines(1)
                    .grow(1.0)
                    .bind(
                        "color",
                        PluginUiV2Binding::expr("$item.id == activeTocId ? 'AccentBrush' : 'TextPrimaryBrush'"),
                    )
                    .bind(
                        "fontWeight",
                        PluginUiV2Binding::expr("$item.level == 1 ? 'semibold' : ($item.id == activeTocId ? 'medium' : 'regular')"),
                    ),
                ui_v2::text_bind(PluginUiV2Binding::path("$item.pageNum"))
                    .font_size(10.5)
                    .color("TextMutedBrush")
                    .align_v("center"),
            ],
        )
        .prop("alignItems", json!("center"))]);

    let outline_header = ui_v2::box_node(vec![
        ui_v2::text("文档大纲")
            .font_size(11.5)
            .font_weight("semibold")
            .color("TextMutedBrush"),
    ])
    .padding("14,12,14,8");

    let outline_rail = ui_v2::card("0", vec![ui_v2::dock(vec![
        outline_header.dock("top"),
        ui_v2::divider(false).margin("12,0,12,0").dock("top"),
        ui_v2::box_node(vec![
            ui_v2::scroll(vec![
                PluginUiV2Node::new("repeat")
                    .prop("layout", json!("column"))
                    .prop("gap", json!(2.0))
                    .prop("keyField", json!("id"))
                    .prop("emptyText", json!("未检测到标题层级"))
                    .bind("items", PluginUiV2Binding::path("toc"))
                    .template(toc_row)
                    .padding("6,2,10,4"),
            ]),
        ])
        .padding("0,4,4,8"),
    ])])
    .width(248.0)
    .margin("16,16,0,16")
    .shadow("surface")
    .radius(12.0)
    .visible(PluginUiV2Binding::expr("showOutline && tocCount > 0"));

    // ── MS Word-style continuous vertical paper scroll (virtualized list) ───
    let paper_card_template = ui_v2::box_node(vec![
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
                ui_v2::box_node(vec![
                    ui_v2::markdown("markdown").bind("text", PluginUiV2Binding::path("$item.markdown")),
                ])
                .padding("4,0")
                .min_height(380.0),
                ui_v2::divider(false).margin("24,0,24,0"),
                ui_v2::box_node(vec![ui_v2::flex_row(
                    8.0,
                    vec![
                        ui_v2::text_bind(PluginUiV2Binding::template("本页 {$item.wordCount} 字"))
                            .font_size(11.0)
                            .color("TextMutedBrush")
                            .grow(1.0),
                        ui_v2::text_bind(PluginUiV2Binding::template(
                            "第 {$item.pageNum} 页 / 共 {$item.totalPages} 页",
                        ))
                        .font_size(11.0)
                        .color("TextMutedBrush"),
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
    .padding("20,8,20,8");

    let scroll_papers = ui_v2::dock(vec![
        ui_v2::box_node(vec![ui_v2::row(
            8.0,
            vec![
                ui_v2::button("‹ 前一组页面", "secondary", "word_scroll_prev_window")
                    .prop("size", json!("compact"))
                    .enabled(PluginUiV2Binding::path("hasPrevScrollWindow")),
                meta_text_bound(PluginUiV2Binding::path("scrollWindowLabel")),
                ui_v2::button("后一组页面 ›", "secondary", "word_scroll_next_window")
                    .prop("size", json!("compact"))
                    .enabled(PluginUiV2Binding::path("hasNextScrollWindow")),
            ],
        )])
        .align_h("center")
        .padding("0,8,0,12")
        .visible(PluginUiV2Binding::expr("pageCount > 18"))
        .dock("bottom"),
        PluginUiV2Node::new("list")
            .prop("virtualized", json!(true))
            .prop("selectable", json!(false))
            .prop("keyField", json!("id"))
            .prop("padding", json!("0,8,0,8"))
            .bind("items", PluginUiV2Binding::path("scrollPages"))
            .bind("scrollToId", PluginUiV2Binding::path("scrollTargetId"))
            .bind("scrollSeq", PluginUiV2Binding::path("scrollSeq"))
            .template(paper_card_template),
    ])
    .visible(PluginUiV2Binding::equals("viewMode", json!("scroll")));

    // ── Single-page paper mode ───────────────────────────────────────────────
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
                        .padding("4,0")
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
        .padding("20,16"),
    ])
    .visible(PluginUiV2Binding::equals("viewMode", json!("paged")));

    let image_paper = ui_v2::box_node(vec![ui_v2::zoom_viewport(
        "pageZoom",
        "pageResetSeq",
        vec![ui_v2::box_node(vec![
            ui_v2::image_path("contain", PluginUiV2Binding::path("pageImagePath"))
                .radius(8.0)
                .shadow("surface"),
        ])
        .padding("10")],
    )])
    .padding("10,6")
    .visible(PluginUiV2Binding::equals("viewMode", json!("image")));

    let desk = PluginUiV2Node::new("overlay")
        .children(vec![scroll_papers, paged_paper, image_paper]);

    let content_row = ui_v2::box_node(vec![ui_v2::dock(vec![outline_rail.dock("left"), desk])])
        .bg("SurfaceMutedBrush")
        .grow(1.0);

    // ── Bottom pagination bar (for single-page & image modes) ────────────────
    let chip_tpl = PluginUiV2Node::new("box")
        .padding("9,3")
        .radius(6.0)
        .cursor("hand")
        .bind(
            "background",
            PluginUiV2Binding::expr("$item.active ? '#2B579A' : 'transparent'"),
        )
        .on("click", "word_page_jump_chip")
        .local_on(
            "click",
            vec![PluginLocalAction::set_from("clickedPage", "$item.index")],
        )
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
    .visible(PluginUiV2Binding::expr("viewMode != 'scroll'"));

    let dock_children = vec![header.dock("top"), footer.dock("bottom"), content_row];

    PluginSurfaceV2Schema::new("office-word", &doc.title)
        .presentation("tab")
        .size(1140, 760)
        .send_data_keys(SEND_KEYS)
        .data("surfaceMode", json!("full"))
        .data("activePage", json!(safe_page))
        .data("activePageNum", json!(safe_page + 1))
        .data("activeTocId", json!(initial_toc_id))
        .data("pageCount", json!(total_pages))
        .data("pageWordCount", json!(cur.word_count))
        .data("totalWords", json!(doc.total_words))
        .data("viewMode", json!(view_mode))
        .data("density", json!(doc.density))
        .data("showOutline", json!(show_outline && !toc_items.is_empty()))
        .data("tocCount", json!(toc_items.len()))
        .data("toc", Value::Array(toc_items))
        .data("pageChips", Value::Array(page_chips))
        .data("pageMarkdown", json!(cur_md))
        .data("scrollPages", Value::Array(scroll_items))
        .data("scrollWindowStart", json!(scroll_start))
        .data("scrollTargetId", json!(format!("sp-{safe_page}")))
        .data("scrollSeq", json!(0))
        .data(
            "scrollWindowLabel",
            json!(format!("当前显示第 {}–{} 页 / 共 {} 页", scroll_start + 1, scroll_end, total_pages)),
        )
        .data("hasPrevScrollWindow", json!(has_prev_window))
        .data("hasNextScrollWindow", json!(has_next_window))
        .data("pageImagePath", json!(page_image_path))
        .data("pageZoom", json!(1.0))
        .data("pageResetSeq", json!(0))
        .data("jumpPageText", json!((safe_page + 1).to_string()))
        .data("clickedPage", json!(safe_page))
        .shortcut(PluginSurfaceShortcut::action("ArrowLeft", "word_prev"))
        .shortcut(PluginSurfaceShortcut::action("ArrowRight", "word_next"))
        .root(ui_v2::pane(vec![ui_v2::dock(dock_children)]))
}

pub fn build_scroll_window_items(
    doc: &ParsedWordDocument,
    images: &BTreeMap<String, CachedImageRef>,
    focus_page: usize,
) -> (usize, usize, Vec<Value>) {
    let total = doc.pages.len().max(1);
    let safe = focus_page.min(total - 1);
    let start = if total <= SCROLL_WINDOW_PAGES {
        0
    } else {
        (safe / SCROLL_WINDOW_PAGES) * SCROLL_WINDOW_PAGES
    };
    let end = (start + SCROLL_WINDOW_PAGES).min(total);
    let mut approx_b64_budget = 650 * 1024usize;
    let items: Vec<Value> = (start..end)
        .map(|i| {
            let p = &doc.pages[i];
            let inline_ok = approx_b64_budget > 64 * 1024;
            let md = materialize_page_markdown(&p.markdown, images, inline_ok);
            if md.contains("data:image/") {
                approx_b64_budget = approx_b64_budget.saturating_sub(md.len());
            }
            json!({
                "id": format!("sp-{i}"),
                "index": i,
                "pageNum": i + 1,
                "totalPages": total,
                "wordCount": p.word_count,
                "markdown": md,
            })
        })
        .collect();
    (start, end, items)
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
                "id": format!("page:{i}"),
                "index": i,
                "label": (i + 1).to_string(),
                "active": i == safe,
            })
        })
        .collect()
}
