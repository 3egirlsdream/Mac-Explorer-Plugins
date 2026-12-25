//! Child surface dialogs: Markdown/JSON Import-Export dialog, right-click Quick Add dialog,
//! and native list create/edit FormModal.

use crate::date;
use crate::io;
use crate::model::{TodoState, LIST_COLORS};
use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};

/// Builds a visual Calendar Date Picker `childSurfaceV2` dialog for selecting scheduled/due dates.
pub fn build_date_picker_dialog(
    target_field: &str,
    selected_date: Option<&str>,
    view_year: i32,
    view_month: u32,
    today_days: i64,
) -> PluginSurfaceV2Schema {
    let title = if target_field == "due" {
        "选择截止日期"
    } else {
        "选择计划日期"
    };
    let grid = build_calendar_grid(target_field, selected_date, view_year, view_month, today_days);
    let root = ui_v2::column(
        10.0,
        vec![
            grid,
            ui_v2::divider(false),
            ui_v2::grid(
                Some("Auto,*,Auto"),
                None,
                vec![
                    ui_v2::button("清除日期", "ghost", "dp_clear")
                        .prop("payload", json!({ "target": target_field }))
                        .col(0),
                    ui_v2::button("取消", "secondary", "dp_cancel").col(2),
                ],
            ),
        ],
    )
    .padding("16,12,16,14");

    PluginSurfaceV2Schema::new("date_picker", title)
        .icon("history")
        .presentation("dialog")
        .size(340, 396)
        .min_size(320, 370)
        .size_to_content("height")
        .data("dpTarget", json!(target_field))
        .data("dpSelected", json!(selected_date.unwrap_or("")))
        .data("dpYear", json!(view_year))
        .data("dpMonth", json!(view_month))
        .send_data_keys(&["dpTarget", "dpSelected", "dpYear", "dpMonth"])
        .root(root)
}

/// Builds the patchable calendar body (month nav + quick presets + 6×7 day grid).
pub fn build_calendar_grid(
    target_field: &str,
    selected_date: Option<&str>,
    view_year: i32,
    view_month: u32,
    today_days: i64,
) -> PluginUiV2Node {
    let (prev_y, prev_m) = if view_month == 1 {
        (view_year - 1, 12)
    } else {
        (view_year, view_month - 1)
    };
    let (next_y, next_m) = if view_month == 12 {
        (view_year + 1, 1)
    } else {
        (view_year, view_month + 1)
    };

    let month_nav = ui_v2::grid(
        Some("Auto,*,Auto"),
        None,
        vec![
            ui_v2::button("‹", "ghost", "dp_change_month")
                .prop("payload", json!({ "year": prev_y, "month": prev_m }))
                .width(30.0)
                .height(28.0)
                .col(0),
            ui_v2::text_variant(&format!("{view_year} 年 {view_month:02} 月"), "title")
                .font_size(14.0)
                .align_h("center")
                .align_v("center")
                .col(1),
            ui_v2::button("›", "ghost", "dp_change_month")
                .prop("payload", json!({ "year": next_y, "month": next_m }))
                .width(30.0)
                .height(28.0)
                .col(2),
        ],
    );

    let quick_row = ui_v2::grid(
        Some("*,*,*,*"),
        None,
        vec![
            dp_quick_btn("今天", target_field, today_days).col(0),
            dp_quick_btn("明天", target_field, today_days + 1).col(1),
            dp_quick_btn("后天", target_field, today_days + 2).col(2),
            dp_quick_btn("下周一", target_field, date::upcoming_weekday(today_days, 1, true)).col(3),
        ],
    )
    .col_spacing(5.0);

    let weekday_headers = ["一", "二", "三", "四", "五", "六", "日"]
        .iter()
        .enumerate()
        .map(|(i, lbl)| {
            ui_v2::text_variant(lbl, "caption")
                .font_size(11.0)
                .font_weight("medium")
                .color(if i >= 5 { "TextDisabledBrush" } else { "TextMutedBrush" })
                .align_h("center")
                .col(i as i32)
        })
        .collect();
    let header_grid = ui_v2::grid(Some("*,*,*,*,*,*,*"), None, weekday_headers);

    let first_of_month = date::days_from_civil(view_year, view_month, 1);
    let lead_offset = (date::iso_weekday(first_of_month) - 1) as i64;
    let start_day = first_of_month - lead_offset;
    let selected_days = selected_date.and_then(date::parse_date);

    let mut week_rows = Vec::with_capacity(6);
    for week in 0..6 {
        let mut cells = Vec::with_capacity(7);
        for dow in 0..7 {
            let day_num = start_day + (week * 7 + dow) as i64;
            let (_y, m, d) = date::civil_from_days(day_num);
            let in_month = m == view_month;
            let is_selected = selected_days == Some(day_num);
            let is_today = day_num == today_days;
            let date_str = date::format_date(day_num);

            let (bg, fg, weight) = if is_selected {
                ("AccentBrush", "#FFFFFF", "semibold")
            } else if is_today {
                ("InteractionSelectedBrush", "AccentBrush", "semibold")
            } else if in_month {
                ("#00000000", "TextPrimaryBrush", "regular")
            } else {
                ("#00000000", "TextDisabledBrush", "regular")
            };

            let cell = ui_v2::box_node(vec![ui_v2::text_variant(&d.to_string(), "body")
                .font_size(12.5)
                .font_weight(weight)
                .color(fg)
                .align_h("center")
                .align_v("center")])
            .height(32.0)
            .radius(crate::ui::TAG_RADIUS)
            .bg(bg)
            .hover_bg(if is_selected { "AccentHoverBrush" } else { "InteractionHoverBrush" })
            .prop("payload", json!({ "target": target_field, "date": date_str }))
            .on("click", "dp_pick_date")
            .col(dow as i32);
            cells.push(cell);
        }
        week_rows.push(ui_v2::grid(Some("*,*,*,*,*,*,*"), None, cells).col_spacing(3.0));
    }

    ui_v2::column(
        8.0,
        vec![
            month_nav,
            quick_row,
            header_grid,
            ui_v2::column(3.0, week_rows),
        ],
    )
    .id("dp_calendar_slot")
}

fn dp_quick_btn(label: &str, target_field: &str, day_num: i64) -> PluginUiV2Node {
    let ds = date::format_date(day_num);
    ui_v2::box_node(vec![ui_v2::text_variant(label, "caption")
        .font_size(11.5)
        .font_weight("medium")
        .color("TextSecondaryBrush")
        .align_h("center")
        .align_v("center")])
    .padding("4,5")
    .radius(crate::ui::TAG_RADIUS)
    .bg("SurfaceMutedBrush")
    .hover_bg("InteractionHoverBrush")
    .prop("payload", json!({ "target": target_field, "date": ds }))
    .on("click", "dp_pick_date")
}

/// Builds the Import/Export dialog (`childSurfaceV2`) with Markdown preview and JSON backup tabs.
pub fn build_io_dialog(state: &TodoState, _today_days: i64) -> PluginSurfaceV2Schema {
    let refs: Vec<&crate::model::Task> = state.tasks.iter().collect();
    let md_text = io::export_markdown(state, &refs, "Mac Explorer 待办清单");
    let json_text = io::export_json(state).unwrap_or_else(|_| "{}".into());

    let tab_export_md = ui_v2::column(
        10.0,
        vec![
            ui_v2::row(
                8.0,
                vec![
                    ui_v2::button("复制 Markdown", "primary", "io_copy_md"),
                    ui_v2::button("复制 JSON 备份", "secondary", "io_copy_json"),
                ],
            ),
            ui_v2::scroll(vec![ui_v2::markdown("exportMd")]).height(340.0),
        ],
    )
    .padding("0,8,0,0")
    .tab("export_md", "Markdown 预览");

    let tab_export_json = ui_v2::column(
        10.0,
        vec![
            ui_v2::button("复制 JSON 备份", "primary", "io_copy_json").align_h("left"),
            ui_v2::scroll(vec![ui_v2::code_block("exportJson", "json")]).height(340.0),
        ],
    )
    .padding("0,8,0,0")
    .tab("export_json", "JSON 备份");

    let tab_import = ui_v2::column(
        10.0,
        vec![
            ui_v2::text_variant(
                "粘贴 Markdown 清单（`- [ ] 任务`）或 JSON 备份内容，系统会自动识别并保留子任务与备注。",
                "muted",
            )
            .wrap_text(true),
            ui_v2::multiline_input(
                "- [ ] 明天 10:00 评审需求 !1 #工作 @产品\n  - [ ] 准备演示文档",
                240.0,
                "ioImportText",
            )
            .id("io_import_box"),
            ui_v2::row(
                8.0,
                vec![
                    ui_v2::button("从剪贴板填入", "secondary", "io_paste_clipboard"),
                    ui_v2::button("开始导入", "primary", "io_run_import"),
                ],
            )
            .align_h("right"),
        ],
    )
    .padding("0,8,0,0")
    .tab("import", "导入");

    let root = ui_v2::column(
        10.0,
        vec![ui_v2::tabs("ioMode", vec![tab_export_md, tab_export_json, tab_import])],
    )
    .padding("16,10,16,16");

    PluginSurfaceV2Schema::new("io_dialog", "导入与导出")
        .subtitle(format!("共 {} 条待办 · {} 个清单", state.tasks.len(), state.lists.len()))
        .icon("save")
        .presentation("dialog")
        .size(640, 490)
        .min_size(480, 380)
        .data("ioMode", json!("export_md"))
        .data("exportMd", json!(md_text))
        .data("exportJson", json!(json_text))
        .data("ioImportText", json!(""))
        .send_data_keys(&["ioMode", "ioImportText"])
        .root(root)
}

/// Compact dialog triggered from Finder context submenu: "添加到待办清单…".
/// Supports both creating a brand-new task and attaching selected items to an existing task.
pub fn build_quick_add_dialog(
    state: &TodoState,
    inv: &PluginInvocation,
    today_days: i64,
) -> PluginSurfaceV2Schema {
    let default_title = if inv.files.len() == 1 {
        let name = inv.files[0].display_name();
        if inv.files[0].is_directory {
            format!("整理目录「{name}」")
        } else {
            format!("处理文件「{name}」")
        }
    } else {
        format!("处理 {} 个选中文件", inv.files.len())
    };

    // Default the target list to the currently viewed custom list so newly added tasks appear right in context.
    let default_list_id = state
        .prefs
        .active_view
        .strip_prefix("list:")
        .filter(|lid| state.lists.iter().any(|l| l.id == *lid))
        .unwrap_or("inbox")
        .to_string();

    let default_target_task_id = if !state.prefs.selected_task_id.is_empty()
        && state.tasks.iter().any(|t| t.id == state.prefs.selected_task_id)
    {
        state.prefs.selected_task_id.clone()
    } else {
        state
            .tasks
            .iter()
            .find(|t| !t.status.is_done())
            .or_else(|| state.tasks.first())
            .map(|t| t.id.clone())
            .unwrap_or_default()
    };

    let mut chip_children: Vec<PluginUiV2Node> = inv
        .files
        .iter()
        .take(5)
        .map(|f| {
            crate::ui::rounded_badge(
                &f.display_name(),
                "neutral",
                Some(if f.is_directory { "folder" } else { "file" }),
            )
        })
        .collect();
    if inv.files.len() > 5 {
        chip_children.push(
            ui_v2::text_variant(&format!("等 {} 项", inv.files.len()), "caption").align_v("center"),
        );
    }

    let mode_seg = ui_v2::segmented_stretch(
        vec![
            ui_option("new", "新建待办"),
            ui_option("attach", "关联到已有待办"),
        ],
        "qaMode",
    )
    .on("change", "qa_mode_change");

    let mode_body = build_quick_add_mode_body(state, "new", inv.files.len(), today_days);

    let root = ui_v2::column(
        10.0,
        vec![
            ui_v2::wrap(6.0, chip_children),
            mode_seg,
            mode_body,
        ],
    )
    .padding("16,12,16,16");

    let serialized_files: Vec<Value> = inv
        .files
        .iter()
        .map(|f| {
            json!({
                "path": f.path,
                "name": f.display_name(),
                "isDir": f.is_directory,
            })
        })
        .collect();

    PluginSurfaceV2Schema::new("quick_add", "添加到待办清单")
        .subtitle(format!("将关联 {} 个项目", inv.files.len()))
        .icon("check")
        .presentation("dialog")
        .size(490, 410)
        .min_size(420, 300)
        .size_to_content("height")
        .data("qaMode", json!("new"))
        .data("qaTitle", json!(default_title))
        .data("qaListId", json!(default_list_id))
        .data("qaPriority", json!("p2"))
        .data("qaDate", json!(date::format_date(today_days)))
        .data("qaHour", json!(""))
        .data("qaMinute", json!("00"))
        .data("qaNotes", json!(""))
        .data("qaTargetTaskId", json!(default_target_task_id))
        .data("qaFileCount", json!(inv.files.len()))
        .data("qaFiles", Value::Array(serialized_files))
        .send_data_keys(&[
            "qaMode",
            "qaTitle",
            "qaListId",
            "qaPriority",
            "qaDate",
            "qaHour",
            "qaMinute",
            "qaNotes",
            "qaTargetTaskId",
            "qaFileCount",
            "qaFiles",
        ])
        .root(root)
}

/// Patchable body of the right-click dialog swapped incrementally when toggling New vs Attach mode.
pub fn build_quick_add_mode_body(
    state: &TodoState,
    mode: &str,
    file_count: usize,
    today_days: i64,
) -> PluginUiV2Node {
    if mode == "attach" {
        let mut sorted_tasks: Vec<&crate::model::Task> = state.tasks.iter().collect();
        sorted_tasks.sort_by_key(|t| {
            let is_sel = t.id == state.prefs.selected_task_id;
            (t.status.is_done(), !is_sel, t.order)
        });
        let task_opts: Vec<Value> = sorted_tasks
            .iter()
            .map(|t| {
                let list_name = state.list_name(&t.list_id);
                let title: String = if t.title.chars().count() > 26 {
                    format!("{}…", t.title.chars().take(25).collect::<String>())
                } else {
                    t.title.clone()
                };
                let status_suffix = if t.status.is_done() { " · 已完成" } else { "" };
                let label = format!("{title}（{list_name}{status_suffix}）");
                ui_option(&t.id, &label)
            })
            .collect();

        let has_tasks = !task_opts.is_empty();
        let card = if has_tasks {
            ui_v2::card(
                "12,12",
                vec![
                    ui_v2::grid(
                        Some("Auto,*"),
                        None,
                        vec![
                            ui_v2::text_variant("目标待办", "caption")
                                .align_v("center")
                                .margin("0,0,8,0")
                                .col(0),
                            ui_v2::select(task_opts, "qaTargetTaskId").col(1),
                        ],
                    ),
                    ui_v2::divider(false),
                    ui_v2::text_variant(
                        &format!("将把上述 {file_count} 个项目追加到所选待办的「关联文件与目录」中，自动跳过重复路径。"),
                        "muted",
                    )
                    .font_size(11.5)
                    .wrap_text(true),
                ],
            )
        } else {
            ui_v2::card(
                "12,12",
                vec![ui_v2::text_variant(
                    "当前还没有可关联的待办，请切换到「新建待办」创建。",
                    "muted",
                )
                .wrap_text(true)],
            )
        };

        return ui_v2::column(
            10.0,
            vec![
                card,
                ui_v2::row(
                    8.0,
                    vec![
                        ui_v2::button("取消", "secondary", "qa_cancel"),
                        ui_v2::button("关联到待办", "primary", "qa_submit")
                            .enabled(PluginUiV2Binding::expr(if has_tasks { "true" } else { "false" })),
                    ],
                )
                .align_h("right"),
            ],
        )
        .id("qa_mode_body_slot");
    }

    let mut list_opts = vec![ui_option("inbox", "收集箱")];
    for l in &state.lists {
        list_opts.push(ui_option(&l.id, &l.name));
    }

    let mut date_opts = vec![ui_option("", "不设置日期")];
    for offset in 0..30i64 {
        let d = today_days + offset;
        let val = date::format_date(d);
        let (_, m, day) = date::civil_from_days(d);
        let wd = date::weekday_cn(date::iso_weekday(d));
        let lbl = match offset {
            0 => format!("今天 ({m}/{day} {wd})"),
            1 => format!("明天 ({m}/{day} {wd})"),
            2 => format!("后天 ({m}/{day} {wd})"),
            _ => format!("{m}月{day}日 {wd}"),
        };
        date_opts.push(ui_option(&val, &lbl));
    }

    let mut hour_opts = vec![ui_option("", "无")];
    for h in 0..24u32 {
        let v = format!("{h:02}");
        hour_opts.push(ui_option(&v, &format!("{v}时")));
    }
    let mut min_opts = Vec::with_capacity(12);
    for m in (0..60u32).step_by(5) {
        let v = format!("{m:02}");
        min_opts.push(ui_option(&v, &format!("{v}分")));
    }

    let card = ui_v2::card(
        "12,10",
        vec![
            ui_v2::text_input("输入待办标题…", "qaTitle")
                .id("qa_title_input")
                .prop("inline", json!(true))
                .on("submit", "qa_submit"),
            ui_v2::divider(false),
            ui_v2::grid(
                Some("Auto,*,Auto,*"),
                None,
                vec![
                    ui_v2::text_variant("清单", "caption")
                        .align_v("center")
                        .margin("0,0,8,0")
                        .col(0),
                    ui_v2::select(list_opts, "qaListId").col(1),
                    ui_v2::text_variant("优先级", "caption")
                        .align_v("center")
                        .margin("12,0,8,0")
                        .col(2),
                    ui_v2::select(
                        vec![
                            ui_option("p1", "P1 紧急"),
                            ui_option("p2", "P2 重要"),
                            ui_option("p3", "P3 普通"),
                            ui_option("p4", "P4 无"),
                        ],
                        "qaPriority",
                    )
                    .col(3),
                ],
            ),
            ui_v2::divider(false),
            ui_v2::grid(
                Some("Auto,*"),
                None,
                vec![
                    ui_v2::text_variant("日期", "caption")
                        .align_v("center")
                        .margin("0,0,8,0")
                        .col(0),
                    ui_v2::select(date_opts, "qaDate").col(1),
                ],
            ),
            ui_v2::divider(false),
            ui_v2::grid(
                Some("Auto,*,Auto,*"),
                None,
                vec![
                    ui_v2::text_variant("时刻", "caption")
                        .align_v("center")
                        .margin("0,0,8,0")
                        .col(0),
                    ui_v2::select(hour_opts, "qaHour").col(1),
                    ui_v2::text_variant(":", "caption")
                        .align_v("center")
                        .margin("6,0")
                        .col(2),
                    ui_v2::select(min_opts, "qaMinute").col(3),
                ],
            ),
            ui_v2::divider(false),
            ui_v2::multiline_input("备注（可选）", 64.0, "qaNotes")
                .prop("inline", json!(true)),
        ],
    );

    ui_v2::column(
        10.0,
        vec![
            card,
            ui_v2::row(
                8.0,
                vec![
                    ui_v2::button("取消", "secondary", "qa_cancel"),
                    ui_v2::button("新建并关联", "primary", "qa_submit"),
                ],
            )
            .align_h("right"),
        ],
    )
    .id("qa_mode_body_slot")
}

/// Builds a native `PluginFormSchema` modal for creating or editing a project list.
pub fn build_list_form(existing: Option<&crate::model::ProjectList>) -> PluginFormSchema {
    let color_options: Vec<PluginSelectOption> = LIST_COLORS
        .iter()
        .map(|(hex, name)| PluginSelectOption {
            value: (*hex).to_string(),
            label: (*name).to_string(),
            description: None,
        })
        .collect();

    let mut fields = vec![
        PluginFormField {
            id: "name".into(),
            field_type: "text".into(),
            label: "清单名称".into(),
            description: None,
            placeholder: Some("例如：工作、设计、阅读".into()),
            required: true,
            secret: false,
            read_only: false,
            default: existing.map(|l| json!(l.name)),
            min: None,
            max: None,
            step: None,
            suffix: None,
            aspect_ratio_group: None,
            options: None,
        },
        PluginFormField {
            id: "color".into(),
            field_type: "select".into(),
            label: "标识颜色".into(),
            description: None,
            placeholder: None,
            required: true,
            secret: false,
            read_only: false,
            default: Some(json!(existing.map(|l| l.color.as_str()).unwrap_or("#007AFF"))),
            min: None,
            max: None,
            step: None,
            suffix: None,
            aspect_ratio_group: None,
            options: Some(color_options),
        },
    ];
    if let Some(l) = existing {
        fields.push(PluginFormField {
            id: "listId".into(),
            field_type: "text".into(),
            label: "清单 ID".into(),
            description: None,
            placeholder: None,
            required: false,
            secret: false,
            read_only: true,
            default: Some(json!(l.id)),
            min: None,
            max: None,
            step: None,
            suffix: None,
            aspect_ratio_group: None,
            options: None,
        });
    }

    PluginFormSchema {
        title: if existing.is_some() { "编辑清单".into() } else { "新建清单".into() },
        subtitle: None,
        submit_label: Some("保存".into()),
        cancel_label: Some("取消".into()),
        sections: Vec::new(),
        fields,
        initial_values: None,
    }
}
