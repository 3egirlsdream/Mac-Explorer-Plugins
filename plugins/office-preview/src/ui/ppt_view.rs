use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};

use crate::canvas_theme::PPT_ORANGE;
use crate::ppt_engine::ParsedPresentation;
use crate::ui::common::{format_badge, meta_text_bound};

const SEND_KEYS: &[&str] = &["activeSlide", "showNotes", "slideZoom", "slideResetSeq", "surfaceMode"];

pub fn build_ppt_surface(
    pres: &ParsedPresentation,
    active_slide: usize,
    thumb_paths: &[String],
    stage_image_path: &str,
) -> PluginSurfaceV2Schema {
    build_ppt_surface_with_mode(pres, active_slide, thumb_paths, stage_image_path, false)
}

pub fn build_ppt_surface_with_mode(
    pres: &ParsedPresentation,
    active_slide: usize,
    thumb_paths: &[String],
    stage_image_path: &str,
    compact: bool,
) -> PluginSurfaceV2Schema {
    let total = pres.slides.len();
    let safe_idx = active_slide.min(total.saturating_sub(1));
    let current = &pres.slides[safe_idx];

    let thumbs: Vec<Value> = pres
        .slides
        .iter()
        .enumerate()
        .map(|(i, s)| {
            json!({
                "id": i.to_string(),
                "index": i,
                "num": i + 1,
                "title": s.title,
                "hasNotes": !s.notes.is_empty(),
                "thumbPath": thumb_paths.get(i).cloned().unwrap_or_default(),
            })
        })
        .collect();

    if compact {
        let mini_bar = ui_v2::pane_footer(vec![ui_v2::flex_row(
            6.0,
            vec![
                ui_v2::button("‹", "ghost", "ppt_prev")
                    .prop("size", json!("compact"))
                    .enabled(PluginUiV2Binding::gt("activeSlide", 0.0)),
                ui_v2::text_bind(PluginUiV2Binding::template("{activeSlideNum} / {slideCount}"))
                    .font_size(11.5)
                    .color("TextMutedBrush")
                    .text_align("center")
                    .grow(1.0),
                ui_v2::button("›", "ghost", "ppt_next")
                    .prop("size", json!("compact"))
                    .enabled(PluginUiV2Binding::expr("activeSlide + 1 < slideCount")),
            ],
        )])
        .padding("6,4");

        let compact_stage = ui_v2::box_node(vec![ui_v2::image_path(
            "contain",
            PluginUiV2Binding::path("stageImagePath"),
        )])
        .bg("SurfaceMutedBrush")
        .padding("6")
        .grow(1.0);

        return PluginSurfaceV2Schema::new("office-ppt", &pres.title)
            .presentation("tab")
            .send_data_keys(SEND_KEYS)
            .data("surfaceMode", json!("compact"))
            .data("activeSlide", json!(safe_idx))
            .data("activeSlideNum", json!(safe_idx + 1))
            .data("slideCount", json!(total))
            .data("stageImagePath", json!(stage_image_path))
            .data("showNotes", json!(false))
            .data("slideZoom", json!(1.0))
            .data("slideResetSeq", json!(0))
            .root(ui_v2::pane(vec![ui_v2::dock(vec![mini_bar.dock("bottom"), compact_stage])]));
    }

    // ── Header toolbar ───────────────────────────────────────────────────────
    let header = ui_v2::pane_header(vec![ui_v2::flex_row(
        8.0,
        vec![
            format_badge(&pres.format_badge, PPT_ORANGE),
            ui_v2::text(&pres.title)
                .font_size(13.5)
                .font_weight("semibold")
                .max_lines(1)
                .grow(1.0),
            ui_v2::box_node(vec![
                ui_v2::text(&pres.aspect_label)
                    .font_size(11.0)
                    .font_weight("semibold")
                    .color("TextSecondaryBrush"),
            ])
            .bg("SurfaceMutedBrush")
            .radius(5.0)
            .padding("7,2"),
            meta_text_bound(PluginUiV2Binding::template("{activeSlideNum} / {slideCount}")),
            ui_v2::divider(true).height(16.0),
            ui_v2::local_button(
                "−",
                "ghost",
                vec![PluginLocalAction::set(
                    "slideZoom",
                    json!(0.85),
                )],
            )
            .tooltip("缩小")
            .on("click", "ppt_zoom_out"),
            ui_v2::text_bind(PluginUiV2Binding::expr("concat(string(round(slideZoom * 100)), '%')"))
                .font_size(11.5)
                .color("TextMutedBrush")
                .width(42.0)
                .text_align("center"),
            ui_v2::button("+", "ghost", "ppt_zoom_in")
                .prop("size", json!("compact"))
                .tooltip("放大"),
            ui_v2::local_button(
                "适配",
                "ghost",
                vec![
                    PluginLocalAction::set("slideZoom", json!(1.0)),
                    PluginLocalAction::increment("slideResetSeq", 1.0),
                ],
            )
            .prop("size", json!("compact")),
            ui_v2::local_button(
                "备注",
                "secondary",
                vec![PluginLocalAction::toggle("showNotes")],
            )
            .prop("size", json!("compact")),
        ],
    )])
    .padding("12,8");

    // ── Left thumbnail rail (PowerPoint-style slide sorter) ──────────────────
    let thumb_card = PluginUiV2Node::new("box")
        .padding("6")
        .radius(8.0)
        .cursor("hand")
        .bind(
            "background",
            PluginUiV2Binding::expr("$item.index == activeSlide ? 'InteractionSelectedBrush' : 'transparent'"),
        )
        .bind(
            "borderColor",
            PluginUiV2Binding::expr("$item.index == activeSlide ? '#D24726' : 'WorkspaceDividerBrush'"),
        )
        .prop("borderWidth", json!(1.5))
        .on("click", "ppt_select_slide")
        .prop("payload", json!({ "slideIndex": { "$bind": "$item.index" } }))
        .children(vec![ui_v2::row(
            6.0,
            vec![
                ui_v2::text_bind(PluginUiV2Binding::path("$item.num"))
                    .font_size(11.0)
                    .width(20.0)
                    .text_align("right")
                    .align_v("start")
                    .bind(
                        "color",
                        PluginUiV2Binding::expr("$item.index == activeSlide ? '#D24726' : 'TextMutedBrush'"),
                    )
                    .bind(
                        "fontWeight",
                        PluginUiV2Binding::expr("$item.index == activeSlide ? 'bold' : 'regular'"),
                    ),
                ui_v2::column(
                    3.0,
                    vec![
                        ui_v2::image_path("cover", PluginUiV2Binding::path("$item.thumbPath"))
                            .width(146.0)
                            .height(82.0)
                            .radius(4.0)
                            .shadow("sm"),
                        ui_v2::text_bind(PluginUiV2Binding::path("$item.title"))
                            .font_size(10.5)
                            .color("TextMutedBrush")
                            .max_lines(1),
                    ],
                )
                .grow(1.0),
            ],
        )]);

    let thumb_rail = ui_v2::pane(vec![ui_v2::dock(vec![
        ui_v2::box_node(vec![ui_v2::text(&format!("幻灯片（{total}）"))
            .font_size(11.5)
            .font_weight("semibold")
            .color("TextMutedBrush")])
        .padding("12,8")
        .dock("top"),
        ui_v2::scroll(vec![
            PluginUiV2Node::new("repeat")
                .prop("layout", json!("column"))
                .prop("gap", json!(8.0))
                .prop("keyField", json!("id"))
                .bind("items", PluginUiV2Binding::path("slides"))
                .template(thumb_card)
                .padding("8,4,8,12"),
        ]),
    ])])
    .min_width(156.0);

    // ── Center slide stage + bottom speaker notes ────────────────────────────
    let stage_controls = ui_v2::card("6,3", vec![ui_v2::row(
        8.0,
        vec![
            ui_v2::button("‹ 上一页", "ghost", "ppt_prev")
                .prop("size", json!("compact"))
                .enabled(PluginUiV2Binding::gt("activeSlide", 0.0)),
            ui_v2::text_bind(PluginUiV2Binding::template("{activeSlideNum} / {slideCount}"))
                .font_size(12.0)
                .font_weight("medium")
                .min_width(56.0)
                .text_align("center"),
            ui_v2::button("下一页 ›", "ghost", "ppt_next")
                .prop("size", json!("compact"))
                .enabled(PluginUiV2Binding::expr("activeSlide + 1 < slideCount")),
        ],
    )])
    .radius(10.0)
    .shadow("sm")
    .align_h("center")
    .margin("0,8,0,0");

    let stage_area = ui_v2::box_node(vec![ui_v2::dock(vec![
        stage_controls.dock("bottom"),
        ui_v2::zoom_viewport(
            "slideZoom",
            "slideResetSeq",
            vec![ui_v2::image_path("contain", PluginUiV2Binding::path("stageImagePath"))
                .radius(6.0)
                .shadow("surface")],
        ),
    ])])
    .bg("SurfaceMutedBrush")
    .padding("20,16")
    .grow(1.0);

    let notes_drawer = ui_v2::card("12,8", vec![ui_v2::column(
        4.0,
        vec![
            ui_v2::flex_row(
                6.0,
                vec![
                    ui_v2::text("演讲者备注")
                        .font_size(11.5)
                        .font_weight("semibold")
                        .color("TextMutedBrush"),
                    ui_v2::badge("有备注", "warning")
                        .visible(PluginUiV2Binding::not_empty("currentNotes"))
                        .font_size(10.0),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::local_button(
                        "收起",
                        "ghost",
                        vec![PluginLocalAction::set("showNotes", json!(false))],
                    )
                    .prop("size", json!("compact")),
                ],
            ),
            ui_v2::scroll(vec![
                ui_v2::text_bind(PluginUiV2Binding::expr(
                    "len(currentNotes) > 0 ? currentNotes : '当前幻灯片无演讲者备注'",
                ))
                .font_size(12.5)
                .color("TextSecondaryBrush")
                .wrap_text(true)
                .selectable(true),
            ])
            .max_height(88.0),
        ],
    )])
    .margin("12,0,12,8")
    .shadow("sm")
    .radius(10.0)
    .visible(PluginUiV2Binding::path("showNotes"));

    let center_pane = ui_v2::dock(vec![notes_drawer.dock("bottom"), stage_area]);

    let split = ui_v2::workspace_split(&["216", "*"], &[176.0, 360.0], vec![thumb_rail, center_pane]);

    let footer = ui_v2::pane_footer(vec![ui_v2::flex_row(
        8.0,
        vec![
            meta_text_bound(PluginUiV2Binding::template(
                "第 {activeSlideNum} / {slideCount} 页  ·  主题: {themeName}",
            ))
            .grow(1.0),
            ui_v2::text("方向键翻页  ·  1–9 快速跳转")
                .font_size(11.5)
                .color("TextMutedBrush"),
        ],
    )])
    .padding("12,6");

    let warning_banner = if !pres.warnings.is_empty() {
        Some(ui_v2::banner("info", "提示", &pres.warnings[0]).margin("10,4,10,0"))
    } else {
        None
    };

    let mut dock_children = vec![header.dock("top")];
    if let Some(b) = warning_banner {
        dock_children.push(b.dock("top"));
    }
    dock_children.push(footer.dock("bottom"));
    dock_children.push(split);

    let mut schema = PluginSurfaceV2Schema::new("office-ppt", &pres.title)
        .presentation("tab")
        .size(1180, 740)
        .send_data_keys(SEND_KEYS)
        .data("surfaceMode", json!("full"))
        .data("activeSlide", json!(safe_idx))
        .data("activeSlideNum", json!(safe_idx + 1))
        .data("slideCount", json!(total))
        .data("themeName", json!(pres.theme_name))
        .data("slides", Value::Array(thumbs))
        .data("stageImagePath", json!(stage_image_path))
        .data("currentNotes", json!(current.notes))
        .data("showNotes", json!(!current.notes.is_empty()))
        .data("slideZoom", json!(1.0))
        .data("slideResetSeq", json!(0))
        .shortcut(PluginSurfaceShortcut::action("ArrowLeft", "ppt_prev"))
        .shortcut(PluginSurfaceShortcut::action("ArrowUp", "ppt_prev"))
        .shortcut(PluginSurfaceShortcut::action("ArrowRight", "ppt_next"))
        .shortcut(PluginSurfaceShortcut::action("ArrowDown", "ppt_next"))
        .root(ui_v2::pane(vec![ui_v2::dock(dock_children)]));

    for d in 1..=9 {
        schema = schema.shortcut(PluginSurfaceShortcut::action(&format!("D{d}"), &format!("ppt_jump_{d}")));
    }
    schema
}
