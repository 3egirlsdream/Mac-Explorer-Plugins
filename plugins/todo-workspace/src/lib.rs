mod actions;
mod charts;
mod date;
mod dialogs;
mod io;
mod model;
mod nlp;
mod ui;

use macexplorer_plugin_sdk::*;
use model::{PluginSettings, TodoState};

export_plugin!(handle);

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "sidebar_badge" => {
            let req: PluginSidebarBadgeRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let settings = PluginSettings::load(Some(&req.culture));
            let today = date::local_days_from_unix(date::now_unix_secs(), settings.utc_offset_hours);
            let (state, _) = TodoState::load_or_seed(settings.utc_offset_hours);
            let (count, tooltip) = state.compute_badge(&settings, today);
            serde_json::to_vec(&PluginSidebarBadgeResult { count, tooltip })
                .map_err(|e| e.to_string())
        }
        "open_surface" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).unwrap_or_else(|_| PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: PluginInvocation {
                        invocation_id: "open".into(),
                        command_id: "open".into(),
                        files: Vec::new(),
                        work_directory: "/work".into(),
                        parameters: None,
                        culture: "zh-CN".into(),
                    },
                    surface_id: "workspace".into(),
                    action_id: "open_surface".into(),
                    node_id: None,
                    event_type: None,
                    payload: None,
                    data_model: None,
                    form_values: None,
                });
            let settings = PluginSettings::load((!req.invocation.culture.is_empty()).then_some(req.invocation.culture.as_str()));
            let today = date::local_days_from_unix(date::now_unix_secs(), settings.utc_offset_hours);
            let (state, warning) = TodoState::load_or_seed(settings.utc_offset_hours);
            let surface = ui::build_workspace_surface(
                &state,
                &settings,
                today,
                "",
                "",
                warning.as_deref(),
            );
            serde_json::to_vec(&surface).map_err(|e| e.to_string())
        }
        "surface_event" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let update = actions::handle_event(&req);
            serde_json::to_vec(&update).map_err(|e| e.to_string())
        }
        "prepare" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let settings = PluginSettings::load((!inv.culture.is_empty()).then_some(inv.culture.as_str()));
            let today = date::local_days_from_unix(date::now_unix_secs(), settings.utc_offset_hours);
            let (state, warning) = TodoState::load_or_seed(settings.utc_offset_hours);
            let surface = if inv.command_id == "add-to-todo" && !inv.files.is_empty() {
                dialogs::build_quick_add_dialog(&state, &inv, today)
            } else {
                ui::build_workspace_surface(&state, &settings, today, "", "", warning.as_deref())
            };
            serde_json::to_vec(&PluginPreparation::with_surface_v2(surface))
                .map_err(|e| e.to_string())
        }
        "execute" => {
            serde_json::to_vec(&PluginResult::default()).map_err(|e| e.to_string())
        }
        _ => Err(format!("Unsupported action: {action}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    fn run_with_store<F: FnOnce()>(body: F) {
        let store: RefCell<BTreeMap<String, String>> = RefCell::new(BTreeMap::new());
        let fixed_day = date::days_from_civil(2026, 12, 25);
        date::set_test_now_unix(Some(fixed_day * 86_400 + 3600 * 2)); // 2026-12-25 10:00 CST

        mock_host::with_mock(
            move |op, payload| match op {
                "storage.get" => {
                    let key = payload.get("key").and_then(|v| v.as_str()).unwrap_or("");
                    let val = store.borrow().get(key).cloned();
                    Ok(json!({ "value": val }))
                }
                "storage.set" => {
                    let key = payload.get("key").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let val = payload.get("value").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    store.borrow_mut().insert(key, val);
                    Ok(json!({ "ok": true }))
                }
                "storage.delete" => {
                    let key = payload.get("key").and_then(|v| v.as_str()).unwrap_or("");
                    store.borrow_mut().remove(key);
                    Ok(json!({ "ok": true }))
                }
                "clipboard.readText" => Ok(json!({ "text": "- [ ] 从剪贴板导入的任务 !1" })),
                "host.pickDirectory" => Ok(json!({ "cancelled": false, "path": "/Users/demo/Projects/App" })),
                _ => Ok(json!({ "ok": true })),
            },
            body,
        );

        date::set_test_now_unix(None);
    }

    fn make_event(surface_id: &str, action_id: &str, payload: Value, dm: BTreeMap<String, Value>) -> PluginSurfaceV2EventRequest {
        let payload_map = payload
            .as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
        PluginSurfaceV2EventRequest {
            surface_version: A2UI_VERSION,
            invocation: PluginInvocation {
                invocation_id: "t".into(),
                command_id: "open".into(),
                files: Vec::new(),
                work_directory: "/work".into(),
                parameters: None,
                culture: "zh-CN".into(),
            },
            surface_id: surface_id.into(),
            action_id: action_id.into(),
            node_id: None,
            event_type: None,
            payload: payload_map,
            data_model: Some(dm),
            form_values: None,
        }
    }

    #[test]
    fn all_surfaces_and_views_pass_validate_surface_v2() {
        run_with_store(|| {
            let settings = PluginSettings::load(Some("zh-CN"));
            let now = date::now_unix_secs();
            let today = date::local_days_from_unix(now, settings.utc_offset_hours);
            let (mut state, _) = TodoState::load_or_seed(settings.utc_offset_hours);

            // Check workspace across all views + layout modes
            for view in ["today", "inbox", "upcoming", "starred", "anytime", "done", "insights", "list:work"] {
                state.prefs.active_view = view.into();
                for layout in ["list", "board", "agenda"] {
                    state.prefs.layout_mode = layout.into();
                    let surface = ui::build_workspace_surface(&state, &settings, today, "", "明天 14:30 测试 !1", None);
                    let errs = validate_surface_v2(&surface);
                    assert!(errs.is_empty(), "view={view}, layout={layout}, errs={errs:?}");
                }
            }

            // Idle inspector (no selected task)
            state.prefs.active_view = "today".into();
            state.prefs.layout_mode = "list".into();
            state.prefs.selected_task_id.clear();
            let idle_surface = ui::build_workspace_surface(&state, &settings, today, "", "", None);
            assert!(validate_surface_v2(&idle_surface).is_empty());

            // IO dialog
            let io_dlg = dialogs::build_io_dialog(&state, today);
            let io_errs = validate_surface_v2(&io_dlg);
            assert!(io_errs.is_empty(), "io_errs={io_errs:?}");

            // Right-click Quick Add dialog
            let inv = PluginInvocation {
                invocation_id: "qa".into(),
                command_id: "add-to-todo".into(),
                files: vec![PluginFile {
                    path: "/Users/demo/Specs/PRD.pdf".into(),
                    source: "local".into(),
                    is_directory: false,
                    file_name: Some("PRD.pdf".into()),
                    virtual_path: Some("/in/0/PRD.pdf".into()),
                }],
                work_directory: "/work".into(),
                parameters: None,
                culture: "zh-CN".into(),
            };
            let qa = dialogs::build_quick_add_dialog(&state, &inv, today);
            let qa_errs = validate_surface_v2(&qa);
            assert!(qa_errs.is_empty(), "qa_errs={qa_errs:?}");

            // Calendar date picker dialog
            let dp = dialogs::build_date_picker_dialog("scheduled", Some("2026-12-25"), 2026, 12, today);
            let dp_errs = validate_surface_v2(&dp);
            assert!(dp_errs.is_empty(), "dp_errs={dp_errs:?}");
            assert!(!serde_json::to_string(&dp).unwrap().contains("\"Transparent\""));
        });
    }

    #[test]
    fn end_to_end_workspace_quick_add_attach_io_and_badge() {
        run_with_store(|| {
            // 1. Open workspace (seeds starter tasks)
            let open_bytes = handle("open_surface", b"{}").unwrap();
            let opened: PluginSurfaceV2Schema = serde_json::from_slice(&open_bytes).unwrap();
            assert_eq!(opened.surface_id, "workspace");
            assert_eq!(opened.title, "待办清单");
            assert!(opened.subtitle.is_none());

            // 2. Initial badge count = 3 (1 overdue + 2 due today)
            let badge_req = serde_json::to_vec(&PluginSidebarBadgeRequest {
                sidebar_id: "todo-workspace".into(),
                culture: "zh-CN".into(),
            })
            .unwrap();
            let badge: PluginSidebarBadgeResult =
                serde_json::from_slice(&handle("sidebar_badge", &badge_req).unwrap()).unwrap();
            assert_eq!(badge.count, 3);

            // 3. Quick Add via natural language
            let mut dm = BTreeMap::new();
            dm.insert("quickAddText".into(), json!("今天 16:00 发送周报 !1 #工作 @周报 每天"));
            let add_req = make_event("workspace", "quick_add", json!({}), dm);
            let add_upd = actions::handle_event(&add_req);
            assert!(add_upd.replace_root.is_none());
            assert!(add_upd.patch_nodes.as_ref().is_some_and(|v| !v.is_empty()));
            assert!(!add_upd
                .patch_nodes
                .as_ref()
                .unwrap()
                .iter()
                .any(|p| p.target_id == "rail_brand_slot"));

            let badge2: PluginSidebarBadgeResult =
                serde_json::from_slice(&handle("sidebar_badge", &badge_req).unwrap()).unwrap();
            assert_eq!(badge2.count, 4);

            // 4. Attach directory via mock pickDirectory
            let pick_req = make_event("workspace", "pick_attach_dir", json!({}), BTreeMap::new());
            let _ = actions::handle_event(&pick_req);

            // 5. Undo last quick_add and verify badge goes back to 3
            let undo_req = make_event("workspace", "undo", json!({}), BTreeMap::new());
            let _ = actions::handle_event(&undo_req);
            let badge3: PluginSidebarBadgeResult =
                serde_json::from_slice(&handle("sidebar_badge", &badge_req).unwrap()).unwrap();
            assert_eq!(badge3.count, 3);

            // 6. Import via IO dialog
            let mut io_dm = BTreeMap::new();
            io_dm.insert("ioImportText".into(), json!("- [ ] 整理桌面截图 !2\n  - [ ] 删除重复图片"));
            let io_req = make_event("io_dialog", "io_run_import", json!({}), io_dm);
            let io_upd = actions::handle_event(&io_req);
            assert!(io_upd.completed);

            // 7. Clear samples and verify only imported task remains
            let clear_req = make_event("workspace", "clear_samples", json!({}), BTreeMap::new());
            let _ = actions::handle_event(&clear_req);
            let (final_state, _) = TodoState::load_or_seed(8);
            assert_eq!(final_state.tasks.len(), 1);
            assert_eq!(final_state.tasks[0].subtasks.len(), 1);
        });
    }

    #[test]
    fn incremental_updates_avoid_full_root_rebuilds_and_use_rounded_rect_tags() {
        run_with_store(|| {
            let today = date::local_days_from_unix(date::now_unix_secs(), 8);
            let mut dm = BTreeMap::new();
            dm.insert("renderedDay".into(), json!(today));
            dm.insert("renderedRev".into(), json!(model::current_rev()));
            let mut timer_req = make_event("workspace", "refresh", json!({}), dm);
            timer_req.event_type = Some("timer".into());
            let timer_upd = actions::handle_event(&timer_req);
            assert!(timer_upd.replace_root.is_none());
            assert!(timer_upd.patch_nodes.is_none());

            let mut qa_dm = BTreeMap::new();
            qa_dm.insert("quickAddText".into(), json!("明天 14:30 开会 !1"));
            let qa_upd = actions::handle_event(&make_event("workspace", "quick_add_preview", json!({}), qa_dm));
            assert!(qa_upd.replace_root.is_none());
            assert_eq!(qa_upd.patch_nodes.as_ref().map(|v| v.len()), Some(1));

            let mut s_dm = BTreeMap::new();
            s_dm.insert("searchQuery".into(), json!("Q4"));
            let search_upd = actions::handle_event(&make_event("workspace", "search_change", json!({}), s_dm));
            assert!(search_upd.replace_root.is_none());
            assert_eq!(search_upd.patch_nodes.as_ref().map(|v| v.len()), Some(1));

            let mut t_dm = BTreeMap::new();
            t_dm.insert("editTitle".into(), json!("新标题"));
            let mut title_req = make_event("workspace", "save_title", json!({}), t_dm);
            title_req.event_type = Some("change".into());
            let title_upd = actions::handle_event(&title_req);
            assert!(title_upd.replace_root.is_none());

            // Ensure no AnimatedProgressBar, no Pomodoro, no 999-radius chip tags, and no minus icon in unchecked circles
            let open_bytes = handle("open_surface", b"{}").unwrap();
            let opened_json = String::from_utf8(open_bytes).unwrap();
            assert!(!opened_json.contains("\"type\":\"progress\""));
            assert!(!opened_json.contains("\"type\":\"chip\""));
            assert!(!opened_json.contains("\"type\":\"badge\""));
            assert!(!opened_json.contains("番茄"));
            assert!(!opened_json.contains("open_focus_timer"));
            assert!(!opened_json.contains("\"icon\":\"minus\""));
            assert!(!opened_json.contains("YYYY-MM-DD"));
            assert!(!opened_json.contains("HH:MM"));
            assert!(!opened_json.contains("\"Transparent\""));
            assert!(opened_json.contains("\"cornerRadius\":7.0"));
        });
    }

    #[test]
    fn date_picker_and_time_select_controls_work_without_manual_text_inputs() {
        run_with_store(|| {
            let today = date::local_days_from_unix(date::now_unix_secs(), 8);
            let (state, _) = TodoState::load_or_seed(8);
            let sel_id = state.prefs.selected_task_id.clone();

            // 1. Open visual date picker dialog for due date
            let open_upd = actions::handle_event(&make_event(
                "workspace",
                "open_date_picker",
                json!({ "target": "due" }),
                BTreeMap::new(),
            ));
            let child = open_upd.child_surface_v2.expect("date_picker child surface");
            assert_eq!(child.surface_id, "date_picker");
            assert_eq!(child.title, "选择截止日期");

            // 2. Switch month incrementally via replace_node (no replace_root)
            let mut dp_dm = BTreeMap::new();
            dp_dm.insert("dpTarget".into(), json!("due"));
            dp_dm.insert("dpSelected".into(), json!("2026-12-25"));
            let month_upd = actions::handle_event(&make_event(
                "date_picker",
                "dp_change_month",
                json!({ "year": 2027, "month": 1 }),
                dp_dm.clone(),
            ));
            assert!(month_upd.replace_root.is_none());
            assert_eq!(month_upd.patch_nodes.as_ref().map(|v| v.len()), Some(1));
            assert_eq!(month_upd.patch_nodes.as_ref().unwrap()[0].target_id, "dp_calendar_slot");

            // 3. Pick a date and verify persistence + dialog completion
            let pick_upd = actions::handle_event(&make_event(
                "date_picker",
                "dp_pick_date",
                json!({ "target": "due", "date": "2027-01-15" }),
                dp_dm.clone(),
            ));
            assert!(pick_upd.completed);
            let (after_pick, _) = TodoState::load_or_seed(8);
            let t = after_pick.tasks.iter().find(|t| t.id == sel_id).unwrap();
            assert_eq!(t.due_date.as_deref(), Some("2027-01-15"));

            // 4. Clear date via dp_clear
            let clear_upd = actions::handle_event(&make_event(
                "date_picker",
                "dp_clear",
                json!({ "target": "due" }),
                dp_dm,
            ));
            assert!(clear_upd.completed);
            let (after_clear, _) = TodoState::load_or_seed(8);
            let t = after_clear.tasks.iter().find(|t| t.id == sel_id).unwrap();
            assert_eq!(t.due_date, None);

            // 5. Set & clear time via hour/minute select controls (incremental center_body_slot patch)
            let mut time_dm = BTreeMap::new();
            time_dm.insert("editTimeHour".into(), json!("21"));
            time_dm.insert("editTimeMinute".into(), json!("30"));
            let time_upd = actions::handle_event(&make_event(
                "workspace",
                "save_time_parts",
                json!({}),
                time_dm,
            ));
            assert!(time_upd.replace_root.is_none());
            assert_eq!(time_upd.patch_nodes.as_ref().map(|v| v.len()), Some(1));
            let (after_time, _) = TodoState::load_or_seed(8);
            let t = after_time.tasks.iter().find(|t| t.id == sel_id).unwrap();
            assert_eq!(t.due_time.as_deref(), Some("21:30"));

            let mut clear_time_dm = BTreeMap::new();
            clear_time_dm.insert("editTimeHour".into(), json!(""));
            clear_time_dm.insert("editTimeMinute".into(), json!("30"));
            let _ = actions::handle_event(&make_event(
                "workspace",
                "save_time_parts",
                json!({}),
                clear_time_dm,
            ));
            let (after_clear_time, _) = TodoState::load_or_seed(8);
            let t = after_clear_time.tasks.iter().find(|t| t.id == sel_id).unwrap();
            assert_eq!(t.due_time, None);

            // 6. Quick-add dialog uses dropdowns, not YYYY-MM-DD / HH:MM text inputs
            let inv = PluginInvocation {
                invocation_id: "qa".into(),
                command_id: "add-to-todo".into(),
                files: vec![PluginFile {
                    path: "/Users/demo/Docs/Plan.md".into(),
                    source: "local".into(),
                    is_directory: false,
                    file_name: Some("Plan.md".into()),
                    virtual_path: Some("/in/0/Plan.md".into()),
                }],
                work_directory: "/work".into(),
                parameters: None,
                culture: "zh-CN".into(),
            };
            let qa_json = serde_json::to_string(&dialogs::build_quick_add_dialog(&after_clear_time, &inv, today)).unwrap();
            assert!(!qa_json.contains("YYYY-MM-DD"));
            assert!(!qa_json.contains("HH:MM"));
            assert!(qa_json.contains("\"qaDate\""));
            assert!(qa_json.contains("\"qaHour\""));
            assert!(qa_json.contains("\"qaMinute\""));
        });
    }

    #[test]
    fn subtasks_card_hides_zero_ratio_and_shows_clear_progress() {
        run_with_store(|| {
            let settings = PluginSettings::load(Some("zh-CN"));
            let today = date::local_days_from_unix(date::now_unix_secs(), settings.utc_offset_hours);
            let (mut state, _) = TodoState::load_or_seed(settings.utc_offset_hours);

            // Empty subtasks on selected task: hide "0/0" badge and show clear helper text
            let task = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id).unwrap();
            task.subtasks.clear();
            let empty_json = serde_json::to_string(&ui::build_workspace_surface(&state, &settings, today, "", "", None)).unwrap();
            assert!(!empty_json.contains("\"0/0\""));
            assert!(empty_json.contains("把大任务拆成小步骤，逐项勾选完成"));
            assert!(empty_json.contains("\"new_subtask_input\""));

            // Populated subtasks: show explicit "已完成 1/2" pill
            let task = state.tasks.iter_mut().find(|t| t.id == state.prefs.selected_task_id).unwrap();
            task.subtasks = vec![
                model::Subtask { id: "s1".into(), title: "第一步".into(), done: true },
                model::Subtask { id: "s2".into(), title: "第二步".into(), done: false },
            ];
            let pop_json = serde_json::to_string(&ui::build_workspace_surface(&state, &settings, today, "", "", None)).unwrap();
            assert!(pop_json.contains("已完成 1/2"));
            assert!(!pop_json.contains("把大任务拆成小步骤，逐项勾选完成"));
        });
    }

    #[test]
    fn workspace_interactions_patch_locally_and_keep_progress_ring_steady() {
        run_with_store(|| {
            let today = date::local_days_from_unix(date::now_unix_secs(), 8);
            let (state, _) = TodoState::load_or_seed(8);
            let done_today = state.completed_count_on(today, 8);
            let mut base_dm = BTreeMap::new();
            base_dm.insert("renderedDay".into(), json!(today));
            base_dm.insert("renderedDoneToday".into(), json!(done_today));
            base_dm.insert("renderedDailyGoal".into(), json!(5));

            let has_target = |upd: &PluginSurfaceV2Update, target: &str| {
                upd.patch_nodes
                    .as_ref()
                    .is_some_and(|v| v.iter().any(|p| p.target_id == target))
            };

            // Selecting a task patches only center list + inspector (never left rail / ring / header / quick-add)
            let sel = actions::handle_event(&make_event(
                "workspace",
                "select_task",
                json!({ "taskId": "sample-2" }),
                base_dm.clone(),
            ));
            assert!(sel.replace_root.is_none());
            assert!(has_target(&sel, "center_body_slot"));
            assert!(has_target(&sel, "inspector_slot"));
            assert!(!has_target(&sel, "rail_brand_slot"));
            assert!(!has_target(&sel, "rail_nav_slot"));
            assert!(!has_target(&sel, "center_top_slot"));

            // Switching view never touches ring or inspector
            let view = actions::handle_event(&make_event(
                "workspace",
                "select_view",
                json!({ "view": "upcoming" }),
                base_dm.clone(),
            ));
            assert!(view.replace_root.is_none());
            assert!(has_target(&view, "rail_nav_slot"));
            assert!(has_target(&view, "center_header_slot"));
            assert!(has_target(&view, "center_top_slot"));
            assert!(has_target(&view, "center_body_slot"));
            assert!(!has_target(&view, "rail_brand_slot"));
            assert!(!has_target(&view, "inspector_slot"));

            // Starring, changing layout/sort, adding a subtask, and child_completed refresh leave ring untouched
            let star = actions::handle_event(&make_event(
                "workspace",
                "toggle_star",
                json!({ "taskId": "sample-2" }),
                base_dm.clone(),
            ));
            assert!(star.replace_root.is_none());
            assert!(!has_target(&star, "rail_brand_slot"));

            let layout = actions::handle_event(&make_event(
                "workspace",
                "change_layout",
                json!({ "value": "board" }),
                base_dm.clone(),
            ));
            assert!(layout.replace_root.is_none());
            assert_eq!(layout.patch_nodes.as_ref().map(|v| v.len()), Some(1));
            assert!(has_target(&layout, "center_body_slot"));

            let mut ref_req = make_event("workspace", "refresh", json!({}), base_dm.clone());
            ref_req.event_type = Some("child_completed".into());
            let ref_upd = actions::handle_event(&ref_req);
            assert!(ref_upd.replace_root.is_none());
            assert!(!has_target(&ref_upd, "rail_brand_slot"));

            // Only completing a task today updates rail_brand_slot
            let toggle = actions::handle_event(&make_event(
                "workspace",
                "toggle_task",
                json!({ "taskId": "sample-1" }),
                base_dm.clone(),
            ));
            assert!(toggle.replace_root.is_none());
            assert!(has_target(&toggle, "rail_brand_slot"));

            // In-place inspector edits MUST NOT replace inspector_slot (ScrollViewer), preventing scroll jump-to-top
            let mut ins_dm = base_dm;
            let (st_now, _) = TodoState::load_or_seed(8);
            ins_dm.insert("renderedInspectorTaskId".into(), json!(st_now.prefs.selected_task_id));

            let add_st = actions::handle_event(&make_event(
                "workspace",
                "add_subtask",
                json!({ "value": "检查滚动位置" }),
                ins_dm.clone(),
            ));
            assert!(add_st.replace_root.is_none());
            assert!(has_target(&add_st, "inspector_subtasks_slot"));
            assert!(!has_target(&add_st, "inspector_slot"));

            let (st_after, _) = TodoState::load_or_seed(8);
            let sub_id = st_after
                .tasks
                .iter()
                .find(|t| t.id == st_after.prefs.selected_task_id)
                .unwrap()
                .subtasks
                .last()
                .unwrap()
                .id
                .clone();
            let tog_st = actions::handle_event(&make_event(
                "workspace",
                "toggle_subtask",
                json!({ "subtaskId": sub_id }),
                ins_dm.clone(),
            ));
            assert!(has_target(&tog_st, "inspector_subtasks_slot"));
            assert!(!has_target(&tog_st, "inspector_slot"));

            let del_st = actions::handle_event(&make_event(
                "workspace",
                "delete_subtask",
                json!({ "subtaskId": sub_id }),
                ins_dm.clone(),
            ));
            assert!(has_target(&del_st, "inspector_subtasks_slot"));
            assert!(!has_target(&del_st, "inspector_slot"));

            let add_tag = actions::handle_event(&make_event(
                "workspace",
                "add_tag",
                json!({ "value": "滚动测试" }),
                ins_dm.clone(),
            ));
            assert!(has_target(&add_tag, "inspector_tags_slot"));
            assert!(!has_target(&add_tag, "inspector_slot"));

            let qd = actions::handle_event(&make_event(
                "workspace",
                "set_quick_date",
                json!({ "date": "2026-12-26" }),
                ins_dm.clone(),
            ));
            assert!(has_target(&qd, "inspector_attrs_slot"));
            assert!(!has_target(&qd, "inspector_slot"));

            let star_ins = actions::handle_event(&make_event(
                "workspace",
                "toggle_star",
                json!({ "taskId": st_after.prefs.selected_task_id }),
                ins_dm.clone(),
            ));
            assert!(has_target(&star_ins, "inspector_header_slot"));
            assert!(!has_target(&star_ins, "inspector_slot"));

            let mut ref_same = make_event("workspace", "refresh", json!({}), ins_dm);
            ref_same.event_type = Some("child_completed".into());
            let ref_same_upd = actions::handle_event(&ref_same);
            assert!(has_target(&ref_same_upd, "inspector_attrs_slot"));
            assert!(!has_target(&ref_same_upd, "inspector_slot"));

            // Insights page copy stays short (no truncated subtitles or inline "今 (1)" weekday labels)
            let mut ins_state = st_after;
            ins_state.prefs.active_view = "insights".into();
            let ins_json = serde_json::to_string(&ui::build_workspace_surface(
                &ins_state,
                &PluginSettings::load(Some("zh-CN")),
                today,
                "",
                "",
                None,
            ))
            .unwrap();
            assert!(!ins_json.contains("持续完成保持节奏"));
            assert!(!ins_json.contains("近 7 天累计达成"));
            assert!(!ins_json.contains("今 ("));
            assert!(ins_json.contains("保持节奏"));
        });
    }

    #[test]
    fn context_menu_quick_add_supports_attach_mode_and_non_disruptive_sync() {
        run_with_store(|| {
            let today = date::local_days_from_unix(date::now_unix_secs(), 8);
            let (mut state, _) = TodoState::load_or_seed(8);
            // Simulate user actively viewing the "work" list with sample-1 selected
            state.prefs.active_view = "list:work".into();
            state.prefs.selected_task_id = "sample-1".into();
            state.save().unwrap();

            let initial_rev = model::current_rev();
            let inv = PluginInvocation {
                invocation_id: "qa2".into(),
                command_id: "add-to-todo".into(),
                files: vec![PluginFile {
                    path: "/Users/demo/Specs/Design.fig".into(),
                    source: "local".into(),
                    is_directory: false,
                    file_name: Some("Design.fig".into()),
                    virtual_path: Some("/in/0/Design.fig".into()),
                }],
                work_directory: "/work".into(),
                parameters: None,
                culture: "zh-CN".into(),
            };
            let dlg = dialogs::build_quick_add_dialog(&state, &inv, today);
            assert!(validate_surface_v2(&dlg).is_empty());
            assert_eq!(dlg.data_model.as_ref().unwrap().get("qaListId"), Some(&json!("work")));

            // Switch dialog incrementally to "attach" mode (zero replace_root)
            let mut mode_dm = BTreeMap::new();
            mode_dm.insert("qaFileCount".into(), json!(1));
            let mode_upd = actions::handle_event(&make_event(
                "quick_add",
                "qa_mode_change",
                json!({ "value": "attach" }),
                mode_dm,
            ));
            assert!(mode_upd.replace_root.is_none());
            assert_eq!(mode_upd.patch_nodes.as_ref().map(|v| v[0].target_id.as_str()), Some("qa_mode_body_slot"));

            // Attach file to existing task "sample-1" (deduped on second submit)
            let mut attach_dm = BTreeMap::new();
            attach_dm.insert("qaMode".into(), json!("attach"));
            attach_dm.insert("qaTargetTaskId".into(), json!("sample-1"));
            attach_dm.insert(
                "qaFiles".into(),
                json!([{ "path": "/Users/demo/Specs/Design.fig", "name": "Design.fig", "isDir": false }]),
            );
            let attach_upd = actions::handle_event(&make_event("quick_add", "qa_submit", json!({}), attach_dm.clone()));
            assert!(attach_upd.completed);
            let _ = actions::handle_event(&make_event("quick_add", "qa_submit", json!({}), attach_dm));

            let (after_attach, _) = TodoState::load_or_seed(8);
            let t1 = after_attach.tasks.iter().find(|t| t.id == "sample-1").unwrap();
            assert_eq!(t1.attachments.len(), 1);
            assert!(model::current_rev() > initial_rev);

            // Visible open workspace timer tick detects new rev and performs ONE partial non-disruptive sync
            let mut tab_dm = BTreeMap::new();
            tab_dm.insert("renderedDay".into(), json!(today));
            tab_dm.insert("renderedRev".into(), json!(initial_rev));
            tab_dm.insert("renderedDoneToday".into(), json!(after_attach.completed_count_on(today, 8)));
            tab_dm.insert("renderedDailyGoal".into(), json!(5));
            tab_dm.insert("renderedInspectorTaskId".into(), json!("sample-1"));

            let mut sync_req = make_event("workspace", "refresh", json!({}), tab_dm.clone());
            sync_req.event_type = Some("timer".into());
            let sync_upd = actions::handle_event(&sync_req);
            assert!(sync_upd.replace_root.is_none());
            let targets: Vec<&str> = sync_upd
                .patch_nodes
                .as_ref()
                .unwrap()
                .iter()
                .map(|p| p.target_id.as_str())
                .collect();
            assert!(targets.contains(&"center_body_slot"));
            assert!(targets.contains(&"inspector_attach_slot"));
            assert!(!targets.contains(&"inspector_slot"));
            assert!(!targets.contains(&"rail_brand_slot"));
            assert!(!targets.contains(&"center_top_slot"));

            // Next timer tick with updated renderedRev is a pure no-op
            tab_dm.insert("renderedRev".into(), json!(model::current_rev()));
            let mut noop_req = make_event("workspace", "refresh", json!({}), tab_dm);
            noop_req.event_type = Some("timer".into());
            let noop_upd = actions::handle_event(&noop_req);
            assert!(noop_upd.replace_root.is_none());
            assert!(noop_upd.patch_nodes.is_none());

            // Creating a new task via right-click preserves the currently selected task in the open tab
            let mut new_dm = BTreeMap::new();
            new_dm.insert("qaMode".into(), json!("new"));
            new_dm.insert("qaTitle".into(), json!("新关联文件任务"));
            new_dm.insert("qaListId".into(), json!("inbox"));
            new_dm.insert("qaPriority".into(), json!("p2"));
            new_dm.insert("qaDate".into(), json!(""));
            new_dm.insert("qaFiles".into(), json!([{ "path": "/Users/demo/Docs/A.pdf", "name": "A.pdf", "isDir": false }]));
            let new_upd = actions::handle_event(&make_event("quick_add", "qa_submit", json!({}), new_dm));
            assert!(new_upd.completed);
            let (after_new, _) = TodoState::load_or_seed(8);
            assert_eq!(after_new.prefs.selected_task_id, "sample-1");
        });
    }

    #[test]
    fn task_cards_expose_right_click_direct_delete_in_list_and_board_views() {
        run_with_store(|| {
            let settings = PluginSettings::load(Some("zh-CN"));
            let today = date::local_days_from_unix(date::now_unix_secs(), settings.utc_offset_hours);
            let (mut state, _) = TodoState::load_or_seed(settings.utc_offset_hours);

            for layout in ["list", "board", "agenda"] {
                state.prefs.layout_mode = layout.into();
                let rendered = serde_json::to_string(&ui::build_workspace_surface(
                    &state, &settings, today, "", "", None,
                ))
                .unwrap();
                assert!(rendered.contains("\"contextMenu\""), "missing contextMenu in {layout}");
                assert!(rendered.contains("\"id\":\"delete_task\""), "missing delete_task menu in {layout}");
            }

            // Triggering context-menu delete removes the task directly (no confirm modal)
            let before = state.tasks.len();
            let mut dm = BTreeMap::new();
            dm.insert("renderedDay".into(), json!(today));
            dm.insert("renderedRev".into(), json!(model::current_rev()));
            dm.insert("renderedDoneToday".into(), json!(state.completed_count_on(today, 8)));
            dm.insert("renderedDailyGoal".into(), json!(5));
            dm.insert("renderedInspectorTaskId".into(), json!("sample-1"));

            let mut del_req = make_event("workspace", "delete_task", json!({ "taskId": "sample-2" }), dm);
            del_req.event_type = Some("context_action".into());
            let del_upd = actions::handle_event(&del_req);
            assert!(del_upd.confirm_modal.is_none());
            assert!(del_upd.replace_root.is_none());
            let (after, _) = TodoState::load_or_seed(8);
            assert_eq!(after.tasks.len(), before - 1);
            assert!(!after.tasks.iter().any(|t| t.id == "sample-2"));
        });
    }
}
