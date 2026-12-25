//! A2UI v2 declarative UI builders for the 3-pane TODO workspace.
//! Matches Mac Explorer's RadiusMd (7px) rounded-rectangle tags, calm flat surfaces,
//! dynamic Light/Dark theme brushes, compact macOS Settings rows, and transparent Skia charts.

use crate::charts;
use crate::date;
use crate::model::{PluginSettings, Priority, Task, TaskStatus, TodoState};
use crate::nlp;
use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Matches `RadiusMd` in `ThemeTokens.axaml`.
pub const TAG_RADIUS: f64 = 7.0;

pub const SEND_DATA_KEYS: &[&str] = &[
    "searchQuery",
    "quickAddText",
    "editTitle",
    "editNotes",
    "editScheduled",
    "editDue",
    "editTime",
    "editEstimate",
    "editListId",
    "editPriority",
    "editRecurrence",
    "editTimeHour",
    "editTimeMinute",
    "newSubtaskText",
    "newTagText",
    "sortMode",
    "layoutMode",
    "activeView",
    "ioMode",
    "ioImportText",
    "qaTitle",
    "qaListId",
    "qaPriority",
    "qaDate",
    "qaHour",
    "qaMinute",
    "qaNotes",
    "renderedDay",
    "renderedDoneToday",
    "renderedDailyGoal",
    "renderedInspectorTaskId",
    "renderedRev",
];

pub fn build_workspace_surface(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
    search_query: &str,
    quick_add_text: &str,
    status_hint: Option<&str>,
) -> PluginSurfaceV2Schema {
    let dm = build_workspace_data_model(state, settings, today_days, search_query, quick_add_text);
    let root = build_workspace_root(state, settings, today_days, search_query, quick_add_text);

    // Keep tab title concise ("待办清单") like sibling tabs ("文稿", "设置").
    let mut schema = PluginSurfaceV2Schema::new("workspace", "待办清单")
        .icon("check")
        .presentation("tab")
        .hide_header(true)
        .content_padding("0")
        .refresh_interval(3)
        .send_data_keys(SEND_DATA_KEYS)
        .data_map(dm)
        .shortcuts(vec![
            PluginSurfaceShortcut::action("N", "focus_quick_add").with_modifiers(&["Meta"]),
            PluginSurfaceShortcut::action("K", "focus_search").with_modifiers(&["Meta"]),
            PluginSurfaceShortcut::action("F", "focus_search").with_modifiers(&["Meta"]),
            PluginSurfaceShortcut::action("Z", "undo").with_modifiers(&["Meta"]),
            PluginSurfaceShortcut::action("R", "refresh").with_modifiers(&["Meta"]),
            PluginSurfaceShortcut::action("D1", "nav_inbox").with_modifiers(&["Meta"]),
            PluginSurfaceShortcut::action("D2", "nav_today").with_modifiers(&["Meta"]),
            PluginSurfaceShortcut::action("D3", "nav_upcoming").with_modifiers(&["Meta"]),
            PluginSurfaceShortcut::action("D4", "nav_starred").with_modifiers(&["Meta"]),
            PluginSurfaceShortcut::action("D5", "nav_insights").with_modifiers(&["Meta"]),
        ])
        .root(root);

    if let Some(hint) = status_hint {
        schema.status_text = Some(hint.to_string());
    }
    schema
}

pub fn build_workspace_data_model(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
    search_query: &str,
    quick_add_text: &str,
) -> BTreeMap<String, Value> {
    let mut dm = BTreeMap::new();
    dm.insert("activeView".into(), json!(state.prefs.active_view));
    dm.insert("layoutMode".into(), json!(state.prefs.layout_mode));
    dm.insert("sortMode".into(), json!(state.prefs.sort_mode));
    dm.insert("searchQuery".into(), json!(search_query));
    dm.insert("quickAddText".into(), json!(quick_add_text));
    dm.insert("newSubtaskText".into(), json!(""));
    dm.insert("newTagText".into(), json!(""));
    dm.insert("todayDays".into(), json!(today_days));
    dm.insert("renderedDay".into(), json!(today_days));
    let done_today = state.completed_count_on(today_days, settings.utc_offset_hours);
    dm.insert("renderedDoneToday".into(), json!(done_today));
    dm.insert("renderedDailyGoal".into(), json!(settings.daily_goal.max(1)));
    let cur_inspector_tid = state
        .tasks
        .iter()
        .find(|t| t.id == state.prefs.selected_task_id)
        .map(|t| t.id.as_str())
        .unwrap_or("");
    dm.insert("renderedInspectorTaskId".into(), json!(cur_inspector_tid));
    dm.insert("renderedRev".into(), json!(crate::model::current_rev()));
    dm.extend(build_inspector_data_model(state));
    dm
}

/// Data model subset that only feeds the right inspector pane.
pub fn build_inspector_data_model(state: &TodoState) -> BTreeMap<String, Value> {
    let mut dm = BTreeMap::new();
    dm.insert("newSubtaskText".into(), json!(""));
    dm.insert("newTagText".into(), json!(""));
    if let Some(task) = state.tasks.iter().find(|t| t.id == state.prefs.selected_task_id) {
        dm.insert("editTitle".into(), json!(task.title));
        dm.insert("editNotes".into(), json!(task.notes));
        dm.insert("editScheduled".into(), json!(task.scheduled_date.clone().unwrap_or_default()));
        dm.insert("editDue".into(), json!(task.due_date.clone().unwrap_or_default()));
        dm.insert("editTime".into(), json!(task.due_time.clone().unwrap_or_default()));
        dm.insert(
            "editEstimate".into(),
            json!(task.estimate_minutes.map(|v| v as f64).unwrap_or(0.0)),
        );
        dm.insert("editListId".into(), json!(task.list_id));
        dm.insert("editPriority".into(), json!(task.priority.as_str()));
        dm.insert("editRecurrence".into(), json!(task.recurrence));
        dm.insert("inspectorStatus".into(), json!(task.status.as_str()));
        let (hh, mm) = split_hhmm(task.due_time.as_deref());
        dm.insert("editTimeHour".into(), json!(hh));
        dm.insert("editTimeMinute".into(), json!(mm));
    } else {
        dm.insert("editTitle".into(), json!(""));
        dm.insert("editNotes".into(), json!(""));
        dm.insert("editScheduled".into(), json!(""));
        dm.insert("editDue".into(), json!(""));
        dm.insert("editTime".into(), json!(""));
        dm.insert("editEstimate".into(), json!(0.0));
        dm.insert("editListId".into(), json!("inbox"));
        dm.insert("editPriority".into(), json!("p4"));
        dm.insert("editRecurrence".into(), json!(""));
        dm.insert("inspectorStatus".into(), json!("todo"));
        dm.insert("editTimeHour".into(), json!(""));
        dm.insert("editTimeMinute".into(), json!("00"));
    }
    dm
}

pub fn build_workspace_root(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
    search_query: &str,
    quick_add_text: &str,
) -> PluginUiV2Node {
    let left_rail = build_left_rail(state, settings, today_days);
    let center = build_center_pane(state, settings, today_days, search_query, quick_add_text);
    let right = build_inspector_pane(state, settings, today_days);

    ui_v2::workspace_split(
        &["220", "*", "320"],
        &[184.0, 380.0, 280.0],
        vec![left_rail, center, right],
    )
    .bg("WorkspaceContentBrush")
}

// ── Reusable RadiusMd (7px) Rounded-Rectangle Tags & Badges ──────────────────

pub fn rounded_badge(text: &str, tone: &str, icon_name: Option<&str>) -> PluginUiV2Node {
    let (bg, fg) = match tone {
        "accent" => ("InteractionSelectedBrush", "AccentBrush"),
        "success" => ("GitSuccessBgBrush", "SuccessBrush"),
        "warning" => ("GitWarningBgBrush", "WarningBrush"),
        "danger" | "error" => ("GitDangerBgBrush", "DangerBrush"),
        _ => ("SurfaceMutedBrush", "TextSecondaryBrush"),
    };
    let mut inner = Vec::new();
    if let Some(ic) = icon_name {
        inner.push(ui_v2::icon(ic, 10.5).color(fg).align_v("center"));
    }
    inner.push(
        ui_v2::text_variant(text, "caption")
            .font_size(11.0)
            .font_weight("medium")
            .color(fg)
            .align_v("center"),
    );
    ui_v2::box_node(vec![ui_v2::row(4.0, inner)])
        .padding("7,2.5")
        .radius(TAG_RADIUS)
        .bg(bg)
        .align_v("center")
}

fn count_tag(count: usize, tone: &str) -> PluginUiV2Node {
    let (bg, fg) = match tone {
        "danger" => ("GitDangerBgBrush", "DangerBrush"),
        "accent" => ("InteractionSelectedBrush", "AccentBrush"),
        "success" => ("GitSuccessBgBrush", "SuccessBrush"),
        "warning" => ("GitWarningBgBrush", "WarningBrush"),
        _ => ("SurfaceMutedBrush", "TextMutedBrush"),
    };
    ui_v2::box_node(vec![ui_v2::text_variant(&count.to_string(), "caption")
        .font_size(10.5)
        .font_weight("semibold")
        .color(fg)
        .align_h("center")
        .align_v("center")])
    .min_width(18.0)
    .padding("5,1.5")
    .radius(TAG_RADIUS)
    .bg(bg)
    .align_v("center")
}

fn rounded_filter_tag(
    label: &str,
    count: Option<usize>,
    active: bool,
    payload: Value,
    action_id: &str,
) -> PluginUiV2Node {
    let bg = if active { "InteractionSelectedBrush" } else { "SurfaceMutedBrush" };
    let fg = if active { "AccentBrush" } else { "TextSecondaryBrush" };
    let mut parts = vec![ui_v2::text_variant(label, "caption")
        .font_size(11.5)
        .font_weight(if active { "semibold" } else { "medium" })
        .color(fg)
        .align_v("center")];
    if let Some(c) = count {
        parts.push(
            ui_v2::text_variant(&c.to_string(), "caption")
                .font_size(10.5)
                .color(if active { "AccentBrush" } else { "TextMutedBrush" })
                .align_v("center"),
        );
    }
    ui_v2::box_node(vec![ui_v2::row(4.0, parts)])
        .padding("8,4")
        .radius(TAG_RADIUS)
        .bg(bg)
        .hover_bg("InteractionHoverBrush")
        .prop("payload", payload)
        .on("click", action_id)
}

fn removable_rounded_tag(label: &str, remove_action: &str, payload: Value) -> PluginUiV2Node {
    ui_v2::box_node(vec![ui_v2::row(
        3.0,
        vec![
            ui_v2::text_variant(label, "caption")
                .font_size(11.5)
                .font_weight("medium")
                .color("TextSecondaryBrush")
                .align_v("center"),
            ui_v2::icon_button("close", "移除", remove_action)
                .prop("payload", payload)
                .width(16.0)
                .height(16.0)
                .align_v("center"),
        ],
    )])
    .padding("8,2.5,3,2.5")
    .radius(TAG_RADIUS)
    .bg("SurfaceMutedBrush")
    .align_v("center")
}

// ── Left Navigation Rail ─────────────────────────────────────────────────────

fn build_left_rail(state: &TodoState, settings: &PluginSettings, today_days: i64) -> PluginUiV2Node {
    let brand_header = ui_v2::pane_header(vec![build_rail_brand(state, settings, today_days)]);
    let footer = ui_v2::pane_footer(vec![build_rail_footer(state)]);
    let search_box = ui_v2::search_input("搜索待办 (⌘K)…", "searchQuery")
        .id("search_input")
        .debounce_ms(180)
        .on("change", "search_change")
        .margin("0,0,4,0");
    let nav_slot = build_rail_nav(state, today_days);

    ui_v2::pane(vec![ui_v2::dock(vec![
        brand_header.dock("top"),
        footer.dock("bottom"),
        ui_v2::scroll(vec![ui_v2::column(6.0, vec![search_box, nav_slot]).padding("10,8,10,12")]),
    ])])
    .bg("WorkspaceSurfaceBrush")
}

/// Patchable left-rail header with the SVG progress ring. Only patch when `(done_today, goal)` changes!
pub fn build_rail_brand(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
) -> PluginUiV2Node {
    let done_today = state.completed_count_on(today_days, settings.utc_offset_hours);
    let goal = settings.daily_goal.max(1) as usize;
    let ratio = (done_today as f64 / goal as f64).clamp(0.0, 1.0);
    let ring_color = if ratio >= 1.0 { "#34C759" } else { "#007AFF" };
    let ring_svg = charts::progress_ring_svg(36, ratio, 3.4, ring_color);

    ui_v2::grid(
        Some("Auto,*,Auto"),
        None,
        vec![
            ui_v2::overlay(vec![
                ui_v2::canvas(
                    36,
                    36,
                    "#00000000",
                    vec![json!({
                        "type": "svg",
                        "x": 0, "y": 0, "width": 36, "height": 36,
                        "svgText": ring_svg
                    })],
                )
                .width(36.0)
                .height(36.0),
                ui_v2::text_variant(&format!("{done_today}"), "caption")
                    .font_size(11.0)
                    .font_weight("semibold")
                    .color("TextPrimaryBrush")
                    .align_h("center")
                    .align_v("center"),
            ])
            .width(36.0)
            .height(36.0)
            .col(0),
            ui_v2::column(
                1.0,
                vec![
                    ui_v2::text_variant("待办清单", "title").font_size(13.5),
                    ui_v2::text_variant(&format!("今日目标 {done_today}/{goal}"), "caption")
                        .font_size(11.0),
                ],
            )
            .margin("8,0,0,0")
            .align_v("center")
            .col(1),
            ui_v2::icon_button("plus", "新建待办 (⌘N)", "focus_quick_add")
                .width(26.0)
                .height(26.0)
                .align_v("center")
                .col(2),
        ],
    )
    .padding("12,10,10,10")
    .id("rail_brand_slot")
}

/// Patchable left-rail navigation lists and tag filters (keeps `search_input` and `rail_brand_slot` untouched).
pub fn build_rail_nav(state: &TodoState, today_days: i64) -> PluginUiV2Node {

    let c_inbox = state.tasks.iter().filter(|t| TodoState::view_matches(t, "inbox", today_days)).count();
    let c_today = state.tasks.iter().filter(|t| TodoState::view_matches(t, "today", today_days)).count();
    let c_overdue = state.tasks.iter().filter(|t| t.is_overdue(today_days)).count();
    let c_upcoming = state.tasks.iter().filter(|t| TodoState::view_matches(t, "upcoming", today_days)).count();
    let c_starred = state.tasks.iter().filter(|t| TodoState::view_matches(t, "starred", today_days)).count();
    let c_anytime = state.tasks.iter().filter(|t| TodoState::view_matches(t, "anytime", today_days)).count();
    let c_done = state.tasks.iter().filter(|t| t.status.is_done()).count();

    let smart_items = vec![
        nav_row("inbox", "收集箱", "download", c_inbox, "neutral", &state.prefs.active_view, "#64748B"),
        nav_row(
            "today",
            "今天",
            "check",
            c_today,
            if c_overdue > 0 { "danger" } else { "accent" },
            &state.prefs.active_view,
            "#007AFF",
        ),
        nav_row("upcoming", "即将到来", "history", c_upcoming, "neutral", &state.prefs.active_view, "#FF9F0A"),
        nav_row("starred", "重要置顶", "pin", c_starred, "warning", &state.prefs.active_view, "#FF9F0A"),
        nav_row("anytime", "随时待做", "folder", c_anytime, "neutral", &state.prefs.active_view, "#5856D6"),
        nav_row("done", "已完成", "resolve", c_done, "success", &state.prefs.active_view, "#34C759"),
        nav_row("insights", "统计复盘", "table", 0, "neutral", &state.prefs.active_view, "#AF52DE"),
    ];

    let mut list_rows: Vec<PluginUiV2Node> = Vec::new();
    for list in &state.lists {
        let key = format!("list:{}", list.id);
        let active_cnt = state
            .tasks
            .iter()
            .filter(|t| t.list_id == list.id && !t.status.is_done())
            .count();
        let total_cnt = state.tasks.iter().filter(|t| t.list_id == list.id).count();
        let done_cnt = total_cnt.saturating_sub(active_cnt);
        let is_selected = state.prefs.active_view == key;
        let bg = if is_selected { "InteractionSelectedBrush" } else { "#00000000" };

        let bar = native_progress_bar(done_cnt, total_cnt, &list.color, 3.0);
        let dot = ui_v2::box_node(vec![])
            .width(8.0)
            .height(8.0)
            .radius(999.0)
            .bg(list.color.clone())
            .align_v("center");

        let mut row_children = vec![
            dot.col(0),
            ui_v2::column(
                3.0,
                vec![
                    ui_v2::text_variant(&list.name, "body")
                        .font_size(12.5)
                        .font_weight(if is_selected { "semibold" } else { "regular" })
                        .max_lines(1),
                    bar,
                ],
            )
            .margin("8,0,6,0")
            .col(1),
        ];
        if active_cnt > 0 {
            row_children.push(
                ui_v2::text_variant(&active_cnt.to_string(), "caption")
                    .font_size(11.0)
                    .color("TextMutedBrush")
                    .align_v("center")
                    .col(2),
            );
        }

        list_rows.push(
            ui_v2::box_node(vec![ui_v2::grid(Some("Auto,*,Auto"), None, row_children)])
                .padding("10,6")
                .radius(TAG_RADIUS)
                .bg(bg)
                .hover_bg("InteractionHoverBrush")
                .prop("payload", json!({ "view": key }))
                .on("click", "select_view"),
        );
    }

    let lists_header = ui_v2::grid(
        Some("*,Auto"),
        None,
        vec![
            ui_v2::text_variant("我的清单", "section")
                .font_size(11.0)
                .color("TextMutedBrush")
                .align_v("center")
                .margin("8,0,0,0")
                .col(0),
            ui_v2::icon_button("plus", "新建清单", "open_create_list")
                .width(22.0)
                .height(22.0)
                .col(1),
        ],
    );

    let tags = state.all_tags();
    let mut rail_sections = vec![
        ui_v2::column(2.0, smart_items),
        ui_v2::divider(false).margin("4,8"),
        lists_header,
        ui_v2::column(2.0, list_rows),
    ];

    if !tags.is_empty() {
        let mut tag_chips = Vec::new();
        for (tag, cnt) in tags.iter().take(12) {
            let active = state.prefs.filter_tag == *tag;
            tag_chips.push(rounded_filter_tag(
                &format!("#{tag}"),
                Some(*cnt),
                active,
                json!({ "tag": tag }),
                "toggle_tag_filter",
            ));
        }
        rail_sections.push(ui_v2::divider(false).margin("4,8"));
        rail_sections.push(
            ui_v2::text_variant("标签筛选", "section")
                .font_size(11.0)
                .color("TextMutedBrush")
                .margin("8,0,4,0"),
        );
        rail_sections.push(ui_v2::wrap(5.0, tag_chips));
    }

    ui_v2::column(6.0, rail_sections).id("rail_nav_slot")
}

/// Patchable left-rail footer holding IO, settings, and undo actions.
pub fn build_rail_footer(state: &TodoState) -> PluginUiV2Node {
    let undo_label = state
        .undo_stack
        .last()
        .map(|u| format!("撤销：{} (⌘Z)", u.label))
        .unwrap_or_else(|| "无可撤销操作".into());
    let can_undo = !state.undo_stack.is_empty();

    ui_v2::grid(
        Some("Auto,Auto,*,Auto"),
        None,
        vec![
            ui_v2::icon_button("save", "导入 / 导出 Markdown 与 JSON", "open_io_dialog")
                .width(28.0)
                .height(26.0)
                .col(0),
            ui_v2::icon_button("settings", "插件设置", "open_settings")
                .width(28.0)
                .height(26.0)
                .col(1),
            ui_v2::icon_button("undo", &undo_label, "undo")
                .width(28.0)
                .height(26.0)
                .enabled(PluginUiV2Binding::expr(if can_undo { "true" } else { "false" }))
                .col(3),
        ],
    )
    .padding("8,6")
    .id("rail_footer_slot")
}

fn nav_row(
    view_key: &str,
    label: &str,
    icon_name: &str,
    count: usize,
    badge_tone: &str,
    active_view: &str,
    icon_color: &str,
) -> PluginUiV2Node {
    let is_selected = active_view == view_key;
    let bg = if is_selected { "InteractionSelectedBrush" } else { "#00000000" };
    let mut children = vec![
        ui_v2::icon(icon_name, 14.0)
            .color(if is_selected { "AccentBrush" } else { icon_color })
            .align_v("center")
            .col(0),
        ui_v2::text_variant(label, "body")
            .font_size(12.5)
            .font_weight(if is_selected { "semibold" } else { "regular" })
            .margin("8,0,6,0")
            .col(1),
    ];
    if count > 0 {
        if badge_tone == "danger" {
            children.push(count_tag(count, "danger").col(2));
        } else {
            children.push(
                ui_v2::text_variant(&count.to_string(), "caption")
                    .font_size(11.0)
                    .color(if is_selected { "AccentBrush" } else { "TextMutedBrush" })
                    .align_v("center")
                    .col(2),
            );
        }
    }

    ui_v2::box_node(vec![ui_v2::grid(Some("Auto,*,Auto"), None, children)])
        .padding("10,6")
        .radius(TAG_RADIUS)
        .bg(bg)
        .hover_bg("InteractionHoverBrush")
        .prop("payload", json!({ "view": view_key }))
        .on("click", "select_view")
}

// ── Center Workspace Pane ────────────────────────────────────────────────────

fn build_center_pane(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
    search_query: &str,
    quick_add_text: &str,
) -> PluginUiV2Node {
    let header = ui_v2::pane_header(vec![build_center_header(state, settings, today_days, search_query)]);
    let top_slot = build_center_top(state, today_days, search_query, quick_add_text);
    let body_content = build_center_body(state, settings, today_days, search_query);

    ui_v2::pane(vec![ui_v2::dock(vec![
        header.dock("top"),
        ui_v2::scroll(vec![ui_v2::column(12.0, vec![top_slot, body_content]).padding("18,12,18,24")]),
    ])])
    .bg("WorkspaceContentBrush")
}

/// Patchable center header (title, count subtitle, layout switcher, sort select).
pub fn build_center_header(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
    search_query: &str,
) -> PluginUiV2Node {
    let (title, icon_name, custom_list_id) = view_header_meta(state);
    let filtered = collect_filtered_tasks(state, settings, today_days, search_query);
    let active_cnt = filtered.iter().filter(|t| !t.status.is_done()).count();
    let (_, m, d) = date::civil_from_days(today_days);
    let short_day = format!("{m}/{d} {}", date::weekday_cn(date::iso_weekday(today_days)));
    let subtitle = if state.prefs.active_view == "insights" {
        format!("{short_day} · 目标{}", settings.daily_goal)
    } else if state.prefs.active_view == "done" {
        format!("共{}项", filtered.len())
    } else {
        format!("{short_day} · {active_cnt}项")
    };

    let mut header_right: Vec<PluginUiV2Node> = Vec::new();
    if let Some(lid) = custom_list_id {
        header_right.push(
            ui_v2::icon_button("settings", "编辑或重命名此清单", "open_edit_list")
                .prop("payload", json!({ "listId": lid }))
                .width(26.0)
                .height(26.0),
        );
        header_right.push(
            ui_v2::icon_button("trash", "删除此清单（任务移入收集箱）", "confirm_delete_list")
                .prop("payload", json!({ "listId": lid }))
                .width(26.0)
                .height(26.0),
        );
    }
    if state.prefs.active_view != "insights" {
        header_right.push(
            ui_v2::segmented(
                vec![
                    ui_option("list", "清单"),
                    ui_option("board", "看板"),
                    ui_option("agenda", "日程"),
                ],
                "layoutMode",
            )
            .on("change", "change_layout"),
        );
        header_right.push(
            ui_v2::select(
                vec![
                    ui_option("smart", "智能"),
                    ui_option("priority", "优先级"),
                    ui_option("date", "日期"),
                    ui_option("created", "最新"),
                ],
                "sortMode",
            )
            .width(78.0)
            .on("change", "change_sort"),
        );
    }
    header_right.push(
        ui_v2::icon_button("refresh", "刷新日期与统计 (⌘R)", "refresh")
            .width(26.0)
            .height(26.0),
    );

    ui_v2::grid(
        Some("Auto,*,Auto"),
        None,
        vec![
            ui_v2::icon(icon_name, 17.0)
                .color("AccentBrush")
                .align_v("center")
                .col(0),
            ui_v2::column(
                1.0,
                vec![
                    ui_v2::text_variant(&title, "title").font_size(15.5),
                    ui_v2::text_variant(&subtitle, "caption").font_size(11.0),
                ],
            )
            .margin("8,0,6,0")
            .align_v("center")
            .col(1),
            ui_v2::row(4.0, header_right).align_v("center").col(2),
        ],
    )
    .padding("16,10,12,10")
    .id("center_header_slot")
}

/// Patchable center top slot (sample banner, quick-add bar, active filter pills).
pub fn build_center_top(
    state: &TodoState,
    today_days: i64,
    search_query: &str,
    quick_add_text: &str,
) -> PluginUiV2Node {
    let mut top_stack: Vec<PluginUiV2Node> = Vec::new();

    if state.has_samples() && !state.prefs.sample_banner_dismissed && state.prefs.active_view != "insights" {
        let banner = ui_v2::banner(
            "info",
            "已为你准备演示待办",
            "可体验速记语法、子任务、重复规则与文件关联，随时可一键清空。",
        )
        .children(vec![
            ui_v2::button("清空示例", "secondary", "clear_samples"),
            ui_v2::button("知道了", "ghost", "dismiss_sample_banner"),
        ]);
        top_stack.push(banner);
    }

    if state.prefs.active_view != "insights" && state.prefs.active_view != "done" {
        top_stack.push(build_quick_add_bar(quick_add_text, today_days));
    }

    if !state.prefs.filter_tag.is_empty()
        || !state.prefs.filter_priority.is_empty()
        || !search_query.trim().is_empty()
    {
        let mut pills: Vec<PluginUiV2Node> =
            vec![ui_v2::text_variant("已筛选：", "caption").align_v("center")];
        if !search_query.trim().is_empty() {
            pills.push(removable_rounded_tag(
                &format!("关键词：{}", search_query.trim()),
                "clear_search",
                json!({}),
            ));
        }
        if !state.prefs.filter_tag.is_empty() {
            pills.push(removable_rounded_tag(
                &format!("#{}", state.prefs.filter_tag),
                "clear_tag_filter",
                json!({}),
            ));
        }
        if !state.prefs.filter_priority.is_empty() {
            pills.push(removable_rounded_tag(
                &state.prefs.filter_priority.to_ascii_uppercase(),
                "clear_priority_filter",
                json!({}),
            ));
        }
        pills.push(ui_v2::button("清除全部", "ghost", "clear_all_filters"));
        top_stack.push(ui_v2::wrap(6.0, pills));
    }

    ui_v2::column(12.0, top_stack).id("center_top_slot")
}

pub fn build_center_body(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
    search_query: &str,
) -> PluginUiV2Node {
    let filtered = collect_filtered_tasks(state, settings, today_days, search_query);
    let inner = if state.prefs.active_view == "insights" {
        build_insights_view(state, settings, today_days)
    } else if filtered.is_empty() {
        build_empty_view(state, search_query)
    } else {
        match state.prefs.layout_mode.as_str() {
            "board" => build_board_view(state, &filtered, today_days),
            "agenda" => build_agenda_view(state, &filtered, today_days),
            _ => build_list_view(state, &filtered, today_days),
        }
    };
    ui_v2::box_node(vec![inner])
        .id("center_body_slot")
        .bg("#00000000")
}

pub fn build_quick_add_preview(quick_add_text: &str, today_days: i64) -> PluginUiV2Node {
    let children = if quick_add_text.trim().is_empty() {
        Vec::new()
    } else {
        let parsed = nlp::parse_quick_add(quick_add_text, today_days);
        let chips = parsed.preview_chips(today_days);
        if chips.is_empty() {
            Vec::new()
        } else {
            let mut chip_nodes = vec![ui_v2::text_variant("识别：", "caption").align_v("center")];
            for c in chips {
                chip_nodes.push(rounded_badge(&c, "accent", None));
            }
            vec![ui_v2::wrap(5.0, chip_nodes).padding("26,6,0,0")]
        }
    };
    ui_v2::box_node(children)
        .id("qa_preview_slot")
        .bg("#00000000")
}

fn build_quick_add_bar(quick_add_text: &str, today_days: i64) -> PluginUiV2Node {
    let rows = vec![
        ui_v2::grid(
            Some("Auto,*,Auto"),
            None,
            vec![
                ui_v2::icon("plus", 14.0)
                    .color("AccentBrush")
                    .align_v("center")
                    .margin("4,0,4,0")
                    .col(0),
                ui_v2::text_input(
                    "快速添加… 支持 明天 14:30 !1 #工作 @标签 ~30m",
                    "quickAddText",
                )
                .id("quick_add_input")
                .prop("inline", json!(true))
                .align_v("center")
                .debounce_ms(200)
                .on("change", "quick_add_preview")
                .on("submit", "quick_add")
                .col(1),
                ui_v2::button("添加", "primary", "quick_add")
                    .margin("8,0,0,0")
                    .height(28.0)
                    .align_v("center")
                    .col(2),
            ],
        ),
        build_quick_add_preview(quick_add_text, today_days),
    ];

    ui_v2::box_node(vec![ui_v2::column(0.0, rows)])
        .padding("10,7")
        .radius(10.0)
        .bg("SurfaceMutedBrush")
}

fn build_empty_view(state: &TodoState, search_query: &str) -> PluginUiV2Node {
    let has_filter = !search_query.trim().is_empty()
        || !state.prefs.filter_tag.is_empty()
        || !state.prefs.filter_priority.is_empty();
    if has_filter {
        return ui_v2::empty_state(
            "search",
            "没有匹配的待办",
            "试试更换关键词，或清除当前的标签与优先级筛选。",
        )
        .children(vec![ui_v2::button("清除筛选", "secondary", "clear_all_filters")]);
    }
    match state.prefs.active_view.as_str() {
        "today" => ui_v2::empty_state(
            "check",
            "今日任务已清空",
            "享受清晰与留白！随时可在上方速记栏按 ⌘N 记录新的想法。",
        )
        .children(vec![ui_v2::button("新增待办", "primary", "focus_quick_add")]),
        "done" => ui_v2::empty_state(
            "history",
            "还没有已完成记录",
            "完成第一项待办后，这里会保存你的达成足迹。",
        ),
        _ => ui_v2::empty_state(
            "folder",
            "这里还很安静",
            "在上方输入框键入标题并回车，可同时识别日期、优先级、清单与标签。",
        )
        .children(vec![ui_v2::button("添加第一条待办", "primary", "focus_quick_add")]),
    }
}

fn build_list_view(state: &TodoState, tasks: &[&Task], today_days: i64) -> PluginUiV2Node {
    if state.prefs.active_view == "done" {
        let cards: Vec<PluginUiV2Node> = tasks
            .iter()
            .map(|t| build_task_card(state, t, today_days))
            .collect();
        return ui_v2::column(6.0, cards);
    }

    let mut overdue: Vec<&Task> = Vec::new();
    let mut today: Vec<&Task> = Vec::new();
    let mut later: Vec<&Task> = Vec::new();
    let mut anytime: Vec<&Task> = Vec::new();
    let mut done: Vec<&Task> = Vec::new();

    for &t in tasks {
        if t.status.is_done() {
            done.push(t);
        } else if t.is_overdue(today_days) {
            overdue.push(t);
        } else if t.is_due_today(today_days) {
            today.push(t);
        } else if t.primary_date().is_some() {
            later.push(t);
        } else {
            anytime.push(t);
        }
    }

    let mut sections: Vec<PluginUiV2Node> = Vec::new();
    if !overdue.is_empty() {
        sections.push(task_section(state, "已逾期", overdue.len(), "danger", &overdue, today_days));
    }
    if !today.is_empty() {
        sections.push(task_section(state, "今天", today.len(), "accent", &today, today_days));
    }
    if !later.is_empty() {
        sections.push(task_section(state, "接下来", later.len(), "neutral", &later, today_days));
    }
    if !anytime.is_empty() {
        sections.push(task_section(state, "待排期", anytime.len(), "neutral", &anytime, today_days));
    }
    if !done.is_empty() {
        let done_cards: Vec<PluginUiV2Node> = done
            .iter()
            .map(|t| build_task_card(state, t, today_days))
            .collect();
        sections.push(
            ui_v2::expander(
                &format!("已完成 ({})", done.len()),
                state.prefs.completed_expanded,
                vec![ui_v2::column(6.0, done_cards).padding("0,6,0,0")],
            )
            .on("change", "toggle_completed_expanded"),
        );
    }
    ui_v2::column(14.0, sections)
}

fn task_section(
    state: &TodoState,
    title: &str,
    count: usize,
    tone: &str,
    items: &[&Task],
    today_days: i64,
) -> PluginUiV2Node {
    let header = ui_v2::row(
        6.0,
        vec![
            ui_v2::text_variant(title, "section")
                .font_size(12.0)
                .font_weight("semibold")
                .color(match tone {
                    "danger" => "DangerBrush",
                    "accent" => "AccentBrush",
                    _ => "TextSecondaryBrush",
                }),
            count_tag(count, tone),
        ],
    )
    .margin("2,0,0,2");

    let cards: Vec<PluginUiV2Node> = items
        .iter()
        .map(|t| build_task_card(state, t, today_days))
        .collect();
    ui_v2::column(6.0, std::iter::once(header).chain(cards).collect())
}

fn task_card_context_menu(task: &Task) -> Vec<PluginUiAction> {
    let mut payload = BTreeMap::new();
    payload.insert("taskId".into(), json!(task.id));

    let make = |id: &str, label: &str, style: &str| {
        let mut a = PluginUiAction::new(id, label, style);
        a.payload = Some(payload.clone());
        a
    };

    vec![
        make(
            "toggle_task",
            if task.status.is_done() { "标为未完成" } else { "标为已完成" },
            "secondary",
        ),
        make(
            "toggle_star",
            if task.starred { "取消置顶" } else { "置顶为重要" },
            "secondary",
        ),
        make("copy_task_md", "复制为 Markdown", "secondary"),
        make("delete_task", "删除", "danger"),
    ]
}

fn build_task_card(state: &TodoState, task: &Task, today_days: i64) -> PluginUiV2Node {
    let is_selected = state.prefs.selected_task_id == task.id;
    let is_done = task.status.is_done();
    let card_bg = if is_selected {
        "InteractionSelectedBrush"
    } else {
        "SurfaceMutedBrush"
    };

    // Unchecked circle MUST stay completely empty (no minus/dash icon inside!).
    let check_children = if is_done {
        vec![ui_v2::icon("check", 10.5).color("#FFFFFF")]
    } else {
        Vec::new()
    };
    let check_btn = ui_v2::box_node(check_children)
        .width(18.0)
        .height(18.0)
        .radius(999.0)
        .bg(if is_done { "SuccessBrush" } else { "#00000000" })
        .border(
            if is_done {
                "SuccessBrush"
            } else if task.priority == Priority::P4 {
                "TextDisabledBrush"
            } else {
                task.priority.hex()
            },
            1.6,
        )
        .align_v("center")
        .margin("0,0,10,0")
        .tooltip(if is_done { "标为未完成" } else { "完成此待办" })
        .prop("payload", json!({ "taskId": task.id }))
        .on("click", "toggle_task");

    // Title line
    let mut title_row = vec![ui_v2::text_variant(&task.title, "body")
        .font_size(13.0)
        .font_weight(if is_done { "regular" } else { "medium" })
        .color(if is_done { "TextMutedBrush" } else { "TextPrimaryBrush" })
        .opacity(if is_done { 0.56 } else { 1.0 })
        .max_lines(2)
        .wrap_text(true)];
    if task.status == TaskStatus::InProgress && !is_done {
        title_row.push(rounded_badge("进行中", "accent", None));
    } else if task.status == TaskStatus::Waiting && !is_done {
        title_row.push(rounded_badge("等待中", "warning", None));
    }

    // Metadata line (rounded 7px rectangles matching app RadiusMd)
    let mut meta: Vec<PluginUiV2Node> = Vec::new();
    if let Some(d) = task.primary_date() {
        let (lbl, tone) = date::relative_date_label(d, task.due_time.as_deref(), today_days, is_done);
        meta.push(rounded_badge(&lbl, tone, None));
    }
    if !task.recurrence.is_empty() {
        meta.push(rounded_badge(date::recurrence_label(&task.recurrence), "neutral", Some("refresh")));
    }
    let list_name = state.list_name(&task.list_id);
    if list_name != "收集箱" && !state.prefs.active_view.starts_with("list:") {
        meta.push(
            ui_v2::row(
                4.0,
                vec![
                    ui_v2::box_node(vec![])
                        .width(6.0)
                        .height(6.0)
                        .radius(999.0)
                        .bg(state.list_color(&task.list_id))
                        .align_v("center"),
                    ui_v2::text_variant(list_name, "caption").font_size(11.0),
                ],
            )
            .align_v("center"),
        );
    }
    let (st_done, st_total) = task.subtask_progress();
    if st_total > 0 {
        meta.push(rounded_badge(
            &format!("子任务 {st_done}/{st_total}"),
            if st_done == st_total { "success" } else { "neutral" },
            None,
        ));
    }
    if !task.attachments.is_empty() {
        meta.push(rounded_badge(
            &format!("{} 个文件", task.attachments.len()),
            "neutral",
            Some("folder"),
        ));
    }
    if let Some(est) = task.estimate_minutes {
        if est > 0 {
            meta.push(rounded_badge(&format!("~{est}m"), "neutral", None));
        }
    }
    for tag in task.tags.iter().take(2) {
        meta.push(rounded_badge(&format!("#{tag}"), "neutral", None));
    }

    let mut text_col_children = vec![ui_v2::row(6.0, title_row)];
    if !meta.is_empty() {
        text_col_children.push(ui_v2::wrap(5.0, meta).opacity(if is_done { 0.72 } else { 1.0 }));
    }

    // Full-bleed background hit layer inside overlay catches clicks on all card padding/whitespace,
    // while keeping check_btn and pin_btn as siblings so their clicks NEVER bubble into select_task.
    let full_card_hit = ui_v2::box_node(vec![])
        .bg("#00000000")
        .align_h("stretch")
        .align_v("stretch")
        .prop("payload", json!({ "taskId": task.id }))
        .on("click", "select_task");

    let title_hit_area = ui_v2::box_node(vec![ui_v2::column(4.0, text_col_children)])
        .padding("0,1")
        .bg("#00000000")
        .align_h("stretch")
        .align_v("stretch")
        .prop("payload", json!({ "taskId": task.id }))
        .on("click", "select_task");

    let pin_btn = ui_v2::icon_button(
        if task.starred { "pin" } else { "unpin" },
        if task.starred { "取消置顶" } else { "置顶为重要" },
        "toggle_star",
    )
    .prop("payload", json!({ "taskId": task.id }))
    .width(24.0)
    .height(24.0)
    .align_v("center");

    ui_v2::box_node(vec![ui_v2::overlay(vec![
        full_card_hit,
        ui_v2::grid(
            Some("Auto,*,Auto"),
            None,
            vec![
                check_btn.col(0),
                title_hit_area.col(1),
                pin_btn.margin("8,0,0,0").col(2),
            ],
        )
        .padding("12,10"),
    ])])
    .radius(10.0)
    .bg(card_bg)
    .hover_bg("InteractionHoverBrush")
    .context_menu(task_card_context_menu(task))
    .clip(true)
}

// ── Board (Kanban) View ──────────────────────────────────────────────────────

fn build_board_view(state: &TodoState, tasks: &[&Task], today_days: i64) -> PluginUiV2Node {
    let stages = [
        (TaskStatus::Todo, "#64748B", "neutral"),
        (TaskStatus::InProgress, "#007AFF", "accent"),
        (TaskStatus::Waiting, "#FF9F0A", "warning"),
        (TaskStatus::Done, "#34C759", "success"),
    ];

    let cols: Vec<PluginUiV2Node> = stages
        .iter()
        .enumerate()
        .map(|(col_idx, (stage, dot_hex, tone))| {
            let stage_tasks: Vec<&&Task> = tasks.iter().filter(|t| t.status == *stage).collect();
            let header = ui_v2::row(
                6.0,
                vec![
                    ui_v2::box_node(vec![])
                        .width(8.0)
                        .height(8.0)
                        .radius(999.0)
                        .bg(*dot_hex)
                        .align_v("center"),
                    ui_v2::text_variant(stage.label(), "section")
                        .font_size(12.0)
                        .font_weight("semibold"),
                    count_tag(stage_tasks.len(), tone),
                ],
            )
            .margin("2,0,0,4");

            let mut cards: Vec<PluginUiV2Node> = Vec::new();
            for t in stage_tasks {
                let selected = state.prefs.selected_task_id == t.id;
                let mut foot_items: Vec<PluginUiV2Node> = Vec::new();
                if let Some(d) = t.primary_date() {
                    let (lbl, dtone) =
                        date::relative_date_label(d, None, today_days, t.status.is_done());
                    foot_items.push(rounded_badge(&lbl, dtone, None));
                }
                let (st_done, st_total) = t.subtask_progress();
                if st_total > 0 {
                    foot_items.push(
                        ui_v2::text_variant(&format!("{st_done}/{st_total}"), "caption")
                            .font_size(11.0),
                    );
                }
                let next = t.status.next_stage();
                let card_bg = if selected {
                    "InteractionSelectedBrush"
                } else {
                    "SurfaceElevatedBrush"
                };
                let full_hit = ui_v2::box_node(vec![])
                    .bg("#00000000")
                    .align_h("stretch")
                    .align_v("stretch")
                    .prop("payload", json!({ "taskId": t.id }))
                    .on("click", "select_task");
                let card = ui_v2::box_node(vec![ui_v2::overlay(vec![
                    full_hit,
                    ui_v2::column(
                        6.0,
                        vec![
                            ui_v2::box_node(vec![ui_v2::text_variant(&t.title, "body")
                                .font_size(12.5)
                                .font_weight("medium")
                                .color(if t.status.is_done() {
                                    "TextMutedBrush"
                                } else {
                                    "TextPrimaryBrush"
                                })
                                .opacity(if t.status.is_done() { 0.6 } else { 1.0 })
                                .wrap_text(true)
                                .max_lines(3)])
                            .bg("#00000000")
                            .align_h("stretch")
                            .prop("payload", json!({ "taskId": t.id }))
                            .on("click", "select_task"),
                            ui_v2::grid(
                                Some("*,Auto"),
                                None,
                                vec![
                                    ui_v2::wrap(4.0, foot_items).col(0),
                                    ui_v2::icon_button(
                                        if t.status.is_done() { "undo" } else { "check" },
                                        &format!("移至「{}」", next.label()),
                                        "set_task_status",
                                    )
                                    .prop("payload", json!({ "taskId": t.id, "status": next.as_str() }))
                                    .width(22.0)
                                    .height(22.0)
                                    .col(1),
                                ],
                            ),
                        ],
                    )
                    .padding("10,9"),
                ])])
                .radius(9.0)
                .bg(card_bg)
                .hover_bg("InteractionHoverBrush")
                .context_menu(task_card_context_menu(t))
                .clip(true);
                cards.push(card);
            }

            if cards.is_empty() {
                cards.push(
                    ui_v2::box_node(vec![
                        ui_v2::text_variant("空", "caption")
                            .align_h("center")
                            .margin("0,12"),
                    ])
                    .radius(9.0)
                    .bg("SurfaceElevatedBrush")
                    .opacity(0.55),
                );
            }

            ui_v2::box_node(vec![ui_v2::column(
                6.0,
                std::iter::once(header).chain(cards).collect(),
            )])
            .padding("8")
            .radius(10.0)
            .bg("SurfaceMutedBrush")
            .col(col_idx as i32)
        })
        .collect();

    ui_v2::grid(Some("*,*,*,*"), None, cols).col_spacing(10.0)
}

// ── Agenda (Timeline) View ───────────────────────────────────────────────────

fn build_agenda_view(state: &TodoState, tasks: &[&Task], today_days: i64) -> PluginUiV2Node {
    let mut overdue: Vec<&Task> = Vec::new();
    let mut by_day: BTreeMap<i64, Vec<&Task>> = BTreeMap::new();
    let mut unscheduled: Vec<&Task> = Vec::new();

    for &t in tasks {
        if t.status.is_done() {
            continue;
        }
        if t.is_overdue(today_days) {
            overdue.push(t);
        } else if let Some(d) = t.primary_date().and_then(date::parse_date) {
            by_day.entry(d).or_default().push(t);
        } else {
            unscheduled.push(t);
        }
    }

    let mut sections = Vec::new();
    if !overdue.is_empty() {
        sections.push(task_section(
            state,
            "已逾期 · 建议优先处理",
            overdue.len(),
            "danger",
            &overdue,
            today_days,
        ));
    }
    for (day, items) in by_day {
        let label = match day - today_days {
            0 => format!("今天 · {}", date::format_cn_full_date(day)),
            1 => format!("明天 · {}", date::format_cn_full_date(day)),
            2 => format!("后天 · {}", date::format_cn_full_date(day)),
            _ => date::format_cn_full_date(day),
        };
        let tone = if day == today_days { "accent" } else { "neutral" };
        sections.push(task_section(state, &label, items.len(), tone, &items, today_days));
    }
    if !unscheduled.is_empty() {
        sections.push(task_section(
            state,
            "随时 / 待排期",
            unscheduled.len(),
            "neutral",
            &unscheduled,
            today_days,
        ));
    }
    if sections.is_empty() {
        return build_empty_view(state, "");
    }
    ui_v2::column(14.0, sections)
}

// ── Insights Dashboard View (Skia Vector Charts) ─────────────────────────────

fn build_insights_view(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
) -> PluginUiV2Node {
    let tz = settings.utc_offset_hours;
    let done_today = state.completed_count_on(today_days, tz);
    let goal = settings.daily_goal.max(1) as usize;
    let streak = state.current_streak(today_days, tz);
    let overdue = state.tasks.iter().filter(|t| t.is_overdue(today_days)).count();

    let mut week_counts = [0usize; 7];
    let mut day_labels = Vec::with_capacity(7);
    let mut week_total = 0usize;
    for i in 0..7 {
        let d = today_days - (6 - i as i64);
        week_counts[i] = state.completed_count_on(d, tz);
        week_total += week_counts[i];
        let cnt = week_counts[i];
        let cnt_color = if i == 6 && cnt > 0 {
            "AccentBrush"
        } else if cnt >= goal {
            "SuccessBrush"
        } else if cnt > 0 {
            "TextMutedBrush"
        } else {
            "TextDisabledBrush"
        };
        day_labels.push(
            ui_v2::column(
                1.0,
                vec![
                    ui_v2::text_variant(date::chart_day_label(d, today_days), "caption")
                        .font_size(11.0)
                        .color(if i == 6 { "AccentBrush" } else { "TextMutedBrush" })
                        .font_weight(if i == 6 { "semibold" } else { "regular" })
                        .align_h("center"),
                    ui_v2::text_variant(&cnt.to_string(), "caption")
                        .font_size(10.0)
                        .color(cnt_color)
                        .align_h("center"),
                ],
            )
            .col(i as i32),
        );
    }

    let kpi_row = ui_v2::grid(
        Some("*,*,*,*"),
        None,
        vec![
            kpi_card("今日完成", &format!("{done_today}"), &format!("目标 {goal} 项"), "accent")
                .col(0),
            kpi_card("连续打卡", &format!("{streak} 天"), "保持节奏", "success").col(1),
            kpi_card("本周完成", &format!("{week_total}"), "近 7 天", "neutral").col(2),
            kpi_card(
                "已逾期",
                &format!("{overdue}"),
                if overdue == 0 { "保持清爽" } else { "建议重排" },
                if overdue == 0 { "success" } else { "danger" },
            )
            .col(3),
        ],
    )
    .col_spacing(10.0);

    let today_ratio = (done_today as f64 / goal as f64).clamp(0.0, 1.0);
    let pct = (today_ratio * 100.0).round() as i32;
    let ring_svg = charts::progress_ring_svg(
        124,
        today_ratio,
        10.0,
        if today_ratio >= 1.0 { "#34C759" } else { "#007AFF" },
    );
    let ring_card = ui_v2::card(
        "14",
        vec![ui_v2::grid(
            None,
            Some("Auto,*"),
            vec![
                ui_v2::text_variant("今日达成度", "section").font_size(12.0).row(0),
                ui_v2::overlay(vec![
                    ui_v2::canvas(
                        124,
                        124,
                        "#00000000",
                        vec![json!({ "type": "svg", "x": 0, "y": 0, "width": 124, "height": 124, "svgText": ring_svg })],
                    )
                    .width(124.0)
                    .height(124.0)
                    .align_h("center")
                    .align_v("center"),
                    ui_v2::column(
                        1.0,
                        vec![
                            ui_v2::text_variant(&format!("{pct}%"), "title")
                                .font_size(22.0)
                                .align_h("center"),
                            ui_v2::text_variant(&format!("{done_today}/{goal}"), "caption")
                                .font_size(11.0)
                                .align_h("center"),
                        ],
                    )
                    .align_h("center")
                    .align_v("center"),
                ])
                .height(136.0)
                .align_h("center")
                .align_v("center")
                .row(1),
            ],
        )],
    )
    .col(0);

    let bars_svg = charts::weekly_bars_svg(&week_counts, settings.daily_goal, 420, 118);
    let bars_card = ui_v2::card(
        "14",
        vec![
            ui_v2::grid(
                Some("*,Auto"),
                None,
                vec![
                    ui_v2::text_variant("近 7 天完成趋势", "section").font_size(12.0).col(0),
                    ui_v2::text_variant(&format!("虚线 = 每日目标 {goal}"), "caption")
                        .font_size(11.0)
                        .col(1),
                ],
            ),
            ui_v2::canvas(
                420,
                118,
                "#00000000",
                vec![json!({ "type": "svg", "x": 0, "y": 0, "width": 420, "height": 118, "svgText": bars_svg })],
            )
            .height(118.0)
            .align_h("stretch"),
            ui_v2::grid(Some("*,*,*,*,*,*,*"), None, day_labels),
        ],
    )
    .col(1);

    let chart_row = ui_v2::grid(Some("196,*"), None, vec![ring_card, bars_card]).col_spacing(10.0);

    let mut heat_70 = Vec::with_capacity(70);
    for i in 0..70 {
        let d = today_days - (69 - i as i64);
        heat_70.push(state.completed_count_on(d, tz));
    }
    let heat_svg = charts::heatmap_svg(&heat_70, 320, 148);
    let heat_card = ui_v2::card(
        "14",
        vec![
            ui_v2::grid(
                Some("*,Auto"),
                None,
                vec![
                    ui_v2::text_variant("近 10 周活跃热力图", "section").font_size(12.0).col(0),
                    ui_v2::text_variant("浅 → 深表示每日完成数递增", "caption")
                        .font_size(11.0)
                        .col(1),
                ],
            ),
            ui_v2::canvas(
                320,
                148,
                "#00000000",
                vec![json!({ "type": "svg", "x": 0, "y": 0, "width": 320, "height": 148, "svgText": heat_svg })],
            )
            .height(148.0)
            .align_h("left"),
        ],
    );

    let mut proj_rows = Vec::new();
    let all_groups: Vec<(&str, &str, &str)> = std::iter::once(("inbox", "收集箱", "#8E8E93"))
        .chain(state.lists.iter().map(|l| (l.id.as_str(), l.name.as_str(), l.color.as_str())))
        .collect();
    for (lid, lname, lcolor) in all_groups {
        let total = state.tasks.iter().filter(|t| t.list_id == lid).count();
        let done = state
            .tasks
            .iter()
            .filter(|t| t.list_id == lid && t.status.is_done())
            .count();
        proj_rows.push(ui_v2::grid(
            Some("Auto,64,*,Auto"),
            None,
            vec![
                ui_v2::box_node(vec![])
                    .width(8.0)
                    .height(8.0)
                    .radius(999.0)
                    .bg(lcolor)
                    .align_v("center")
                    .col(0),
                ui_v2::text_variant(lname, "body")
                    .font_size(12.5)
                    .max_lines(1)
                    .tooltip(lname)
                    .margin("8,0,6,0")
                    .col(1),
                native_progress_bar(done, total, lcolor, 6.0)
                    .align_v("center")
                    .col(2),
                ui_v2::text_variant(&format!("{done}/{total}"), "caption")
                    .font_size(11.0)
                    .margin("8,0,0,0")
                    .align_v("center")
                    .col(3),
            ],
        ));
    }
    let proj_card = ui_v2::card(
        "14",
        vec![
            ui_v2::text_variant("清单完成度", "section").font_size(12.0),
            ui_v2::column(10.0, proj_rows),
        ],
    )
    .col(0);

    // Recent completed tasks footprint
    let mut recent_done: Vec<&Task> = state.tasks.iter().filter(|t| t.status.is_done()).collect();
    recent_done.sort_by(|a, b| b.completed_at.unwrap_or(0).cmp(&a.completed_at.unwrap_or(0)));
    let mut done_rows = Vec::new();
    for t in recent_done.iter().take(6) {
        let day_lbl = t
            .completed_day(tz)
            .map(|d| date::format_date(d))
            .unwrap_or_default();
        done_rows.push(ui_v2::grid(
            Some("Auto,*,Auto"),
            None,
            vec![
                ui_v2::box_node(vec![])
                    .width(7.0)
                    .height(7.0)
                    .radius(999.0)
                    .bg(state.list_color(&t.list_id))
                    .align_v("center")
                    .col(0),
                ui_v2::text_variant(&t.title, "body")
                    .font_size(12.0)
                    .margin("8,0")
                    .max_lines(1)
                    .tooltip(&t.title)
                    .col(1),
                rounded_badge(&day_lbl, "success", None).col(2),
            ],
        ));
    }
    if done_rows.is_empty() {
        done_rows.push(ui_v2::text_variant("还没有已完成记录，勾选任意任务即可看到达成足迹。", "caption"));
    }
    let done_card = ui_v2::card(
        "14",
        vec![
            ui_v2::text_variant("近期完成足迹", "section").font_size(12.0),
            ui_v2::column(8.0, done_rows),
        ],
    )
    .col(1);

    let bottom_row = ui_v2::grid(Some("*,1.3*"), None, vec![proj_card, done_card]).col_spacing(10.0);
    ui_v2::column(12.0, vec![kpi_row, chart_row, heat_card, bottom_row])
}

fn kpi_card(label: &str, value: &str, desc: &str, tone: &str) -> PluginUiV2Node {
    let val_color = match tone {
        "accent" => "AccentBrush",
        "success" => "SuccessBrush",
        "danger" => "DangerBrush",
        _ => "TextPrimaryBrush",
    };
    ui_v2::card(
        "14,12",
        vec![
            ui_v2::text_variant(label, "caption").font_size(11.5),
            ui_v2::text_variant(value, "title").font_size(22.0).color(val_color),
            ui_v2::text_variant(desc, "caption").font_size(11.0),
        ],
    )
}

// ── Right Inspector Pane ─────────────────────────────────────────────────────

fn build_inspector_pane(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
) -> PluginUiV2Node {
    ui_v2::pane(vec![build_inspector_content(state, settings, today_days)])
        .bg("WorkspaceSurfaceBrush")
}

/// Patchable right inspector content (either active task details or idle overview ring).
/// Inside an active task, each card owns a stable slot ID so edits NEVER replace the ScrollViewer.
pub fn build_inspector_content(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
) -> PluginUiV2Node {
    let Some(task) = state.tasks.iter().find(|t| t.id == state.prefs.selected_task_id) else {
        return build_idle_inspector(state, settings, today_days);
    };

    let header = ui_v2::pane_header(vec![build_inspector_header(task)]);

    let status_seg = ui_v2::segmented_stretch(
        vec![
            ui_option("todo", "待办"),
            ui_option("in_progress", "进行中"),
            ui_option("waiting", "等待"),
            ui_option("done", "完成"),
        ],
        "inspectorStatus",
    )
    .on("change", "change_inspector_status");

    // Grouped transparent title + notes card (compact macOS Settings style)
    let title_input = ui_v2::text_input("任务标题", "editTitle")
        .id("inspector_title_input")
        .prop("inline", json!(true))
        .font_size(13.5)
        .font_weight("semibold")
        .debounce_ms(400)
        .on("change", "save_title")
        .on("submit", "save_title");

    let notes_input = ui_v2::multiline_input("补充备注、背景链接或步骤说明…", 68.0, "editNotes")
        .id("inspector_notes_input")
        .prop("inline", json!(true))
        .debounce_ms(500)
        .on("change", "save_notes");

    let content_card = ui_v2::card(
        "12,8",
        vec![title_input, ui_v2::divider(false), notes_input],
    );

    let attrs_card = build_inspector_attrs(state, task, today_days);
    let tags_card = build_inspector_tags(task);
    let subtasks_card = build_inspector_subtasks(task);
    let attach_card = build_inspector_attachments(task);

    ui_v2::dock(vec![
        header.dock("top"),
        ui_v2::scroll(vec![ui_v2::column(
            10.0,
            vec![
                status_seg,
                content_card,
                attrs_card,
                tags_card,
                subtasks_card,
                attach_card,
            ],
        )
        .padding("14,12,14,20")]),
    ])
    .id("inspector_slot")
}

/// Patchable inspector top bar (star, copy Markdown, delete).
pub fn build_inspector_header(task: &Task) -> PluginUiV2Node {
    ui_v2::grid(
        Some("*,Auto,Auto,Auto"),
        None,
        vec![
            ui_v2::text_variant("任务详情", "section")
                .font_size(12.0)
                .font_weight("semibold")
                .align_v("center")
                .col(0),
            ui_v2::icon_button(
                if task.starred { "pin" } else { "unpin" },
                if task.starred { "取消置顶" } else { "置顶为重要" },
                "toggle_star",
            )
            .prop("payload", json!({ "taskId": task.id }))
            .width(26.0)
            .height(26.0)
            .col(1),
            ui_v2::icon_button("copy", "复制为 Markdown", "copy_task_md")
                .prop("payload", json!({ "taskId": task.id }))
                .width(26.0)
                .height(26.0)
                .col(2),
            ui_v2::icon_button("trash", "删除此任务", "confirm_delete_task")
                .prop("payload", json!({ "taskId": task.id }))
                .width(26.0)
                .height(26.0)
                .col(3),
        ],
    )
    .padding("14,10,10,10")
    .id("inspector_header_slot")
}

/// Patchable inspector attributes card (list, priority, dates, time, recurrence, estimate).
pub fn build_inspector_attrs(state: &TodoState, task: &Task, today_days: i64) -> PluginUiV2Node {

    let mut list_opts = vec![ui_option("inbox", "收集箱")];
    for l in &state.lists {
        list_opts.push(ui_option(&l.id, &l.name));
    }
    let rec_opts = vec![
        ui_option("", "不重复"),
        ui_option("daily", "每天"),
        ui_option("weekdays", "工作日"),
        ui_option("weekly", "每周"),
        ui_option("weekly:1", "每周一"),
        ui_option("weekly:2", "每周二"),
        ui_option("weekly:3", "每周三"),
        ui_option("weekly:4", "每周四"),
        ui_option("weekly:5", "每周五"),
        ui_option("weekly:6", "每周六"),
        ui_option("weekly:7", "每周日"),
        ui_option("monthly", "每月"),
    ];

    let priority_seg = ui_v2::segmented(
        vec![
            ui_option("p1", "P1"),
            ui_option("p2", "P2"),
            ui_option("p3", "P3"),
            ui_option("p4", "P4"),
        ],
        "editPriority",
    )
    .on("change", "save_priority");

    let quick_dates = ui_v2::row(
        4.0,
        vec![
            quick_date_btn("今天", date::format_date(today_days)),
            quick_date_btn("明天", date::format_date(today_days + 1)),
            quick_date_btn(
                "下周一",
                date::format_date(date::upcoming_weekday(today_days, 1, true)),
            ),
            quick_date_btn("清除", String::new()),
        ],
    )
    .align_h("right");

    let mut hour_opts = vec![ui_option("", "无")];
    for h in 0..24u32 {
        let v = format!("{h:02}");
        hour_opts.push(ui_option(&v, &v));
    }
    let (_, cur_min) = split_hhmm(task.due_time.as_deref());
    let mut min_values: Vec<u32> = (0..60u32).step_by(5).collect();
    if let Ok(parsed_m) = cur_min.parse::<u32>() {
        if parsed_m < 60 && !min_values.contains(&parsed_m) {
            min_values.push(parsed_m);
            min_values.sort();
        }
    }
    let min_opts: Vec<Value> = min_values
        .into_iter()
        .map(|m| {
            let v = format!("{m:02}");
            ui_option(&v, &v)
        })
        .collect();

    let time_picker_row = ui_v2::row(
        4.0,
        vec![
            ui_v2::select(hour_opts, "editTimeHour")
                .width(78.0)
                .height(28.0)
                .on("change", "save_time_parts"),
            ui_v2::text_variant(":", "caption").align_v("center"),
            ui_v2::select(min_opts, "editTimeMinute")
                .width(78.0)
                .height(28.0)
                .on("change", "save_time_parts"),
        ],
    );

    ui_v2::card(
        "12,10",
        vec![
            settings_row(
                "所属清单",
                ui_v2::select(list_opts, "editListId")
                    .width(142.0)
                    .on("change", "save_list"),
            ),
            ui_v2::divider(false),
            settings_row("优先级", priority_seg),
            ui_v2::divider(false),
            ui_v2::column(
                6.0,
                vec![
                    settings_row(
                        "计划日期",
                        date_picker_trigger(task.scheduled_date.as_deref(), "scheduled", today_days),
                    ),
                    quick_dates,
                ],
            ),
            ui_v2::divider(false),
            settings_row(
                "截止日期",
                date_picker_trigger(task.due_date.as_deref(), "due", today_days),
            ),
            ui_v2::divider(false),
            settings_row("提醒时刻", time_picker_row),
            ui_v2::divider(false),
            settings_row(
                "重复规则",
                ui_v2::select(rec_opts, "editRecurrence")
                    .width(124.0)
                    .on("change", "save_recurrence"),
            ),
            ui_v2::divider(false),
            settings_row(
                "预估耗时",
                ui_v2::number_input(0.0, 480.0, 5.0, "editEstimate")
                    .width(116.0)
                    .suffix("分")
                    .on("change", "save_estimate"),
            ),
        ],
    )
    .id("inspector_attrs_slot")
}

/// Patchable inspector tags card (7px rounded rectangles matching app RadiusMd).
pub fn build_inspector_tags(task: &Task) -> PluginUiV2Node {
    let mut tag_chips: Vec<PluginUiV2Node> = task
        .tags
        .iter()
        .map(|tg| removable_rounded_tag(&format!("#{tg}"), "remove_tag", json!({ "tag": tg })))
        .collect();
    if tag_chips.is_empty() {
        tag_chips.push(ui_v2::text_variant("暂无标签", "caption").font_size(11.0));
    }
    ui_v2::card(
        "12,10",
        vec![
            ui_v2::text_variant("标签", "section").font_size(11.5),
            ui_v2::wrap(5.0, tag_chips),
            ui_v2::grid(
                Some("*,Auto"),
                None,
                vec![
                    ui_v2::text_input("添加标签，回车确认…", "newTagText")
                        .prop("inline", json!(true))
                        .on("submit", "add_tag")
                        .col(0),
                    ui_v2::icon_button("plus", "添加标签", "add_tag")
                        .width(26.0)
                        .height(26.0)
                        .margin("4,0,0,0")
                        .col(1),
                ],
            ),
        ],
    )
    .id("inspector_tags_slot")
}

/// Patchable inspector subtasks card (clear checklist, progress bar, circular toggles, add bar).
pub fn build_inspector_subtasks(task: &Task) -> PluginUiV2Node {
    let (st_done, st_total) = task.subtask_progress();
    let mut header_children = vec![ui_v2::text_variant("子任务", "section").font_size(11.5).col(0)];
    if st_total > 0 {
        header_children.push(
            rounded_badge(
                &format!("已完成 {st_done}/{st_total}"),
                if st_done == st_total {
                    "success"
                } else {
                    "neutral"
                },
                None,
            )
            .col(1),
        );
    }
    let mut st_children: Vec<PluginUiV2Node> = vec![ui_v2::grid(
        Some("*,Auto"),
        None,
        header_children,
    )];
    if st_total == 0 {
        st_children.push(
            ui_v2::text_variant("把大任务拆成小步骤，逐项勾选完成", "caption")
                .font_size(11.5)
                .color("TextMutedBrush"),
        );
    } else {
        let bar_color = if st_done == st_total {
            "#34C759"
        } else {
            "#007AFF"
        };
        st_children.push(native_progress_bar(st_done, st_total, bar_color, 4.0));
        let mut list_items: Vec<PluginUiV2Node> = Vec::new();
        for (idx, st) in task.subtasks.iter().enumerate() {
            if idx > 0 {
                list_items.push(ui_v2::divider(false));
            }
            let st_check_children = if st.done {
                vec![ui_v2::icon("check", 9.5).color("#FFFFFF")]
            } else {
                Vec::new()
            };
            let st_check = ui_v2::box_node(st_check_children)
                .width(16.0)
                .height(16.0)
                .radius(999.0)
                .bg(if st.done { "SuccessBrush" } else { "#00000000" })
                .border(
                    if st.done {
                        "SuccessBrush"
                    } else {
                        "TextDisabledBrush"
                    },
                    1.5,
                )
                .align_v("center")
                .tooltip(if st.done { "标为未完成" } else { "完成此步骤" })
                .prop("payload", json!({ "subtaskId": st.id }))
                .on("click", "toggle_subtask")
                .col(0);
            let st_title = ui_v2::box_node(vec![ui_v2::text_variant(&st.title, "body")
                .font_size(12.5)
                .color(if st.done {
                    "TextMutedBrush"
                } else {
                    "TextPrimaryBrush"
                })
                .opacity(if st.done { 0.6 } else { 1.0 })
                .wrap_text(true)])
            .bg("#00000000")
            .align_h("stretch")
            .align_v("center")
            .padding("8,4,4,4")
            .prop("payload", json!({ "subtaskId": st.id }))
            .on("click", "toggle_subtask")
            .col(1);
            let st_del = ui_v2::icon_button("close", "删除此步骤", "delete_subtask")
                .prop("payload", json!({ "subtaskId": st.id }))
                .width(20.0)
                .height(20.0)
                .align_v("center")
                .col(2);
            list_items.push(ui_v2::grid(
                Some("Auto,*,Auto"),
                None,
                vec![st_check, st_title, st_del],
            ));
        }
        st_children.push(ui_v2::column(2.0, list_items));
    }
    let st_input_box = ui_v2::box_node(vec![ui_v2::grid(
        Some("Auto,*"),
        None,
        vec![
            ui_v2::icon("plus", 12.0)
                .color("TextMutedBrush")
                .align_v("center")
                .margin("0,0,6,0")
                .col(0),
            ui_v2::text_input("输入步骤内容…", "newSubtaskText")
                .id("new_subtask_input")
                .prop("inline", json!(true))
                .on("submit", "add_subtask")
                .col(1),
        ],
    )])
    .bg("SurfaceMutedBrush")
    .radius(TAG_RADIUS)
    .padding("8,0")
    .min_height(32.0)
    .align_v("center")
    .col(0);
    st_children.push(ui_v2::grid(
        Some("*,Auto"),
        None,
        vec![
            st_input_box,
            ui_v2::button("添加", "secondary", "add_subtask")
                .height(32.0)
                .margin("6,0,0,0")
                .col(1),
        ],
    ));
    ui_v2::card("12,10", st_children).id("inspector_subtasks_slot")
}

/// Patchable inspector linked files & directories card.
pub fn build_inspector_attachments(task: &Task) -> PluginUiV2Node {
    let mut att_children: Vec<PluginUiV2Node> = vec![ui_v2::grid(
        Some("*,Auto"),
        None,
        vec![
            ui_v2::text_variant("关联文件与目录", "section")
                .font_size(11.5)
                .col(0),
            ui_v2::button("选择目录", "ghost", "pick_attach_dir")
                .height(22.0)
                .col(1),
        ],
    )];
    for (idx, att) in task.attachments.iter().enumerate() {
        att_children.push(
            ui_v2::box_node(vec![ui_v2::grid(
                Some("Auto,*,Auto,Auto,Auto"),
                None,
                vec![
                    ui_v2::icon(if att.is_dir { "folder" } else { "file" }, 14.0)
                        .color("AccentBrush")
                        .align_v("center")
                        .col(0),
                    ui_v2::column(
                        1.0,
                        vec![
                            ui_v2::text_variant(&att.name, "body")
                                .font_size(12.0)
                                .max_lines(1),
                            ui_v2::text_variant(&att.path, "caption")
                                .font_size(10.5)
                                .max_lines(1),
                        ],
                    )
                    .margin("7,0,6,0")
                    .col(1),
                    ui_v2::icon_button("location", "在 Mac Explorer 中打开", "open_attachment_folder")
                        .prop("payload", json!({ "index": idx }))
                        .width(22.0)
                        .height(22.0)
                        .col(2),
                    ui_v2::icon_button("terminal", "在终端中打开", "open_attachment_terminal")
                        .prop("payload", json!({ "index": idx }))
                        .width(22.0)
                        .height(22.0)
                        .col(3),
                    ui_v2::icon_button("close", "移除关联", "remove_attachment")
                        .prop("payload", json!({ "index": idx }))
                        .width(22.0)
                        .height(22.0)
                        .col(4),
                ],
            )])
            .padding("8,6")
            .radius(TAG_RADIUS)
            .bg("SurfaceMutedBrush"),
        );
    }
    att_children.push(
        ui_v2::drop_zone("拖入文件或文件夹关联至此任务", &[], "attach_drop")
            .prop("allowDirectories", json!(true))
            .height(52.0),
    );
    ui_v2::card("12,10", att_children).id("inspector_attach_slot")
}

fn build_idle_inspector(
    state: &TodoState,
    settings: &PluginSettings,
    today_days: i64,
) -> PluginUiV2Node {
    let tz = settings.utc_offset_hours;
    let done_today = state.completed_count_on(today_days, tz);
    let goal = settings.daily_goal.max(1) as usize;
    let ratio = (done_today as f64 / goal as f64).clamp(0.0, 1.0);
    let overdue = state.tasks.iter().filter(|t| t.is_overdue(today_days)).count();
    let active = state.tasks.iter().filter(|t| !t.status.is_done()).count();
    let upcoming = state.tasks.iter().filter(|t| t.is_upcoming(today_days)).count();
    let ring_svg = charts::progress_ring_svg(
        104,
        ratio,
        8.0,
        if ratio >= 1.0 { "#34C759" } else { "#007AFF" },
    );

    let mini_stats = ui_v2::grid(
        Some("*,*"),
        Some("Auto,Auto"),
        vec![
            mini_stat("待处理", active, "TextPrimaryBrush").col(0).row(0),
            mini_stat("今日达成", done_today, "AccentBrush").col(1).row(0),
            mini_stat(
                "已逾期",
                overdue,
                if overdue > 0 { "DangerBrush" } else { "SuccessBrush" },
            )
            .col(0)
            .row(1),
            mini_stat("即将到来", upcoming, "TextPrimaryBrush").col(1).row(1),
        ],
    )
    .col_spacing(8.0)
    .row_spacing(8.0);

    ui_v2::scroll(vec![ui_v2::column(
        12.0,
        vec![
            ui_v2::card(
                "16",
                vec![
                    ui_v2::overlay(vec![
                        ui_v2::canvas(
                            104,
                            104,
                            "#00000000",
                            vec![json!({ "type": "svg", "x": 0, "y": 0, "width": 104, "height": 104, "svgText": ring_svg })],
                        )
                        .width(104.0)
                        .height(104.0)
                        .align_h("center"),
                        ui_v2::column(
                            1.0,
                            vec![
                                ui_v2::text_variant(&format!("{done_today}/{goal}"), "title")
                                    .font_size(18.0)
                                    .align_h("center"),
                                ui_v2::text_variant("今日完成", "caption")
                                    .font_size(10.5)
                                    .align_h("center"),
                            ],
                        )
                        .align_h("center")
                        .align_v("center"),
                    ])
                    .height(112.0),
                    mini_stats,
                    ui_v2::button("新建待办 (⌘N)", "primary", "focus_quick_add").align_h("stretch"),
                ],
            ),
            ui_v2::card(
                "14",
                vec![
                    ui_v2::text_variant("速记语法提示", "section").font_size(11.5),
                    syntax_row("明天 14:30", "解析计划日期与时刻"),
                    syntax_row("!1 ~ !4", "设置 P1 至 P4 优先级"),
                    syntax_row("#工作", "归入清单（无则新建）"),
                    syntax_row("@标签", "添加多个分类标签"),
                    syntax_row("每天 / 每周一", "完成自动生成下一期"),
                    syntax_row("~30m / *", "预估耗时 / 置顶重要"),
                ],
            ),
        ],
    )
    .padding("14,16")])
    .id("inspector_slot")
}

fn mini_stat(label: &str, value: usize, color_key: &str) -> PluginUiV2Node {
    ui_v2::box_node(vec![ui_v2::column(
        2.0,
        vec![
            ui_v2::text_variant(&value.to_string(), "title")
                .font_size(16.0)
                .color(color_key)
                .align_h("center"),
            ui_v2::text_variant(label, "caption")
                .font_size(10.5)
                .align_h("center"),
        ],
    )])
    .padding("8,6")
    .radius(TAG_RADIUS)
    .bg("SurfaceMutedBrush")
}

fn native_progress_bar(done: usize, total: usize, fill_hex: &str, height: f64) -> PluginUiV2Node {
    let radius = height / 2.0;
    if total == 0 || done == 0 {
        return ui_v2::box_node(vec![])
            .height(height)
            .radius(radius)
            .bg("SurfaceMutedBrush")
            .align_h("stretch");
    }
    if done >= total {
        return ui_v2::box_node(vec![])
            .height(height)
            .radius(radius)
            .bg(fill_hex)
            .align_h("stretch");
    }
    let rem = total - done;
    let cols = format!("{done}*,{rem}*");
    ui_v2::box_node(vec![ui_v2::grid(
        Some(&cols),
        None,
        vec![ui_v2::box_node(vec![])
            .height(height)
            .radius(radius)
            .bg(fill_hex)
            .col(0)],
    )
    .col_spacing(0.0)])
    .height(height)
    .radius(radius)
    .bg("SurfaceMutedBrush")
    .align_h("stretch")
}

fn syntax_row(token: &str, desc: &str) -> PluginUiV2Node {
    ui_v2::grid(
        Some("Auto,*"),
        None,
        vec![
            rounded_badge(token, "neutral", None).col(0),
            ui_v2::text_variant(desc, "caption")
                .font_size(11.0)
                .margin("8,0,0,0")
                .align_v("center")
                .col(1),
        ],
    )
}

fn settings_row(label: &str, control: PluginUiV2Node) -> PluginUiV2Node {
    ui_v2::grid(
        Some("Auto,*"),
        None,
        vec![
            ui_v2::text_variant(label, "body")
                .font_size(12.0)
                .color("TextSecondaryBrush")
                .align_v("center")
                .col(0),
            control.align_h("right").align_v("center").col(1),
        ],
    )
}

fn split_hhmm(raw: Option<&str>) -> (&str, &str) {
    if let Some(s) = raw.filter(|s| !s.trim().is_empty()) {
        if let Some((h, m)) = s.trim().split_once(':') {
            return (h, m);
        }
    }
    ("", "00")
}

fn date_picker_trigger(date_val: Option<&str>, target: &str, today_days: i64) -> PluginUiV2Node {
    let display = match date_val.filter(|s| !s.trim().is_empty()) {
        Some(ds) => match date::parse_date(ds) {
            Some(days) => {
                let wd = date::weekday_cn(date::iso_weekday(days));
                let _ = today_days;
                format!("{ds} {wd}")
            }
            None => ds.to_string(),
        },
        None => "选择日期…".into(),
    };
    let has_value = date_val.is_some_and(|s| !s.trim().is_empty());

    ui_v2::box_node(vec![ui_v2::grid(
        Some("*,Auto"),
        None,
        vec![
            ui_v2::text_variant(&display, "body")
                .font_size(12.0)
                .color(if has_value { "TextPrimaryBrush" } else { "TextMutedBrush" })
                .align_v("center")
                .col(0),
            ui_v2::icon("down", 10.5)
                .color("TextMutedBrush")
                .margin("6,0,0,0")
                .align_v("center")
                .col(1),
        ],
    )])
    .min_width(134.0)
    .height(28.0)
    .padding("10,0")
    .radius(TAG_RADIUS)
    .bg("SurfaceMutedBrush")
    .hover_bg("InteractionHoverBrush")
    .tooltip("点击打开月历选择器")
    .prop("payload", json!({ "target": target }))
    .on("click", "open_date_picker")
}

fn quick_date_btn(label: &str, date_val: String) -> PluginUiV2Node {
    ui_v2::button(label, "ghost", "set_quick_date")
        .prop("payload", json!({ "date": date_val }))
        .height(24.0)
}

fn view_header_meta(state: &TodoState) -> (String, &'static str, Option<String>) {
    match state.prefs.active_view.as_str() {
        "inbox" => ("收集箱".into(), "download", None),
        "today" => ("今天".into(), "check", None),
        "upcoming" => ("即将到来".into(), "history", None),
        "starred" => ("重要置顶".into(), "pin", None),
        "anytime" => ("随时待做".into(), "folder", None),
        "done" => ("已完成".into(), "resolve", None),
        "insights" => ("统计复盘".into(), "table", None),
        key if key.starts_with("list:") => {
            let lid = &key[5..];
            (state.list_name(lid).to_string(), "columns", Some(lid.to_string()))
        }
        _ => ("今天".into(), "check", None),
    }
}

pub fn collect_filtered_tasks<'a>(
    state: &'a TodoState,
    settings: &PluginSettings,
    today_days: i64,
    search_query: &str,
) -> Vec<&'a Task> {
    let q = search_query.trim().to_ascii_lowercase();
    let tz = settings.utc_offset_hours;
    let mut items: Vec<&Task> = state
        .tasks
        .iter()
        .filter(|t| {
            let in_view = TodoState::view_matches(t, &state.prefs.active_view, today_days)
                || (state.prefs.active_view == "today"
                    && t.status.is_done()
                    && t.completed_day(tz) == Some(today_days));
            if !in_view {
                return false;
            }
            if !state.prefs.filter_tag.is_empty()
                && !t.tags.iter().any(|tg| tg == &state.prefs.filter_tag)
            {
                return false;
            }
            if !state.prefs.filter_priority.is_empty()
                && t.priority.as_str() != state.prefs.filter_priority
            {
                return false;
            }
            if !q.is_empty() {
                let hay = format!(
                    "{} {} {} {}",
                    t.title,
                    t.notes,
                    t.tags.join(" "),
                    t.attachments
                        .iter()
                        .map(|a| a.name.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                )
                .to_ascii_lowercase();
                if !hay.contains(&q) {
                    return false;
                }
            }
            true
        })
        .collect();

    items.sort_by(|a, b| match state.prefs.sort_mode.as_str() {
        "priority" => (a.status.is_done(), a.priority, a.primary_date().unwrap_or("9999-99-99"))
            .cmp(&(b.status.is_done(), b.priority, b.primary_date().unwrap_or("9999-99-99"))),
        "date" => (a.status.is_done(), a.primary_date().unwrap_or("9999-99-99"), a.priority)
            .cmp(&(b.status.is_done(), b.primary_date().unwrap_or("9999-99-99"), b.priority)),
        "created" => (a.status.is_done(), b.created_at).cmp(&(b.status.is_done(), a.created_at)),
        _ => (
            a.status.is_done(),
            !a.is_overdue(today_days),
            !a.starred,
            a.priority,
            a.primary_date().unwrap_or("9999-99-99"),
            a.order,
        )
            .cmp(&(
                b.status.is_done(),
                !b.is_overdue(today_days),
                !b.starred,
                b.priority,
                b.primary_date().unwrap_or("9999-99-99"),
                b.order,
            )),
    });
    items
}
