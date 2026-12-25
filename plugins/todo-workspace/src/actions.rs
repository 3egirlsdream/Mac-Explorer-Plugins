//! Event dispatch and state mutations for workspace, focus timer, IO dialog, and quick-add dialog.

use crate::date;
use crate::dialogs;
use crate::io;
use crate::model::{
    Attachment, PluginSettings, Priority, ProjectList, Subtask, Task, TaskStatus, TodoState,
    LIST_COLORS,
};
use crate::nlp;
use crate::ui;
use macexplorer_plugin_sdk::*;
use serde_json::json;

pub fn handle_event(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    let culture = (!req.invocation.culture.is_empty()).then_some(req.invocation.culture.as_str());
    let settings = PluginSettings::load(culture);
    let now = date::now_unix_secs();
    let today = date::local_days_from_unix(now, settings.utc_offset_hours);

    // Ultra-cheap idle check for visible workspace tab: skip parsing todo_state_v1 unless day or revision changed.
    let is_workspace = !matches!(req.surface_id.as_str(), "date_picker" | "io_dialog" | "quick_add");
    if is_workspace
        && req.action_id == "refresh"
        && req.event_type.as_deref() == Some("timer")
    {
        let cur_rev = crate::model::current_rev() as i64;
        if req.data_i64("renderedDay") == Some(today) && req.data_i64("renderedRev") == Some(cur_rev) {
            return SurfaceV2Patch::new().build();
        }
    }

    let (mut state, _) = TodoState::load_or_seed(settings.utc_offset_hours);

    let search = req.data_str("searchQuery").unwrap_or("").to_string();
    let qa_text = req.data_str("quickAddText").unwrap_or("").to_string();

    let patch = match req.surface_id.as_str() {
        "date_picker" => handle_date_picker_event(&mut state, settings, req, today),
        "io_dialog" => handle_io_event(&mut state, &settings, req, today, now),
        "quick_add" => handle_quick_add_dialog_event(&mut state, req, today, now),
        _ => handle_workspace_event(&mut state, &settings, req, today, now, &search, &qa_text),
    };
    patch.build()
}

#[derive(Clone, Copy, Default)]
struct PatchScope {
    brand: bool,
    nav: bool,
    footer: bool,
    header: bool,
    top: bool,
    body: bool,
    inspector: bool,
    inspector_header: bool,
    inspector_attrs: bool,
    inspector_tags: bool,
    inspector_subtasks: bool,
    inspector_attach: bool,
    inspector_status: bool,
    clear_qa: bool,
    clear_search: bool,
    clear_tag: bool,
    clear_subtask: bool,
}

impl PatchScope {
    const ALL_NON_BRAND: Self = Self {
        brand: false,
        nav: true,
        footer: true,
        header: true,
        top: true,
        body: true,
        inspector: true,
        inspector_header: false,
        inspector_attrs: false,
        inspector_tags: false,
        inspector_subtasks: false,
        inspector_attach: false,
        inspector_status: false,
        clear_qa: false,
        clear_search: false,
        clear_tag: false,
        clear_subtask: false,
    };
    const ALL_CHECK_BRAND: Self = Self {
        brand: true,
        nav: true,
        footer: true,
        header: true,
        top: true,
        body: true,
        inspector: true,
        inspector_header: false,
        inspector_attrs: false,
        inspector_tags: false,
        inspector_subtasks: false,
        inspector_attach: false,
        inspector_status: false,
        clear_qa: false,
        clear_search: false,
        clear_tag: false,
        clear_subtask: false,
    };
}

fn patch_slots(
    state: &TodoState,
    settings: &PluginSettings,
    req: &PluginSurfaceV2EventRequest,
    today: i64,
    search: &str,
    qa_text: &str,
    scope: PatchScope,
) -> SurfaceV2Patch {
    let mut patch = SurfaceV2Patch::new();
    let eff_search = if scope.clear_search { "" } else { search };
    let eff_qa = if scope.clear_qa { "" } else { qa_text };

    if scope.clear_search {
        patch = patch.set("searchQuery", json!(""));
    }
    if scope.clear_qa {
        patch = patch.set("quickAddText", json!(""));
    }
    if scope.clear_tag {
        patch = patch.set("newTagText", json!(""));
    }
    if scope.clear_subtask {
        patch = patch.set("newSubtaskText", json!(""));
    }
    patch = patch
        .set("renderedDay", json!(today))
        .set("renderedRev", json!(crate::model::current_rev()));

    // Only rebuild the left-rail SVG progress ring when its displayed count or goal actually changes.
    if scope.brand {
        let done_today = state.completed_count_on(today, settings.utc_offset_hours) as i64;
        let goal = settings.daily_goal.max(1) as i64;
        let prev_done = req.data_i64("renderedDoneToday");
        let prev_goal = req.data_i64("renderedDailyGoal");
        if prev_done != Some(done_today) || prev_goal != Some(goal) {
            patch = patch
                .set("renderedDoneToday", json!(done_today))
                .set("renderedDailyGoal", json!(goal))
                .replace_node("rail_brand_slot", ui::build_rail_brand(state, settings, today));
        }
    }
    if scope.nav {
        patch = patch.replace_node("rail_nav_slot", ui::build_rail_nav(state, today));
    }
    if scope.footer {
        patch = patch.replace_node("rail_footer_slot", ui::build_rail_footer(state));
    }
    if scope.header {
        patch = patch.replace_node(
            "center_header_slot",
            ui::build_center_header(state, settings, today, eff_search),
        );
    }
    if scope.top {
        patch = patch.replace_node(
            "center_top_slot",
            ui::build_center_top(state, today, eff_search, eff_qa),
        );
    }
    if scope.body {
        patch = patch.replace_node(
            "center_body_slot",
            ui::build_center_body(state, settings, today, eff_search),
        );
    }

    let selected_task = state.tasks.iter().find(|t| t.id == state.prefs.selected_task_id);
    if scope.inspector {
        let prev_tid = req.data_str("renderedInspectorTaskId").unwrap_or("");
        let cur_tid = selected_task.map(|t| t.id.as_str()).unwrap_or("");
        // Preserve the right inspector ScrollViewer whenever the same task stays open!
        if let Some(task) = selected_task {
            if !prev_tid.is_empty() && prev_tid == cur_tid {
                patch = patch
                    .set("inspectorStatus", json!(task.status.as_str()))
                    .set("editScheduled", json!(task.scheduled_date.clone().unwrap_or_default()))
                    .set("editDue", json!(task.due_date.clone().unwrap_or_default()))
                    .set("editListId", json!(task.list_id))
                    .set("editPriority", json!(task.priority.as_str()))
                    .set("editRecurrence", json!(task.recurrence))
                    .replace_node("inspector_header_slot", ui::build_inspector_header(task))
                    .replace_node("inspector_attrs_slot", ui::build_inspector_attrs(state, task, today))
                    .replace_node("inspector_tags_slot", ui::build_inspector_tags(task))
                    .replace_node("inspector_subtasks_slot", ui::build_inspector_subtasks(task))
                    .replace_node("inspector_attach_slot", ui::build_inspector_attachments(task));
            } else {
                patch = patch
                    .set("renderedInspectorTaskId", json!(cur_tid))
                    .merge_map(ui::build_inspector_data_model(state))
                    .replace_node("inspector_slot", ui::build_inspector_content(state, settings, today));
            }
        } else {
            patch = patch
                .set("renderedInspectorTaskId", json!(""))
                .merge_map(ui::build_inspector_data_model(state))
                .replace_node("inspector_slot", ui::build_inspector_content(state, settings, today));
        }
    } else if let Some(task) = selected_task {
        if scope.inspector_status {
            patch = patch.set("inspectorStatus", json!(task.status.as_str()));
        }
        if scope.inspector_header {
            patch = patch.replace_node("inspector_header_slot", ui::build_inspector_header(task));
        }
        if scope.inspector_attrs {
            patch = patch
                .set("editScheduled", json!(task.scheduled_date.clone().unwrap_or_default()))
                .set("editDue", json!(task.due_date.clone().unwrap_or_default()))
                .replace_node("inspector_attrs_slot", ui::build_inspector_attrs(state, task, today));
        }
        if scope.inspector_tags {
            patch = patch.replace_node("inspector_tags_slot", ui::build_inspector_tags(task));
        }
        if scope.inspector_subtasks {
            patch = patch.replace_node("inspector_subtasks_slot", ui::build_inspector_subtasks(task));
        }
        if scope.inspector_attach {
            patch = patch.replace_node("inspector_attach_slot", ui::build_inspector_attachments(task));
        }
    }
    patch
}

fn handle_workspace_event(
    state: &mut TodoState,
    settings: &PluginSettings,
    req: &PluginSurfaceV2EventRequest,
    today: i64,
    now: i64,
    search: &str,
    qa_text: &str,
) -> SurfaceV2Patch {
    match req.action_id.as_str() {
        "refresh" => {
            if req.event_type.as_deref() == Some("timer") {
                let cur_rev = crate::model::current_rev() as i64;
                let day_same = req.data_i64("renderedDay") == Some(today);
                let rev_same = req.data_i64("renderedRev") == Some(cur_rev);
                if day_same && rev_same {
                    return SurfaceV2Patch::new();
                }
                // External update (e.g. Finder right-click Add to TODO): perform a single non-disruptive
                // in-place sync without resetting active view, quick-add draft, search text, or scroll offset.
                let mut p = patch_slots(
                    state,
                    settings,
                    req,
                    today,
                    search,
                    qa_text,
                    PatchScope {
                        brand: true,
                        nav: true,
                        footer: true,
                        header: true,
                        top: !day_same,
                        body: true,
                        inspector: true,
                        ..Default::default()
                    },
                );
                if !rev_same && req.data_i64("renderedRev").is_some() {
                    p = p.toast("已同步最新待办变更", "info");
                }
                return p;
            }
            patch_slots(state, settings, req, today, search, qa_text, PatchScope::ALL_CHECK_BRAND)
        }
        "focus_quick_add" => {
            if state.prefs.active_view == "insights" || state.prefs.active_view == "done" {
                state.prefs.active_view = "today".into();
                let _ = state.save();
                return patch_slots(
                    state,
                    settings,
                    req,
                    today,
                    search,
                    qa_text,
                    PatchScope {
                        nav: true,
                        header: true,
                        top: true,
                        body: true,
                        ..Default::default()
                    },
                )
                .set("activeView", json!("today"))
                .focus("quick_add_input");
            }
            SurfaceV2Patch::new().focus("quick_add_input")
        }
        "focus_search" => SurfaceV2Patch::new().focus("search_input"),
        "search_change" => {
            let body = ui::build_center_body(state, settings, today, search);
            SurfaceV2Patch::new().replace_node("center_body_slot", body)
        }
        "quick_add_preview" => {
            let preview = ui::build_quick_add_preview(qa_text, today);
            SurfaceV2Patch::new().replace_node("qa_preview_slot", preview)
        }
        "clear_search" => {
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    header: true,
                    top: true,
                    body: true,
                    clear_search: true,
                    ..Default::default()
                },
            )
        }
        "clear_tag_filter" => {
            state.prefs.filter_tag.clear();
            let _ = state.save();
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    header: true,
                    top: true,
                    body: true,
                    ..Default::default()
                },
            )
        }
        "clear_priority_filter" => {
            state.prefs.filter_priority.clear();
            let _ = state.save();
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    header: true,
                    top: true,
                    body: true,
                    ..Default::default()
                },
            )
        }
        "clear_all_filters" => {
            state.prefs.filter_tag.clear();
            state.prefs.filter_priority.clear();
            let _ = state.save();
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    header: true,
                    top: true,
                    body: true,
                    clear_search: true,
                    ..Default::default()
                },
            )
        }
        "toggle_tag_filter" => {
            let tag = req.payload_str("tag").unwrap_or("");
            if state.prefs.filter_tag == tag {
                state.prefs.filter_tag.clear();
            } else {
                state.prefs.filter_tag = tag.to_string();
            }
            let _ = state.save();
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    header: true,
                    top: true,
                    body: true,
                    ..Default::default()
                },
            )
        }
        "select_view" => {
            if let Some(view) = req.payload_str("view") {
                state.prefs.active_view = view.to_string();
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    header: true,
                    top: true,
                    body: true,
                    ..Default::default()
                },
            )
            .set("activeView", json!(state.prefs.active_view))
        }
        "nav_inbox" | "nav_today" | "nav_upcoming" | "nav_starred" | "nav_insights" => {
            let v = &req.action_id[4..];
            state.prefs.active_view = v.to_string();
            let _ = state.save();
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    header: true,
                    top: true,
                    body: true,
                    ..Default::default()
                },
            )
            .set("activeView", json!(state.prefs.active_view))
        }
        "change_layout" => {
            if let Some(mode) = req.payload_str("value").or_else(|| req.data_str("layoutMode")) {
                state.prefs.layout_mode = mode.to_string();
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    body: true,
                    ..Default::default()
                },
            )
            .set("layoutMode", json!(state.prefs.layout_mode))
        }
        "change_sort" => {
            if let Some(mode) = req.payload_str("value").or_else(|| req.data_str("sortMode")) {
                state.prefs.sort_mode = mode.to_string();
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    body: true,
                    ..Default::default()
                },
            )
            .set("sortMode", json!(state.prefs.sort_mode))
        }
        "toggle_completed_expanded" => {
            let exp = req.payload_bool("value").unwrap_or(!state.prefs.completed_expanded);
            state.prefs.completed_expanded = exp;
            let _ = state.save();
            SurfaceV2Patch::new()
        }
        "quick_add" => {
            let raw = req
                .payload_str("value")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(qa_text)
                .trim();
            if raw.is_empty() {
                return SurfaceV2Patch::new().toast("请输入待办标题", "info").focus("quick_add_input");
            }
            let parsed = nlp::parse_quick_add(raw, today);
            state.push_undo(format!("添加「{}」", parsed.title));
            let list_id = if let Some(ref name) = parsed.list_name {
                state.ensure_list_by_name(name)
            } else if let Some(lid) = state.prefs.active_view.strip_prefix("list:") {
                lid.to_string()
            } else {
                "inbox".into()
            };
            let scheduled = parsed.scheduled_date.clone().or_else(|| {
                if state.prefs.active_view == "today" {
                    Some(date::format_date(today))
                } else {
                    None
                }
            });
            let starred = parsed.starred || state.prefs.active_view == "starred";
            let tid = state.next_id("t");
            let order = 0;
            for t in &mut state.tasks {
                t.order += 1;
            }
            let new_task = Task {
                id: tid.clone(),
                title: parsed.title.clone(),
                notes: String::new(),
                list_id,
                status: TaskStatus::Todo,
                priority: parsed.priority.unwrap_or(Priority::P4),
                starred,
                scheduled_date: scheduled,
                due_date: None,
                due_time: parsed.due_time,
                recurrence: parsed.recurrence.unwrap_or_default(),
                estimate_minutes: parsed.estimate_minutes,
                tags: parsed.tags,
                subtasks: Vec::new(),
                attachments: Vec::new(),
                created_at: now,
                completed_at: None,
                order,
                is_sample: false,
            };
            state.tasks.insert(0, new_task);
            state.prefs.selected_task_id = tid;
            let _ = state.save();
            let toast_msg = format!("已添加「{}」", parsed.title);
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    footer: true,
                    header: true,
                    top: true,
                    body: true,
                    inspector: true,
                    clear_qa: true,
                    ..Default::default()
                },
            )
            .toast(toast_msg, "success")
            .focus("quick_add_input")
        }
        "select_task" => {
            if let Some(tid) = req.payload_str("taskId") {
                state.prefs.selected_task_id = tid.to_string();
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    body: true,
                    inspector: true,
                    ..Default::default()
                },
            )
        }
        "toggle_task" => {
            let Some(tid) = req.payload_str("taskId") else {
                return SurfaceV2Patch::new();
            };
            let res = state.toggle_task_done(tid, today, now);
            let _ = state.save();
            let mut p = patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    brand: true,
                    nav: true,
                    footer: true,
                    header: true,
                    body: true,
                    inspector: state.prefs.selected_task_id.is_empty(),
                    inspector_status: tid == state.prefs.selected_task_id,
                    ..Default::default()
                },
            );
            if let Some((done, spawned)) = res {
                if let Some(nd) = spawned {
                    p = p.toast(format!("已完成，已自动生成下一期（{nd}）"), "success");
                } else if done {
                    p = p.toast("已完成（⌘Z 可撤销）", "success");
                }
            }
            p
        }
        "set_task_status" => {
            let mut changed_selected = false;
            if let (Some(tid), Some(st_raw)) = (req.payload_str("taskId"), req.payload_str("status")) {
                apply_status_change(state, tid, TaskStatus::from_str(st_raw), today, now);
                changed_selected = tid == state.prefs.selected_task_id;
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    brand: true,
                    nav: true,
                    footer: true,
                    header: true,
                    body: true,
                    inspector: state.prefs.selected_task_id.is_empty(),
                    inspector_status: changed_selected,
                    ..Default::default()
                },
            )
        }
        "change_inspector_status" => {
            let tid = state.prefs.selected_task_id.clone();
            if !tid.is_empty() {
                if let Some(st_raw) = req.payload_str("value") {
                    apply_status_change(state, &tid, TaskStatus::from_str(st_raw), today, now);
                    let _ = state.save();
                }
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    brand: true,
                    nav: true,
                    footer: true,
                    header: true,
                    body: true,
                    inspector_status: true,
                    ..Default::default()
                },
            )
        }
        "toggle_star" => {
            let tid = req
                .payload_str("taskId")
                .map(|s| s.to_string())
                .unwrap_or_else(|| state.prefs.selected_task_id.clone());
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == tid) {
                t.starred = !t.starred;
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    body: true,
                    inspector_header: tid == state.prefs.selected_task_id,
                    ..Default::default()
                },
            )
        }
        "save_title" => {
            let val = req
                .payload_str("value")
                .or_else(|| req.data_str("editTitle"))
                .unwrap_or("")
                .trim();
            if !val.is_empty() {
                if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                    if t.title != val {
                        t.title = val.to_string();
                        t.is_sample = false;
                        let _ = state.save();
                        // Avoid tearing down the focused TextBox mid-typing; only refresh center list.
                        let body = ui::build_center_body(state, settings, today, search);
                        return SurfaceV2Patch::new().replace_node("center_body_slot", body);
                    }
                }
            }
            SurfaceV2Patch::new()
        }
        "save_notes" => {
            let val = req
                .payload_str("value")
                .or_else(|| req.data_str("editNotes"))
                .unwrap_or("");
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                if t.notes != val {
                    t.notes = val.to_string();
                    let _ = state.save();
                }
            }
            SurfaceV2Patch::new()
        }
        "save_list" => {
            let lid = req
                .payload_str("value")
                .or_else(|| req.data_str("editListId"))
                .unwrap_or("inbox");
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                t.list_id = lid.to_string();
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    header: true,
                    body: true,
                    ..Default::default()
                },
            )
        }
        "save_priority" => {
            if let Some(pr) = req.payload_str("value").or_else(|| req.payload_str("priority")).or_else(|| req.data_str("editPriority")) {
                if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                    t.priority = Priority::from_str(pr);
                    let _ = state.save();
                }
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    body: true,
                    ..Default::default()
                },
            )
        }
        "set_quick_date" => {
            let d = req.payload_str("date").unwrap_or("").trim();
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                t.scheduled_date = if d.is_empty() { None } else { Some(d.to_string()) };
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    header: true,
                    body: true,
                    inspector_attrs: true,
                    ..Default::default()
                },
            )
        }
        "save_scheduled" => save_date_field(state, settings, req, today, search, qa_text, true),
        "save_due" => save_date_field(state, settings, req, today, search, qa_text, false),
        "open_date_picker" => {
            let target = req.payload_str("target").unwrap_or("scheduled");
            let current_date = state
                .tasks
                .iter()
                .find(|t| t.id == state.prefs.selected_task_id)
                .and_then(|t| {
                    if target == "due" {
                        t.due_date.as_deref()
                    } else {
                        t.scheduled_date.as_deref()
                    }
                });
            let anchor_days = current_date.and_then(date::parse_date).unwrap_or(today);
            let (vy, vm, _) = date::civil_from_days(anchor_days);
            let dlg = dialogs::build_date_picker_dialog(target, current_date, vy, vm, today);
            SurfaceV2Patch::new().child_surface(dlg)
        }
        "save_time_parts" => {
            let hour = req.data_str("editTimeHour").unwrap_or("").trim();
            let minute = req.data_str("editTimeMinute").unwrap_or("00").trim();
            let next_time = if hour.is_empty() {
                None
            } else {
                let candidate = format!("{hour}:{minute}");
                date::parse_time(&candidate)
            };
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                t.due_time = next_time;
                let _ = state.save();
            }
            let body = ui::build_center_body(state, settings, today, search);
            SurfaceV2Patch::new().replace_node("center_body_slot", body)
        }
        "save_time" => {
            let raw = req
                .payload_str("value")
                .or_else(|| req.data_str("editTime"))
                .unwrap_or("")
                .trim();
            if raw.is_empty() {
                if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                    t.due_time = None;
                    let _ = state.save();
                }
                return patch_slots(
                    state,
                    settings,
                    req,
                    today,
                    search,
                    qa_text,
                    PatchScope {
                        body: true,
                        inspector_attrs: true,
                        ..Default::default()
                    },
                );
            }
            let Some(parsed_t) = date::parse_time(raw) else {
                return if req.event_type.as_deref() == Some("submit") {
                    SurfaceV2Patch::new().toast("时刻格式应为 HH:MM（例如 14:30）", "error")
                } else {
                    SurfaceV2Patch::new()
                };
            };
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                t.due_time = Some(parsed_t);
                let _ = state.save();
            }
            let body = ui::build_center_body(state, settings, today, search);
            SurfaceV2Patch::new().replace_node("center_body_slot", body)
        }
        "save_recurrence" => {
            let raw = req
                .payload_str("value")
                .or_else(|| req.data_str("editRecurrence"))
                .unwrap_or("");
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                t.recurrence = date::normalize_recurrence(raw);
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    body: true,
                    ..Default::default()
                },
            )
        }
        "save_estimate" => {
            let mins = req
                .payload_f64("value")
                .or_else(|| req.data_f64("editEstimate"))
                .unwrap_or(0.0)
                .round()
                .clamp(0.0, 480.0) as u32;
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                t.estimate_minutes = (mins > 0).then_some(mins);
                let _ = state.save();
            }
            SurfaceV2Patch::new()
        }
        "add_tag" => {
            let raw = req
                .payload_str("value")
                .or_else(|| req.data_str("newTagText"))
                .unwrap_or("")
                .trim()
                .trim_start_matches(['#', '@']);
            if raw.is_empty() {
                return SurfaceV2Patch::new();
            }
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                if !t.tags.iter().any(|existing| existing == raw) {
                    t.tags.push(raw.to_string());
                    let _ = state.save();
                }
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    body: true,
                    inspector_tags: true,
                    clear_tag: true,
                    ..Default::default()
                },
            )
        }
        "remove_tag" => {
            if let Some(tag) = req.payload_str("tag") {
                if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                    t.tags.retain(|existing| existing != tag);
                    let _ = state.save();
                }
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    nav: true,
                    body: true,
                    inspector_tags: true,
                    ..Default::default()
                },
            )
        }
        "add_subtask" => {
            let raw = req
                .payload_str("value")
                .or_else(|| req.data_str("newSubtaskText"))
                .unwrap_or("")
                .trim();
            if raw.is_empty() {
                return SurfaceV2Patch::new();
            }
            let sid = state.next_id("st");
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                t.subtasks.push(Subtask {
                    id: sid,
                    title: raw.to_string(),
                    done: false,
                });
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    body: true,
                    inspector_subtasks: true,
                    clear_subtask: true,
                    ..Default::default()
                },
            )
            .focus("new_subtask_input")
        }
        "toggle_subtask" => {
            if let Some(sid) = req.payload_str("subtaskId") {
                let checked = req.payload_bool("value");
                if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                    if let Some(st) = t.subtasks.iter_mut().find(|s| s.id == sid) {
                        st.done = checked.unwrap_or(!st.done);
                        let _ = state.save();
                    }
                }
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    body: true,
                    inspector_subtasks: true,
                    ..Default::default()
                },
            )
        }
        "delete_subtask" => {
            if let Some(sid) = req.payload_str("subtaskId") {
                if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                    t.subtasks.retain(|s| s.id != sid);
                    let _ = state.save();
                }
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    body: true,
                    inspector_subtasks: true,
                    ..Default::default()
                },
            )
        }
        "attach_drop" => {
            let mut added = 0;
            if let Some(files) = req.payload_array("files") {
                if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                    for f in files {
                        let path = f.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
                        if path.is_empty() || t.attachments.iter().any(|a| a.path == path) {
                            continue;
                        }
                        let name = f
                            .get("name")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| basename(path))
                            .to_string();
                        let is_dir = f.get("isDirectory").and_then(|v| v.as_bool()).unwrap_or(false);
                        t.attachments.push(Attachment {
                            path: path.to_string(),
                            name,
                            is_dir,
                        });
                        added += 1;
                    }
                    if added > 0 {
                        let _ = state.save();
                    }
                }
            }
            if added > 0 {
                patch_slots(
                    state,
                    settings,
                    req,
                    today,
                    search,
                    qa_text,
                    PatchScope {
                        body: true,
                        inspector_attach: true,
                        ..Default::default()
                    },
                )
                .toast(format!("已关联 {added} 个项目"), "success")
            } else {
                SurfaceV2Patch::new()
            }
        }
        "pick_attach_dir" => {
            match host::pick_directory(Some("选择要关联到此任务的文件夹")) {
                Ok(Some(dir)) => {
                    if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                        if !t.attachments.iter().any(|a| a.path == dir) {
                            t.attachments.push(Attachment {
                                name: basename(&dir).to_string(),
                                path: dir,
                                is_dir: true,
                            });
                            let _ = state.save();
                        }
                    }
                    patch_slots(
                        state,
                        settings,
                        req,
                        today,
                        search,
                        qa_text,
                        PatchScope {
                            body: true,
                            inspector_attach: true,
                            ..Default::default()
                        },
                    )
                    .toast("已关联文件夹", "success")
                }
                Ok(None) => SurfaceV2Patch::new(),
                Err(e) => SurfaceV2Patch::new().toast(format!("打开目录选择器失败：{e}"), "error"),
            }
        }
        "open_attachment_folder" => {
            if let Some(idx) = req.payload_i64("index").map(|i| i as usize) {
                if let Some(att) = selected_attachment(state, idx) {
                    let target = if att.is_dir {
                        att.path.clone()
                    } else {
                        parent_dir(&att.path)
                    };
                    return SurfaceV2Patch::new().host_action(PluginHostAction::open_folder(target));
                }
            }
            SurfaceV2Patch::new()
        }
        "open_attachment_terminal" => {
            if let Some(idx) = req.payload_i64("index").map(|i| i as usize) {
                if let Some(att) = selected_attachment(state, idx) {
                    let target = if att.is_dir {
                        att.path.clone()
                    } else {
                        parent_dir(&att.path)
                    };
                    return SurfaceV2Patch::new().host_action(PluginHostAction::open_terminal(target));
                }
            }
            SurfaceV2Patch::new()
        }
        "remove_attachment" => {
            if let Some(idx) = req.payload_i64("index").map(|i| i as usize) {
                if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                    if idx < t.attachments.len() {
                        t.attachments.remove(idx);
                        let _ = state.save();
                    }
                }
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    body: true,
                    inspector_attach: true,
                    ..Default::default()
                },
            )
        }
        "copy_task_md" => {
            let tid = req
                .payload_str("taskId")
                .unwrap_or(&state.prefs.selected_task_id);
            if let Some(t) = state.tasks.iter().find(|t| t.id == tid) {
                let md = io::export_markdown(state, &[t], &t.title);
                return SurfaceV2Patch::new()
                    .host_action(PluginHostAction::copy_text(md))
                    .toast("已复制 Markdown 到剪贴板", "success");
            }
            SurfaceV2Patch::new()
        }
        "confirm_delete_task" => {
            let tid = req
                .payload_str("taskId")
                .unwrap_or(&state.prefs.selected_task_id)
                .to_string();
            let title = state
                .tasks
                .iter()
                .find(|t| t.id == tid)
                .map(|t| t.title.clone())
                .unwrap_or_else(|| "此待办".into());
            SurfaceV2Patch::new().confirm(
                PluginConfirmModal::new(
                    "删除待办",
                    format!("确定删除「{title}」吗？删除后仍可通过 ⌘Z 撤销。"),
                    "delete_task",
                )
                .labels("删除", "取消")
                .destructive(true)
                .with_payload("taskId", json!(tid)),
            )
        }
        "delete_task" => {
            if let Some(tid) = req.payload_str("taskId") {
                if let Some(pos) = state.tasks.iter().position(|t| t.id == tid) {
                    let title = state.tasks[pos].title.clone();
                    state.push_undo(format!("删除「{title}」"));
                    state.tasks.remove(pos);
                    if state.prefs.selected_task_id == tid {
                        state.prefs.selected_task_id.clear();
                    }
                    let _ = state.save();
                    return patch_slots(
                        state,
                        settings,
                        req,
                        today,
                        search,
                        qa_text,
                        PatchScope::ALL_CHECK_BRAND,
                    )
                    .toast(format!("已删除「{title}」（⌘Z 可撤销）"), "info");
                }
            }
            SurfaceV2Patch::new()
        }
        "undo" => {
            if let Some(label) = state.pop_undo() {
                let _ = state.save();
                return patch_slots(
                    state,
                    settings,
                    req,
                    today,
                    search,
                    qa_text,
                    PatchScope::ALL_CHECK_BRAND,
                )
                .toast(format!("已撤销：{label}"), "success");
            }
            SurfaceV2Patch::new().toast("暂无可撤销的操作", "info")
        }
        "clear_samples" => {
            let removed = state.clear_samples();
            let _ = state.save();
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope::ALL_CHECK_BRAND,
            )
            .toast(format!("已清空 {removed} 条示例待办"), "success")
        }
        "dismiss_sample_banner" => {
            state.prefs.sample_banner_dismissed = true;
            let _ = state.save();
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope {
                    top: true,
                    ..Default::default()
                },
            )
        }
        "open_create_list" => {
            SurfaceV2Patch::new().form_modal(dialogs::build_list_form(None), "save_list_form")
        }
        "open_edit_list" => {
            let lid = req.payload_str("listId").unwrap_or("");
            let existing = state.lists.iter().find(|l| l.id == lid);
            SurfaceV2Patch::new().form_modal(dialogs::build_list_form(existing), "save_list_form")
        }
        "save_list_form" => {
            let name = req.form_str("name").unwrap_or("").trim();
            if name.is_empty() {
                return SurfaceV2Patch::new().toast("清单名称不能为空", "error");
            }
            let color = req
                .form_str("color")
                .filter(|c| LIST_COLORS.iter().any(|(hex, _)| hex == c))
                .unwrap_or("#007AFF")
                .to_string();
            let existing_id = req.form_str("listId").filter(|s| !s.is_empty());
            if let Some(lid) = existing_id {
                if let Some(l) = state.lists.iter_mut().find(|l| l.id == lid) {
                    l.name = name.to_string();
                    l.color = color;
                    let _ = state.save();
                }
            } else {
                let id = state.next_id("list");
                let order = state.lists.len() as i32;
                state.lists.push(ProjectList {
                    id: id.clone(),
                    name: name.to_string(),
                    color,
                    order,
                });
                state.prefs.active_view = format!("list:{id}");
                let _ = state.save();
            }
            patch_slots(
                state,
                settings,
                req,
                today,
                search,
                qa_text,
                PatchScope::ALL_NON_BRAND,
            )
            .toast(format!("已保存清单「{name}」"), "success")
        }
        "confirm_delete_list" => {
            let lid = req.payload_str("listId").unwrap_or("").to_string();
            let name = state.list_name(&lid).to_string();
            SurfaceV2Patch::new().confirm(
                PluginConfirmModal::new(
                    "删除清单",
                    format!("确定删除清单「{name}」吗？其中的任务会安全移至「收集箱」。"),
                    "delete_list",
                )
                .labels("删除", "取消")
                .destructive(true)
                .with_payload("listId", json!(lid)),
            )
        }
        "delete_list" => {
            if let Some(lid) = req.payload_str("listId") {
                state.push_undo(format!("删除清单「{}」", state.list_name(lid)));
                for t in &mut state.tasks {
                    if t.list_id == lid {
                        t.list_id = "inbox".into();
                    }
                }
                state.lists.retain(|l| l.id != lid);
                if state.prefs.active_view == format!("list:{lid}") {
                    state.prefs.active_view = "inbox".into();
                }
                let _ = state.save();
                return patch_slots(
                    state,
                    settings,
                    req,
                    today,
                    search,
                    qa_text,
                    PatchScope::ALL_NON_BRAND,
                )
                .toast("已删除清单，任务已移至收集箱", "info");
            }
            SurfaceV2Patch::new()
        }
        "open_io_dialog" => {
            let dialog = dialogs::build_io_dialog(state, today);
            SurfaceV2Patch::new().child_surface(dialog)
        }
        "open_settings" => {
            SurfaceV2Patch::new().host_action(PluginHostAction::open_plugin_settings())
        }
        _ => SurfaceV2Patch::new(),
    }
}

fn save_date_field(
    state: &mut TodoState,
    settings: &PluginSettings,
    req: &PluginSurfaceV2EventRequest,
    today: i64,
    search: &str,
    qa_text: &str,
    is_scheduled: bool,
) -> SurfaceV2Patch {
    let key = if is_scheduled { "editScheduled" } else { "editDue" };
    let raw = req
        .payload_str("value")
        .or_else(|| req.data_str(key))
        .unwrap_or("")
        .trim();
    if raw.is_empty() {
        if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
            if is_scheduled {
                t.scheduled_date = None;
            } else {
                t.due_date = None;
            }
            let _ = state.save();
        }
        return patch_slots(
            state,
            settings,
            req,
            today,
            search,
            qa_text,
            PatchScope {
                nav: true,
                header: true,
                body: true,
                inspector_attrs: true,
                ..Default::default()
            },
        );
    }
    if date::parse_date(raw).is_none() {
        return if req.event_type.as_deref() == Some("submit") {
            SurfaceV2Patch::new().toast("日期格式应为 YYYY-MM-DD（例如 2026-12-28）", "error")
        } else {
            SurfaceV2Patch::new()
        };
    }
    if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
        if is_scheduled {
            t.scheduled_date = Some(raw.to_string());
        } else {
            t.due_date = Some(raw.to_string());
        }
        let _ = state.save();
    }
    patch_slots(
        state,
        settings,
        req,
        today,
        search,
        qa_text,
        PatchScope {
            nav: true,
            header: true,
            body: true,
            inspector_attrs: req.event_type.as_deref() == Some("submit"),
            ..Default::default()
        },
    )
}

fn apply_status_change(state: &mut TodoState, task_id: &str, next: TaskStatus, today: i64, now: i64) {
    let was_done = state
        .tasks
        .iter()
        .find(|t| t.id == task_id)
        .map(|t| t.status.is_done())
        .unwrap_or(false);
    if next.is_done() != was_done {
        let _ = state.toggle_task_done(task_id, today, now);
    } else if let Some(t) = state.tasks.iter_mut().find(|t| t.id == task_id) {
        t.status = next;
    }
}

fn selected_attachment(state: &TodoState, idx: usize) -> Option<&Attachment> {
    state
        .tasks
        .iter()
        .find(|t| t.id == state.prefs.selected_task_id)
        .and_then(|t| t.attachments.get(idx))
}

fn basename(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
}

fn parent_dir(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if let Some((parent, _)) = trimmed.rsplit_once(['/', '\\']) {
        if parent.is_empty() {
            "/".into()
        } else {
            parent.to_string()
        }
    } else {
        trimmed.to_string()
    }
}

// ── Date Picker Child Dialog Events ──────────────────────────────────────────

fn handle_date_picker_event(
    state: &mut TodoState,
    _settings: PluginSettings,
    req: &PluginSurfaceV2EventRequest,
    today: i64,
) -> SurfaceV2Patch {
    match req.action_id.as_str() {
        "dp_cancel" => SurfaceV2Patch::new().result(PluginResult::default(), true),
        "dp_change_month" => {
            let target = req.data_str("dpTarget").unwrap_or("scheduled");
            let selected = req.data_str("dpSelected").filter(|s| !s.is_empty());
            let (def_y, def_m, _) = date::civil_from_days(today);
            let year = req.payload_i64("year").unwrap_or(def_y as i64) as i32;
            let month = req.payload_i64("month").unwrap_or(def_m as i64).clamp(1, 12) as u32;
            let grid = dialogs::build_calendar_grid(target, selected, year, month, today);
            SurfaceV2Patch::new()
                .set("dpYear", json!(year))
                .set("dpMonth", json!(month))
                .replace_node("dp_calendar_slot", grid)
        }
        "dp_pick_date" => {
            let target = req
                .payload_str("target")
                .or_else(|| req.data_str("dpTarget"))
                .unwrap_or("scheduled");
            let chosen = req.payload_str("date").unwrap_or("").trim();
            if date::parse_date(chosen).is_some() {
                if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                    if target == "due" {
                        t.due_date = Some(chosen.to_string());
                    } else {
                        t.scheduled_date = Some(chosen.to_string());
                    }
                    let _ = state.save();
                }
            }
            SurfaceV2Patch::new().result(PluginResult::default(), true)
        }
        "dp_clear" => {
            let target = req
                .payload_str("target")
                .or_else(|| req.data_str("dpTarget"))
                .unwrap_or("scheduled");
            if let Some(t) = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id) {
                if target == "due" {
                    t.due_date = None;
                } else {
                    t.scheduled_date = None;
                }
                let _ = state.save();
            }
            SurfaceV2Patch::new().result(PluginResult::default(), true)
        }
        _ => SurfaceV2Patch::new(),
    }
}

// ── Import / Export Child Dialog Events ──────────────────────────────────────

fn handle_io_event(
    state: &mut TodoState,
    _settings: &PluginSettings,
    req: &PluginSurfaceV2EventRequest,
    today: i64,
    now: i64,
) -> SurfaceV2Patch {
    match req.action_id.as_str() {
        "io_copy_md" => {
            let refs: Vec<&Task> = state.tasks.iter().collect();
            let md = io::export_markdown(state, &refs, "Mac Explorer 待办清单");
            SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(md))
                .toast("已复制全部 Markdown 清单", "success")
        }
        "io_copy_json" => match io::export_json(state) {
            Ok(raw) => SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(raw))
                .toast("已复制 JSON 备份到剪贴板", "success"),
            Err(e) => SurfaceV2Patch::new().toast(format!("导出失败：{e}"), "error"),
        },
        "io_paste_clipboard" => match host::clipboard_read_text() {
            Ok(txt) => SurfaceV2Patch::new()
                .set("ioImportText", json!(txt))
                .toast("已从剪贴板填入内容", "info"),
            Err(e) => SurfaceV2Patch::new().toast(format!("读取剪贴板失败：{e}"), "error"),
        },
        "io_run_import" => {
            let raw = req.data_str("ioImportText").unwrap_or("");
            match io::import_auto(state, raw, "inbox", today, now) {
                Ok(msg) => {
                    let _ = state.save();
                    SurfaceV2Patch::new()
                        .toast(msg, "success")
                        .result(PluginResult::default(), true)
                }
                Err(e) => SurfaceV2Patch::new().toast(e, "error"),
            }
        }
        _ => SurfaceV2Patch::new(),
    }
}

// ── Right-Click Quick Add Dialog Events ──────────────────────────────────────

fn handle_quick_add_dialog_event(
    state: &mut TodoState,
    req: &PluginSurfaceV2EventRequest,
    today: i64,
    now: i64,
) -> SurfaceV2Patch {
    match req.action_id.as_str() {
        "qa_cancel" => SurfaceV2Patch::new().result(PluginResult::default(), true),
        "qa_mode_change" => {
            let mode = req
                .payload_str("value")
                .or_else(|| req.data_str("qaMode"))
                .unwrap_or("new");
            let file_count = req
                .data_i64("qaFileCount")
                .map(|n| n.max(0) as usize)
                .or_else(|| req.data_array("qaFiles").map(|a| a.len()))
                .unwrap_or(0);
            let body = dialogs::build_quick_add_mode_body(state, mode, file_count, today);
            SurfaceV2Patch::new()
                .set("qaMode", json!(mode))
                .replace_node("qa_mode_body_slot", body)
        }
        "qa_submit" => {
            let mode = req.data_str("qaMode").unwrap_or("new");
            let mut attachments = Vec::new();
            if let Some(arr) = req.data_array("qaFiles") {
                for item in arr {
                    if let Some(path) = item.get("path").and_then(|v| v.as_str()) {
                        let name = item
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or_else(|| basename(path))
                            .to_string();
                        let is_dir = item.get("isDir").and_then(|v| v.as_bool()).unwrap_or(false);
                        attachments.push(Attachment {
                            path: path.to_string(),
                            name,
                            is_dir,
                        });
                    }
                }
            }

            if mode == "attach" {
                let target_id = req.data_str("qaTargetTaskId").unwrap_or("").trim();
                let Some(pos) = state.tasks.iter().position(|t| t.id == target_id) else {
                    return SurfaceV2Patch::new().toast("请先选择要关联的已有待办", "error");
                };
                let target_title = state.tasks[pos].title.clone();
                state.push_undo(format!("关联文件到「{target_title}」"));
                let mut added = 0usize;
                for att in attachments {
                    if !state.tasks[pos].attachments.iter().any(|a| a.path == att.path) {
                        state.tasks[pos].attachments.push(att);
                        added += 1;
                    }
                }
                let _ = state.save();
                let msg = if added > 0 {
                    format!("已关联 {added} 个项目到「{target_title}」")
                } else {
                    format!("所选项目已关联至「{target_title}」")
                };
                let result = PluginResult {
                    notification: Some(msg.clone()),
                    ..PluginResult::default()
                };
                return SurfaceV2Patch::new()
                    .toast(msg, "success")
                    .result(result, true);
            }

            let title = req.data_str("qaTitle").unwrap_or("").trim();
            if title.is_empty() {
                return SurfaceV2Patch::new().toast("请填写待办标题", "error").focus("qa_title_input");
            }
            let date_raw = req.data_str("qaDate").unwrap_or("").trim();
            let scheduled = if date_raw.is_empty() {
                None
            } else if date::parse_date(date_raw).is_some() {
                Some(date_raw.to_string())
            } else {
                return SurfaceV2Patch::new().toast("日期格式应为 YYYY-MM-DD", "error");
            };
            let hour = req.data_str("qaHour").unwrap_or("").trim();
            let minute = req.data_str("qaMinute").unwrap_or("00").trim();
            let due_time = if hour.is_empty() {
                None
            } else {
                date::parse_time(&format!("{hour}:{minute}"))
            };

            let list_id = req.data_str("qaListId").unwrap_or("inbox").to_string();
            let priority = Priority::from_str(req.data_str("qaPriority").unwrap_or("p2"));
            let notes = req.data_str("qaNotes").unwrap_or("").to_string();
            let list_name = state.list_name(&list_id).to_string();

            state.push_undo(format!("添加「{title}」"));
            let tid = state.next_id("t");
            let task = Task {
                id: tid.clone(),
                title: title.to_string(),
                notes,
                list_id,
                status: TaskStatus::Todo,
                priority,
                starred: false,
                scheduled_date: scheduled,
                due_date: None,
                due_time,
                recurrence: String::new(),
                estimate_minutes: None,
                tags: Vec::new(),
                subtasks: Vec::new(),
                attachments,
                created_at: now,
                completed_at: None,
                order: 0,
                is_sample: false,
            };
            for t in &mut state.tasks {
                t.order += 1;
            }
            state.tasks.insert(0, task);
            // Keep the open tab's current selection intact so nothing unexpectedly jumps or vanishes.
            if state.prefs.selected_task_id.is_empty()
                || !state.tasks.iter().any(|t| t.id == state.prefs.selected_task_id)
            {
                state.prefs.selected_task_id = tid;
            }
            let _ = state.save();

            let msg = format!("已添加到「{list_name}」：「{title}」");
            let result = PluginResult {
                notification: Some(msg.clone()),
                ..PluginResult::default()
            };
            SurfaceV2Patch::new()
                .toast(msg, "success")
                .result(result, true)
        }
        _ => SurfaceV2Patch::new(),
    }
}
