use crate::detector::{
    count_child_dev_projects, detect_project, is_likely_dev_project, scan_dev_projects,
};
use crate::models::{
    append_run_history, ensure_project_tracked, folder_name, load_default_timeout,
    load_managed_projects, load_run_history, paths_equal, relative_subpath, save_managed_projects,
    update_managed_project, DependencyItem, Ecosystem, ManagedProject, ProjectProfile,
    RunHistoryEntry, RunMode, RunOutcome,
};
use crate::preflight::{clear_tool_cache, first_blocking_missing, inspect_project_dependencies};
use crate::runner::{
    execute_project, find_running_job_for_project, list_managed_jobs, preview_command_line,
    read_managed_logs, stop_managed_job,
};
use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const SURFACE_ID: &str = "workspace";
const SCAN_SURFACE_ID: &str = "dev-scan-projects";

pub fn open_workspace(req: &PluginSurfaceEventRequest) -> Result<PluginSurfaceSchema, String> {
    let preferred_root = req
        .payload_str("projectRoot")
        .map(|s| s.to_string())
        .or_else(|| {
            req.invocation.files.first().map(|f| {
                let (root, _) =
                    crate::detector::resolve_project_from_selection(&f.path, f.is_directory);
                root
            })
        });

    if let Some(ref root) = preferred_root {
        ensure_project_tracked(root);
        if let Some(target) = req.payload_str("target") {
            update_managed_project(root, |p| p.selected_target = Some(target.to_string()));
        }
    }

    let dm = build_workspace_data(
        preferred_root.as_deref(),
        "all",
        "",
        "output",
        None,
        None,
        false,
        false,
    );

    let subtitle = dm
        .get("selectedProjectName")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    Ok(PluginSurfaceSchema {
        surface_id: SURFACE_ID.into(),
        title: "开发项目启动器".into(),
        subtitle,
        icon: Some("code".into()),
        presentation: "tab".into(),
        width: 1180,
        height: 760,
        resizable: true,
        refresh_interval_seconds: 5,
        hide_header: true,
        footer_left_key: Some("footerLeft".into()),
        footer_right_key: Some("footerRight".into()),
        footer_tone_key: Some("footerTone".into()),
        header_actions: vec![],
        status_text: None,
        data_model: Some(dm),
        send_data_keys: Some(vec![
            "selectedProjectRoot".into(),
            "ecosystemFilter".into(),
            "projectSearch".into(),
            "selectedTarget".into(),
            "targetWorkDir".into(),
            "buildConfig".into(),
            "extraArgs".into(),
            "cleanBeforeBuild".into(),
            "timeoutSecondsText".into(),
            "rightTab".into(),
            "selectedHistoryId".into(),
            "commandPreview".into(),
            "fixCommand".into(),
            "activeJobId".into(),
            "isSelectedRunning".into(),
            "runningCount".into(),
        ]),
        root: Some(build_workspace_tree()),
    })
}

pub fn handle_surface_event(req: &PluginSurfaceEventRequest) -> Result<PluginSurfaceUpdate, String> {
    // ── Child Dialog: Scan & Batch-Add Projects ──────────────────────────────
    match req.action_id.as_str() {
        "open_scan_dialog" => {
            return Ok(PluginSurfaceUpdate {
                child_surface: Some(build_scan_projects_dialog(None)),
                ..Default::default()
            });
        }
        "scan_selected_folder" => {
            let root = req
                .data_str("selectedProjectRoot")
                .filter(|s| !s.is_empty());
            return Ok(PluginSurfaceUpdate {
                child_surface: Some(build_scan_projects_dialog(root)),
                ..Default::default()
            });
        }
        "pick_scan_dir" => {
            let include_nested = req.data_bool("scanIncludeNested").unwrap_or(false);
            if let Some(parent) = host::pick_directory(Some("选择要扫描开发项目的文件夹"))? {
                return Ok(PluginSurfaceUpdate {
                    patch_data: Some(build_scan_patch(&parent, include_nested, None)),
                    ..Default::default()
                });
            }
            return Ok(PluginSurfaceUpdate::default());
        }
        "rescan_dir" | "toggle_scan_nested" => {
            let parent = req.data_str("scanRoot").unwrap_or("").trim().to_string();
            let include_nested = req.data_bool("scanIncludeNested").unwrap_or(false);
            if parent.is_empty() {
                return Ok(PluginSurfaceUpdate::default());
            }
            return Ok(PluginSurfaceUpdate {
                patch_data: Some(build_scan_patch(&parent, include_nested, None)),
                ..Default::default()
            });
        }
        "toggle_scan_check" => {
            let item = req.payload_str("itemId").unwrap_or("").to_string();
            let checked = req.payload_bool("checked").unwrap_or(false);
            let mut set = read_string_set(req, "scanChecked");
            if checked {
                set.insert(item);
            } else {
                set.remove(&item);
            }
            let parent = req.data_str("scanRoot").unwrap_or("");
            let include_nested = req.data_bool("scanIncludeNested").unwrap_or(false);
            return Ok(PluginSurfaceUpdate {
                patch_data: Some(build_scan_patch(parent, include_nested, Some(&set))),
                ..Default::default()
            });
        }
        "toggle_scan_all" => {
            let parent = req.data_str("scanRoot").unwrap_or("");
            let include_nested = req.data_bool("scanIncludeNested").unwrap_or(false);
            let existing = read_string_set(req, "scanChecked");
            let total = req
                .data_model
                .as_ref()
                .and_then(|m| m.get("scanItems"))
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            let empty = BTreeSet::new();
            let next = if existing.len() >= total && total > 0 {
                Some(&empty)
            } else {
                None
            };
            return Ok(PluginSurfaceUpdate {
                patch_data: Some(build_scan_patch(parent, include_nested, next)),
                ..Default::default()
            });
        }
        "confirm_add_scanned" => {
            let selected = read_string_set(req, "scanChecked");
            if selected.is_empty() {
                return Ok(PluginSurfaceUpdate::default());
            }
            for dir in &selected {
                ensure_project_tracked(dir);
            }
            return Ok(PluginSurfaceUpdate {
                completed: true,
                result: Some(PluginResult::default()),
                host_actions: Some(vec![PluginHostAction::toast(
                    format!("已添加 {} 个开发项目", selected.len()),
                    "success",
                )]),
                ..Default::default()
            });
        }
        "manual_add_single_project" => {
            if let Some(dir) = host::pick_directory(Some("选择单个开发项目目录"))? {
                if !is_likely_dev_project(&dir) && count_child_dev_projects(&dir) > 0 {
                    // Parent container directory picked: automatically populate scan results!
                    return Ok(PluginSurfaceUpdate {
                        patch_data: Some(build_scan_patch(&dir, false, None)),
                        host_actions: Some(vec![PluginHostAction::toast(
                            "检测到该目录包含多个子项目，已为你自动扫描列出",
                            "info",
                        )]),
                        ..Default::default()
                    });
                }
                ensure_project_tracked(&dir);
                return Ok(PluginSurfaceUpdate {
                    completed: true,
                    result: Some(PluginResult::default()),
                    host_actions: Some(vec![PluginHostAction::toast(
                        format!("已添加项目：{}", folder_name(&dir)),
                        "success",
                    )]),
                    ..Default::default()
                });
            }
            return Ok(PluginSurfaceUpdate::default());
        }
        "cancel_scan" => {
            return Ok(PluginSurfaceUpdate {
                completed: true,
                result: None,
                ..Default::default()
            });
        }
        _ => {}
    }

    let selected_root = req
        .data_str("selectedProjectRoot")
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let filter = req.data_str("ecosystemFilter").unwrap_or("all").to_string();
    let search = req.data_str("projectSearch").unwrap_or("").to_string();
    let right_tab = req.data_str("rightTab").unwrap_or("output").to_string();

    if let Some(ref root) = selected_root {
        sync_inline_controls_to_storage(root, req);
    }

    match req.action_id.as_str() {
        "refresh" => {
            // Low-frequency silent timer poll: pure in-memory host process list/log refresh (zero subprocesses).
            if req.event_type.as_deref() == Some("timer") {
                let jobs = list_managed_jobs(true);
                let live_running = jobs.iter().filter(|j| j.running).count();
                let prev_running = req
                    .data_model
                    .as_ref()
                    .and_then(|m| m.get("runningCount"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize;
                let prev_sel_running = req.data_bool("isSelectedRunning").unwrap_or(false);
                if live_running == 0 && prev_running == 0 && !prev_sel_running {
                    return Ok(PluginSurfaceUpdate::default());
                }
                let dm = build_workspace_data(
                    selected_root.as_deref(),
                    &filter,
                    &search,
                    &right_tab,
                    None,
                    None,
                    false,
                    false,
                );
                return Ok(SurfacePatch::new().merge_map(dm).build());
            }
            clear_tool_cache();
            let dm = build_workspace_data(
                selected_root.as_deref(),
                &filter,
                &search,
                &right_tab,
                None,
                None,
                true,
                true,
            );
            Ok(SurfacePatch::new()
                .merge_map(dm)
                .toast("已刷新项目列表与依赖状态", "success")
                .build())
        }

        "stop_project" | "project_ctx_stop" => {
            let target_root = req
                .payload_str("itemId")
                .or(selected_root.as_deref())
                .unwrap_or("");
            if target_root.is_empty() {
                return Ok(PluginSurfaceUpdate::default());
            }
            let jobs = list_managed_jobs(false);
            let job = find_running_job_for_project(&jobs, target_root);
            let Some(running_job) = job else {
                let dm = build_workspace_data(
                    selected_root.as_deref(),
                    &filter,
                    &search,
                    &right_tab,
                    None,
                    None,
                    false,
                    false,
                );
                return Ok(SurfacePatch::new()
                    .merge_map(dm)
                    .toast("该项目当前未在运行", "info")
                    .build());
            };
            let stop_res = stop_managed_job(&running_job.job_id)?;
            let tail = truncate_for_storage(&stop_res.output, 64 * 1024);
            update_managed_project(target_root, |p| {
                p.last_status = Some("ok".into());
                p.last_summary = Some("已手动停止".into());
                if !tail.trim().is_empty() {
                    p.last_output = Some(format!("状态：已手动停止\n\n{tail}"));
                }
            });
            let dm = build_workspace_data(
                Some(target_root),
                &filter,
                &search,
                "output",
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new()
                .merge_map(dm)
                .toast(format!("已停止 {}", folder_name(target_root)), "success")
                .build())
        }

        "stop_all_projects" => {
            let jobs = list_managed_jobs(false);
            let mut stopped = 0usize;
            for j in &jobs {
                if j.running && stop_managed_job(&j.job_id).is_ok() {
                    stopped += 1;
                }
            }
            let dm = build_workspace_data(
                selected_root.as_deref(),
                &filter,
                &search,
                &right_tab,
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new()
                .merge_map(dm)
                .toast(format!("已停止 {stopped} 个运行中的项目"), "success")
                .build())
        }

        "refresh_logs" => {
            let dm = build_workspace_data(
                selected_root.as_deref(),
                &filter,
                &search,
                "output",
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new().merge_map(dm).build())
        }

        "add_project" => {
            let picked = host::pick_directory(Some("选择本地开发项目或项目总目录"))?;
            let Some(dir) = picked else {
                return Ok(PluginSurfaceUpdate::default());
            };
            if !is_likely_dev_project(&dir) && count_child_dev_projects(&dir) > 0 {
                return Ok(PluginSurfaceUpdate {
                    child_surface: Some(build_scan_projects_dialog(Some(&dir))),
                    ..Default::default()
                });
            }
            ensure_project_tracked(&dir);
            let dm = build_workspace_data(Some(&dir), &filter, &search, "output", None, None, false, false);
            Ok(SurfacePatch::new()
                .merge_map(dm)
                .toast(format!("已添加项目 {}", folder_name(&dir)), "success")
                .build())
        }

        "filter_projects" => {
            let dm = build_workspace_data(
                selected_root.as_deref(),
                &filter,
                &search,
                &right_tab,
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new().merge_map(dm).build())
        }

        "select_project" => {
            let picked_root = req
                .payload_str("itemId")
                .or(selected_root.as_deref())
                .map(|s| s.to_string());
            let dm = build_workspace_data(
                picked_root.as_deref(),
                &filter,
                &search,
                "output",
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new().merge_map(dm).build())
        }

        "select_target" => {
            let target_id = req.payload_str("itemId").unwrap_or("default").to_string();
            if let Some(ref root) = selected_root {
                update_managed_project(root, |p| p.selected_target = Some(target_id.clone()));
            }
            let dm = build_workspace_data(
                selected_root.as_deref(),
                &filter,
                &search,
                &right_tab,
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new().merge_map(dm).build())
        }

        "config_changed" => {
            let dm = build_workspace_data(
                selected_root.as_deref(),
                &filter,
                &search,
                &right_tab,
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new().merge_map(dm).build())
        }

        "open_switch_ecosystem" => {
            let Some(ref root) = selected_root else {
                return Ok(PluginSurfaceUpdate::default());
            };
            let projects = load_managed_projects();
            let current = projects.iter().find(|p| paths_equal(&p.root, root));
            let profile = detect_project(
                root,
                current.and_then(|p| p.preferred_ecosystem.as_deref()),
                false,
            );
            let options: Vec<PluginSelectOption> = profile
                .detected_ecosystems
                .iter()
                .map(|e| PluginSelectOption {
                    value: e.id().into(),
                    label: e.label().into(),
                    description: Some(format!("主工具：{}", e.primary_tool())),
                })
                .collect();
            let form = PluginFormSchema {
                title: "切换项目语言生态".into(),
                subtitle: Some(format!(
                    "{} 内检测到多种技术栈，可自由切换启动方式：",
                    profile.name
                )),
                submit_label: Some("切换".into()),
                cancel_label: Some("取消".into()),
                fields: vec![PluginFormField {
                    id: "ecosystem".into(),
                    field_type: "select".into(),
                    label: "当前使用的语言栈".into(),
                    default: Some(json!(profile.ecosystem.id())),
                    required: true,
                    options: Some(options),
                    ..Default::default()
                }],
                ..Default::default()
            };
            Ok(PluginSurfaceUpdate {
                form_modal: Some(form),
                form_modal_submit_action_id: Some("submit_switch_ecosystem".into()),
                ..Default::default()
            })
        }

        "submit_switch_ecosystem" => {
            if let (Some(ref root), Some(eco)) = (selected_root.as_ref(), req.form_str("ecosystem"))
            {
                update_managed_project(root, |p| {
                    p.preferred_ecosystem = Some(eco.to_string());
                    p.selected_target = None;
                });
            }
            let dm = build_workspace_data(
                selected_root.as_deref(),
                &filter,
                &search,
                "output",
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new()
                .merge_map(dm)
                .toast("已切换项目语言生态", "success")
                .build())
        }

        "run_direct" | "run_rebuild" | "run_build" | "run_install_deps" | "run_test" => {
            let Some(ref root) = selected_root else {
                return Ok(SurfacePatch::new()
                    .toast("请先在左侧选择或添加一个项目", "warning")
                    .build());
            };
            let mode = match req.action_id.as_str() {
                "run_direct" => RunMode::DirectRun,
                "run_rebuild" => RunMode::RebuildAndRun,
                "run_build" => RunMode::BuildOnly,
                "run_install_deps" => RunMode::InstallDeps,
                _ => RunMode::Test,
            };
            run_for_project_and_patch(root, mode, &filter, &search)
        }

        "check_deps" => {
            let Some(ref root) = selected_root else {
                return Ok(PluginSurfaceUpdate::default());
            };
            clear_tool_cache();
            let dm = build_workspace_data(
                Some(root),
                &filter,
                &search,
                &right_tab,
                None,
                None,
                true,
                true,
            );
            let has_missing = dm
                .get("hasMissingDeps")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let (msg, sev) = if has_missing {
                ("检测到缺失的底层依赖，请查看红色告警提示", "warning")
            } else {
                ("底层工具链与项目依赖均已就绪", "success")
            };
            Ok(SurfacePatch::new().merge_map(dm).toast(msg, sev).build())
        }

        "switch_right_tab" => {
            let dm = build_workspace_data(
                selected_root.as_deref(),
                &filter,
                &search,
                &right_tab,
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new().merge_map(dm).build())
        }

        "select_history" => {
            let hist_id = req.payload_str("itemId").unwrap_or("");
            let history = load_run_history();
            let chosen = history.iter().find(|h| h.id == hist_id);
            let mut patch = SurfacePatch::new().set("selectedHistoryId", json!(hist_id));
            if let Some(entry) = chosen {
                patch = patch
                    .set("targetWorkDir", json!(entry.work_dir))
                    .set("targetWorkDirLabel", json!(format!("目录：{}", entry.work_dir)))
                    .set("commandPreview", json!(entry.command_display))
                    .set("outputStatusText", json!(status_badge_label(&entry.status)))
                    .set("outputStatusTone", json!(status_to_tone(&entry.status)))
                    .set("outputText", json!(entry.output_text))
                    .set("rightTab", json!("output"));
            }
            Ok(patch.build())
        }

        "clear_output" => {
            if let Some(ref root) = selected_root {
                update_managed_project(root, |p| {
                    p.last_output = None;
                    p.last_summary = None;
                });
            }
            Ok(SurfacePatch::new()
                .set("outputText", json!("已清空运行输出。点击中栏按钮重新执行。"))
                .set("hasDiagnostic", json!(false))
                .set("outputStatusText", json!("空闲"))
                .set("outputStatusTone", json!("neutral"))
                .build())
        }

        "copy_command" => {
            let cmd = req.data_str("commandPreview").unwrap_or("").trim();
            if cmd.is_empty() {
                return Ok(SurfacePatch::new()
                    .toast("暂无可复制的命令", "warning")
                    .build());
            }
            Ok(SurfacePatch::new()
                .host_action(PluginHostAction::copy_text(cmd))
                .toast("已复制启动命令到剪贴板", "success")
                .build())
        }

        "copy_fix_command" => {
            let cmd = req.data_str("fixCommand").unwrap_or("").trim();
            if cmd.is_empty() {
                return Ok(SurfacePatch::new()
                    .toast("暂无修复命令", "warning")
                    .build());
            }
            Ok(SurfacePatch::new()
                .host_action(PluginHostAction::copy_text(cmd))
                .toast(format!("已复制修复命令：{cmd}"), "success")
                .build())
        }

        "copy_output" => {
            let text = selected_root
                .as_deref()
                .and_then(|r| {
                    load_managed_projects()
                        .into_iter()
                        .find(|p| paths_equal(&p.root, r))
                        .and_then(|p| p.last_output)
                })
                .unwrap_or_default();
            if text.trim().is_empty() {
                return Ok(SurfacePatch::new()
                    .toast("当前没有可复制的运行日志", "warning")
                    .build());
            }
            Ok(SurfacePatch::new()
                .host_action(PluginHostAction::copy_text(text))
                .toast("已复制完整运行日志", "success")
                .build())
        }

        "open_project_folder" => {
            let target_dir = req
                .payload_str("itemId")
                .or_else(|| req.data_str("targetWorkDir").filter(|s| !s.is_empty()))
                .or(selected_root.as_deref())
                .unwrap_or("");
            if target_dir.is_empty() {
                return Ok(PluginSurfaceUpdate::default());
            }
            Ok(SurfacePatch::new()
                .host_action(PluginHostAction::open_folder(target_dir))
                .build())
        }

        "open_project_terminal" | "launch_in_terminal" => {
            let target_dir = req
                .payload_str("itemId")
                .or_else(|| req.data_str("targetWorkDir").filter(|s| !s.is_empty()))
                .or(selected_root.as_deref())
                .unwrap_or("");
            if target_dir.is_empty() {
                return Ok(PluginSurfaceUpdate::default());
            }
            let cmd = req.data_str("commandPreview").unwrap_or("").trim();
            let mut patch =
                SurfacePatch::new().host_action(PluginHostAction::open_terminal(target_dir));
            if !cmd.is_empty() && req.action_id == "launch_in_terminal" {
                patch = patch
                    .host_action(PluginHostAction::copy_text(cmd))
                    .toast("已复制命令并在执行目录打开终端（⌘V 回车即启动）", "success");
            }
            Ok(patch.build())
        }

        "open_settings" => Ok(SurfacePatch::new()
            .host_action(PluginHostAction::open_plugin_settings())
            .build()),

        "project_pin" => {
            if let Some(root) = req.payload_str("itemId") {
                update_managed_project(root, |p| p.pinned = !p.pinned);
            }
            let dm = build_workspace_data(
                selected_root.as_deref(),
                &filter,
                &search,
                &right_tab,
                None,
                None,
                false,
                false,
            );
            Ok(SurfacePatch::new().merge_map(dm).build())
        }

        "project_remove" => {
            if let Some(root) = req.payload_str("itemId") {
                let mut projects = load_managed_projects();
                projects.retain(|p| p.root != root);
                save_managed_projects(&projects);
                let _ = host::revoke_authorized_directory(root);
            }
            let dm = build_workspace_data(None, &filter, &search, &right_tab, None, None, false, false);
            Ok(SurfacePatch::new()
                .merge_map(dm)
                .toast("已从列表移除该项目", "info")
                .build())
        }

        "project_ctx_direct" => {
            if let Some(root) = req.payload_str("itemId") {
                return run_for_project_and_patch(root, RunMode::DirectRun, &filter, &search);
            }
            Ok(PluginSurfaceUpdate::default())
        }

        "project_ctx_rebuild" => {
            if let Some(root) = req.payload_str("itemId") {
                return run_for_project_and_patch(root, RunMode::RebuildAndRun, &filter, &search);
            }
            Ok(PluginSurfaceUpdate::default())
        }

        _ => Ok(PluginSurfaceUpdate::default()),
    }
}

// ── Child Dialog: Scan & Batch-Add Multiple Projects ─────────────────────────

pub fn build_scan_projects_dialog(initial_root: Option<&str>) -> PluginSurfaceSchema {
    let dm = match initial_root.filter(|s| !s.trim().is_empty()) {
        Some(dir) => build_scan_patch(dir, false, None),
        None => {
            let mut m = BTreeMap::new();
            m.insert("scanRoot".into(), json!(""));
            m.insert("scanIncludeNested".into(), json!(false));
            m.insert("scanItems".into(), json!([]));
            m.insert("scanChecked".into(), json!([]));
            m.insert("scanSelected".into(), json!(""));
            m.insert(
                "scanSummary".into(),
                json!("选择包含多个项目的总文件夹（如 ~/Projects），自动识别内部所有开发项目："),
            );
            m.insert("toggleScanAllText".into(), json!("全选"));
            m.insert("hasScanCandidates".into(), json!(false));
            m.insert("hasScanSelection".into(), json!(false));
            m.insert("addScanButtonText".into(), json!("添加选中项目 (0)"));
            m
        }
    };

    let top_row = ui::pane_header(vec![ui::column(
        8.0,
        vec![
            ui::grid(
                Some("Auto,*,Auto,Auto"),
                None,
                vec![
                    ui::text("扫描目录").col(0).align_v("center"),
                    ui::text_input("点击右侧「选择…」指定大文件夹", "scanRoot")
                        .id("scan_root_input")
                        .col(1),
                    ui::button("选择…", "secondary", "pick_scan_dir").col(2),
                    ui::button("重新扫描", "secondary", "rescan_dir")
                        .col(3)
                        .enabled(PluginUiBinding::path("scanRoot")),
                ],
            )
            .col_spacing(8.0),
            ui::toggle("深入扫描项目内部子项目（适用于 Monorepo）", "scanIncludeNested")
                .id("scan_nested_toggle")
                .on("change", "toggle_scan_nested"),
        ],
    )])
    .prop("border", json!(false))
    .padding("16,12,16,8");

    let summary_row = ui::grid(
        Some("*,Auto"),
        None,
        vec![
            ui::text_variant("", "muted")
                .col(0)
                .bind("text", PluginUiBinding::path("scanSummary")),
            ui::button("取消全选", "ghost", "toggle_scan_all")
                .col(1)
                .visible(PluginUiBinding::path("hasScanCandidates"))
                .bind("label", PluginUiBinding::path("toggleScanAllText")),
        ],
    )
    .padding("16,4,16,6");

    let list_box = ui::column(
        0.0,
        vec![ui::list(
            "scanItems",
            "scanSelected",
            "尚未扫描到新的开发项目。点击右上角「选择…」扫描父文件夹，或点左下角手动添加单个项目。",
        )
        .id("scan_list")
        .checkable(true)
        .on("check", "toggle_scan_check")],
    )
    .prop("background", json!("SurfaceMutedBrush"))
    .prop("cornerRadius", json!(10))
    .padding("6")
    .margin("16,0,16,12");

    let footer = ui::pane_footer(vec![ui::grid(
        Some("Auto,*,Auto,Auto"),
        None,
        vec![
            ui::button("手动添加单个目录", "secondary", "manual_add_single_project").col(0),
            ui::spacer(8.0, 1.0).col(1),
            ui::button("取消", "secondary", "cancel_scan").col(2),
            ui::button("添加选中项目 (0)", "primary", "confirm_add_scanned")
                .col(3)
                .enabled(PluginUiBinding::path("hasScanSelection"))
                .bind("label", PluginUiBinding::path("addScanButtonText")),
        ],
    )
    .col_spacing(8.0)])
    .padding("16,10");

    PluginSurfaceSchema {
        surface_id: SCAN_SURFACE_ID.into(),
        title: "扫描并添加开发项目".into(),
        subtitle: None,
        icon: Some("code".into()),
        presentation: "dialog".into(),
        width: 660,
        height: 500,
        resizable: true,
        data_model: Some(dm),
        root: Some(ui::pane(vec![ui::grid(
            None,
            Some("Auto,Auto,*,Auto"),
            vec![
                top_row.row(0),
                summary_row.row(1),
                list_box.row(2),
                footer.row(3),
            ],
        )
        .row_spacing(0.0)])),
        ..Default::default()
    }
}

fn build_scan_patch(
    parent: &str,
    include_nested: bool,
    checked_override: Option<&BTreeSet<String>>,
) -> BTreeMap<String, Value> {
    let tracked: BTreeSet<String> = load_managed_projects()
        .into_iter()
        .map(|p| p.root)
        .collect();
    let scanned = scan_dev_projects(parent.trim(), 3, include_nested);
    let candidates: Vec<_> = scanned
        .into_iter()
        .filter(|p| !tracked.contains(&p.root))
        .collect();

    let checked: BTreeSet<String> = match checked_override {
        Some(set) => candidates
            .iter()
            .filter(|c| set.contains(&c.root))
            .map(|c| c.root.clone())
            .collect(),
        None => candidates.iter().map(|c| c.root.clone()).collect(),
    };

    let items: Vec<Value> = candidates
        .iter()
        .map(|c| {
            let rel = relative_subpath(parent, &c.root);
            json!({
                "id": c.root,
                "title": c.name,
                "subtitle": if rel == "." { c.root.clone() } else { rel },
                "rightText": c.framework_label,
                "checked": checked.contains(&c.root),
                "tooltip": c.root
            })
        })
        .collect();

    let all_checked = !candidates.is_empty() && checked.len() == candidates.len();
    let mut patch = BTreeMap::new();
    patch.insert("scanRoot".into(), json!(parent));
    patch.insert("scanIncludeNested".into(), json!(include_nested));
    patch.insert("scanItems".into(), json!(items));
    patch.insert(
        "scanChecked".into(),
        json!(checked.iter().cloned().collect::<Vec<_>>()),
    );
    patch.insert("hasScanCandidates".into(), json!(!candidates.is_empty()));
    patch.insert("hasScanSelection".into(), json!(!checked.is_empty()));
    patch.insert(
        "scanSummary".into(),
        json!(if candidates.is_empty() {
            "未在该目录下发现尚未添加的开发项目（可勾选「深入扫描子项目」重试）。".to_string()
        } else {
            format!("发现 {} 个尚未添加的开发项目：", candidates.len())
        }),
    );
    patch.insert(
        "toggleScanAllText".into(),
        json!(if all_checked { "取消全选" } else { "全选" }),
    );
    patch.insert(
        "addScanButtonText".into(),
        json!(format!("添加选中项目 ({})", checked.len())),
    );
    patch
}

fn read_string_set(req: &PluginSurfaceEventRequest, key: &str) -> BTreeSet<String> {
    req.data_model
        .as_ref()
        .and_then(|m| m.get(key))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn sync_inline_controls_to_storage(root: &str, req: &PluginSurfaceEventRequest) {
    let build_cfg = req.data_str("buildConfig").map(|s| s.to_string());
    let extra = req.data_str("extraArgs").map(|s| s.to_string());
    let clean = req.data_bool("cleanBeforeBuild");
    let timeout = req
        .data_str("timeoutSecondsText")
        .and_then(|s| s.trim().parse::<i32>().ok())
        .map(|v| v.clamp(10, 600));

    if build_cfg.is_some() || extra.is_some() || clean.is_some() || timeout.is_some() {
        update_managed_project(root, |p| {
            if let Some(c) = build_cfg {
                if c == "Debug" || c == "Release" {
                    p.build_config = c;
                }
            }
            if let Some(e) = extra {
                p.extra_args = e;
            }
            if let Some(cl) = clean {
                p.clean_before_build = cl;
            }
            if let Some(t) = timeout {
                p.timeout_seconds = Some(t);
            }
        });
    }
}

fn run_for_project_and_patch(
    root: &str,
    mode: RunMode,
    filter: &str,
    search: &str,
) -> Result<PluginSurfaceUpdate, String> {
    let managed = ensure_project_tracked(root);
    let profile = detect_project(root, managed.preferred_ecosystem.as_deref(), true);
    let target = managed
        .selected_target
        .clone()
        .filter(|t| profile.targets.iter().any(|x| x.id == *t))
        .unwrap_or_else(|| profile.default_target_id());
    let timeout = managed.timeout_seconds.unwrap_or_else(load_default_timeout);

    let outcome = execute_project(
        &profile,
        mode,
        &target,
        &managed.build_config,
        &managed.extra_args,
        managed.clean_before_build,
        timeout,
    );

    let status_code = if outcome.running {
        "running"
    } else if outcome.ok {
        "ok"
    } else if outcome.timed_out {
        "timeout"
    } else if outcome.stage == "启动前依赖检测" {
        "missing"
    } else {
        "error"
    };

    let combined = truncate_for_storage(&outcome.combined_output(), 64 * 1024);

    update_managed_project(root, |p| {
        p.selected_target = Some(target.clone());
        p.last_status = Some(status_code.to_string());
        p.last_summary = Some(outcome.summary.clone());
        p.last_command = Some(outcome.command_display.clone());
        p.last_output = Some(combined.clone());
        if let Some(ref jid) = outcome.job_id {
            p.last_job_id = Some(jid.clone());
        }
    });

    let hist_id = format!(
        "run-{}-{}",
        load_run_history().len() + 1,
        profile.name.replace(' ', "_")
    );
    append_run_history(RunHistoryEntry {
        id: hist_id,
        project_root: profile.root.clone(),
        project_name: profile.name.clone(),
        mode_label: mode.label().into(),
        target_label: target.clone(),
        work_dir: outcome.work_dir.clone(),
        command_display: outcome.command_display.clone(),
        status: status_code.to_string(),
        summary: outcome.summary.clone(),
        output_text: truncate_for_storage(&combined, 12 * 1024),
    });

    let dm = build_workspace_data(
        Some(root),
        filter,
        search,
        "output",
        Some(&outcome),
        Some(&profile),
        false,
        false,
    );
    let toast_sev = if outcome.ok {
        "success"
    } else if outcome.timed_out {
        "warning"
    } else {
        "danger"
    };
    Ok(SurfacePatch::new()
        .merge_map(dm)
        .toast(outcome.summary.clone(), toast_sev)
        .build())
}

#[allow(clippy::too_many_arguments)]
fn build_workspace_data(
    preferred_root: Option<&str>,
    filter: &str,
    search: &str,
    right_tab: &str,
    latest_outcome: Option<&RunOutcome>,
    cached_profile: Option<&ProjectProfile>,
    force_refresh_deps: bool,
    probe_selected_cli: bool,
) -> BTreeMap<String, Value> {
    let mut managed = load_managed_projects();
    managed.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| folder_name(&a.root).cmp(&folder_name(&b.root)))
    });

    let mut project_profiles: Vec<(ManagedProject, ProjectProfile)> = managed
        .into_iter()
        .map(|m| {
            let prof = match cached_profile {
                Some(p) if paths_equal(&p.root, &m.root) => p.clone(),
                _ => detect_project(&m.root, m.preferred_ecosystem.as_deref(), false),
            };
            (m, prof)
        })
        .collect();

    let query_lower = search.trim().to_ascii_lowercase();
    let filtered: Vec<&(ManagedProject, ProjectProfile)> = project_profiles
        .iter()
        .filter(|(m, p)| {
            let match_filter = match filter {
                "all" => true,
                grp => p.ecosystem.filter_group() == grp,
            };
            let match_search = query_lower.is_empty()
                || p.name.to_ascii_lowercase().contains(&query_lower)
                || p.framework_label.to_ascii_lowercase().contains(&query_lower)
                || m.root.to_ascii_lowercase().contains(&query_lower);
            match_filter && match_search
        })
        .collect();

    let managed_jobs = list_managed_jobs(true);
    let total_running = managed_jobs.iter().filter(|j| j.running).count();

    let project_items: Vec<Value> = filtered
        .iter()
        .map(|(m, p)| {
            let running_job = find_running_job_for_project(&managed_jobs, &m.root);
            let mut obj = json!({
                "id": m.root,
                "title": p.name,
                "pinned": m.pinned,
                "subtitle": p.framework_label,
                "detail": p.ecosystem.short_badge(),
                "icon": "code",
                "tooltip": m.root
            });
            if let Some(map) = obj.as_object_mut() {
                if running_job.is_some() {
                    map.insert("countBadge".into(), json!("运行中"));
                    map.insert("countTone".into(), json!("success"));
                } else {
                    match m.last_status.as_deref() {
                        Some("missing") => {
                            map.insert("countBadge".into(), json!("缺依赖"));
                            map.insert("countTone".into(), json!("danger"));
                        }
                        Some("error") => {
                            map.insert("countBadge".into(), json!("失败"));
                            map.insert("countTone".into(), json!("danger"));
                        }
                        Some("timeout") => {
                            map.insert("countBadge".into(), json!("超时"));
                            map.insert("countTone".into(), json!("warning"));
                        }
                        Some("ok") => {
                            map.insert("cleanDot".into(), json!(true));
                        }
                        _ => {}
                    }
                }
            }
            obj
        })
        .collect();

    let problem_count = project_profiles
        .iter()
        .filter(|(m, _)| {
            find_running_job_for_project(&managed_jobs, &m.root).is_none()
                && matches!(m.last_status.as_deref(), Some("missing") | Some("error"))
        })
        .count();

    let footer_left = if project_profiles.is_empty() {
        "共 0 个开发项目".to_string()
    } else if total_running > 0 {
        format!("共 {} 个项目 · {} 个运行中", project_profiles.len(), total_running)
    } else if problem_count > 0 {
        format!(
            "共 {} 个项目 · {} 个存在依赖或构建错误",
            project_profiles.len(),
            problem_count
        )
    } else {
        format!("共 {} 个项目 · 支持 10 大主流开发生态", project_profiles.len())
    };

    let selected_idx = preferred_root
        .and_then(|r| project_profiles.iter().position(|(m, _)| paths_equal(&m.root, r)))
        .or_else(|| {
            filtered
                .first()
                .and_then(|(fm, _)| project_profiles.iter().position(|(m, _)| paths_equal(&m.root, &fm.root)))
        })
        .or_else(|| if project_profiles.is_empty() { None } else { Some(0) });

    if let Some(idx) = selected_idx {
        let should_probe = probe_selected_cli
            && cached_profile
                .map(|cp| !paths_equal(&cp.root, &project_profiles[idx].0.root))
                .unwrap_or(true);
        if should_probe {
            let root = project_profiles[idx].0.root.clone();
            let pref = project_profiles[idx].0.preferred_ecosystem.clone();
            project_profiles[idx].1 = detect_project(&root, pref.as_deref(), true);
        }
    }

    let mut dm = BTreeMap::new();
    dm.insert(
        "projectCountText".into(),
        json!(format!("开发项目 ({})", project_profiles.len())),
    );
    dm.insert("footerLeft".into(), json!(footer_left));
    dm.insert("ecosystemFilter".into(), json!(filter));
    dm.insert("projectSearch".into(), json!(search));
    dm.insert("projectItems".into(), json!(project_items));
    dm.insert("rightTab".into(), json!(right_tab));
    dm.insert("runningCount".into(), json!(total_running as i64));
    dm.insert("hasAnyRunning".into(), json!(total_running > 0));

    let history = load_run_history();
    let history_items: Vec<Value> = history
        .iter()
        .map(|h| {
            json!({
                "id": h.id,
                "title": format!("{} · {}", h.project_name, h.mode_label),
                "subtitle": h.summary,
                "detail": h.command_display,
                "badge": status_badge_label(&h.status),
                "badgeTone": status_to_tone(&h.status),
                "tooltip": format!("{}\n$ {}", h.work_dir, h.command_display)
            })
        })
        .collect();
    dm.insert("historyItems".into(), json!(history_items));
    dm.insert("selectedHistoryId".into(), json!(""));

    let Some(idx) = selected_idx else {
        dm.insert("hasSelectedProject".into(), json!(false));
        dm.insert("isSelectedRunning".into(), json!(false));
        dm.insert("hasActiveJob".into(), json!(false));
        dm.insert("activeJobId".into(), json!(""));
        dm.insert("rebuildButtonLabel".into(), json!("重新编译并启动"));
        dm.insert("selectedProjectRoot".into(), json!(""));
        dm.insert("selectedProjectName".into(), json!(""));
        dm.insert("selectedFramework".into(), json!(""));
        dm.insert("hasMultipleEcosystems".into(), json!(false));
        dm.insert("hasChildProjectsBanner".into(), json!(false));
        dm.insert("childProjectsMessage".into(), json!(""));
        dm.insert("hasMissingDeps".into(), json!(false));
        dm.insert("missingDepTitle".into(), json!(""));
        dm.insert("missingDepMessage".into(), json!(""));
        dm.insert("fixCommand".into(), json!(""));
        dm.insert("hasFixCommand".into(), json!(false));
        dm.insert("targetItems".into(), json!([]));
        dm.insert("selectedTarget".into(), json!(""));
        dm.insert("targetWorkDir".into(), json!(""));
        dm.insert("targetWorkDirLabel".into(), json!(""));
        dm.insert("buildConfig".into(), json!("Debug"));
        dm.insert("extraArgs".into(), json!(""));
        dm.insert("cleanBeforeBuild".into(), json!(false));
        dm.insert(
            "timeoutSecondsText".into(),
            json!(load_default_timeout().to_string()),
        );
        dm.insert("dependencyItems".into(), json!([]));
        dm.insert("commandPreview".into(), json!(""));
        dm.insert("hasDiagnostic".into(), json!(false));
        dm.insert("diagnosticTitle".into(), json!(""));
        dm.insert("diagnosticReason".into(), json!(""));
        dm.insert("suggestSettings".into(), json!(false));
        dm.insert("suggestRebuild".into(), json!(false));
        dm.insert("suggestInstallDeps".into(), json!(false));
        dm.insert("suggestTerminal".into(), json!(false));
        dm.insert("outputStatusText".into(), json!("空闲"));
        dm.insert("outputStatusTone".into(), json!("neutral"));
        dm.insert(
            "outputText".into(),
            json!("添加或扫描本地开发项目，即可在此查看编译与运行输出。"),
        );
        dm.insert("footerRight".into(), json!("就绪"));
        dm.insert("footerTone".into(), json!("none"));
        return dm;
    };

    let (managed_sel, profile_sel) = &project_profiles[idx];
    let selected_target = managed_sel
        .selected_target
        .clone()
        .filter(|t| profile_sel.targets.iter().any(|x| x.id == *t))
        .unwrap_or_else(|| profile_sel.default_target_id());
    let target_work_dir = profile_sel.resolve_work_dir(&selected_target);

    // If the selected folder is an unrecognized parent container (like `~/Projects`), detect child projects!
    let child_count = if profile_sel.ecosystem == Ecosystem::Unknown {
        count_child_dev_projects(&profile_sel.root)
    } else {
        0
    };
    let has_child_banner = child_count > 0;
    let child_msg = if has_child_banner {
        format!(
            "当前目录不是单个项目，但内部包含 {child_count} 个可识别的开发项目。点击下方按钮一键批量扫描导入。"
        )
    } else {
        String::new()
    };

    let display_deps: Vec<DependencyItem> = inspect_project_dependencies(
        profile_sel,
        &selected_target,
        &managed_sel.build_config,
        force_refresh_deps,
    );
    // Only treat Layer-1 missing toolchains as a top-level blocking red banner while browsing;
    // Layer-2 missing artifacts (like unbuilt bin/Release) remain visible in the checklist.
    let blocking_dep = first_blocking_missing(
        &display_deps
            .iter()
            .filter(|d| !matches!(d.id.as_str(), "dotnet-artifacts" | "node-modules" | "dart-packages"))
            .cloned()
            .collect::<Vec<_>>(),
    )
    .and_then(|b| display_deps.iter().find(|d| d.id == b.id));
    let any_missing = blocking_dep.is_some() && !has_child_banner;

    let (footer_right, footer_tone) = if has_child_banner {
        (format!("发现 {child_count} 个内部子项目，可扫描导入"), "warning")
    } else if let Some(miss) = blocking_dep {
        (format!("缺少依赖：{}", miss.name), "danger")
    } else {
        let ready_summary = display_deps
            .first()
            .map(|d| format!("{} · {}", d.name, d.detail))
            .unwrap_or_else(|| "环境就绪".into());
        (ready_summary, "success")
    };

    let target_items: Vec<Value> = profile_sel
        .targets
        .iter()
        .map(|t| {
            json!({
                "id": t.id,
                "title": t.label,
                "detail": t.detail,
                "badge": if t.id == selected_target { "当前" } else { "" },
                "badgeTone": "accent",
                "tooltip": format!("执行目录：{}", t.work_dir)
            })
        })
        .collect();
    let dep_items: Vec<Value> = display_deps
        .iter()
        .map(|d| {
            json!({
                "id": d.id,
                "title": d.name,
                "detail": d.detail,
                "badge": d.status.badge_text(),
                "badgeTone": d.status.badge_tone(),
                "badgeColor": d.status.badge_color(),
                "tooltip": d.install_hint.clone().unwrap_or_else(|| d.detail.clone())
            })
        })
        .collect();

    let timeout = managed_sel
        .timeout_seconds
        .unwrap_or_else(load_default_timeout);
    let cmd_preview = preview_command_line(
        profile_sel,
        RunMode::DirectRun,
        &selected_target,
        &managed_sel.build_config,
        &managed_sel.extra_args,
        managed_sel.clean_before_build,
    );

    let active_job = find_running_job_for_project(&managed_jobs, &managed_sel.root)
        .or_else(|| {
            managed_sel
                .last_job_id
                .as_deref()
                .and_then(|jid| managed_jobs.iter().find(|j| j.job_id == jid))
        });
    let is_sel_running = active_job.map(|j| j.running).unwrap_or(false);
    let active_job_id = active_job.map(|j| j.job_id.clone()).unwrap_or_default();

    dm.insert("hasSelectedProject".into(), json!(true));
    dm.insert("isSelectedRunning".into(), json!(is_sel_running));
    dm.insert("hasActiveJob".into(), json!(!active_job_id.is_empty()));
    dm.insert("activeJobId".into(), json!(active_job_id));
    dm.insert(
        "rebuildButtonLabel".into(),
        json!(if is_sel_running { "重编译并重启" } else { "重新编译并启动" }),
    );
    dm.insert("selectedProjectRoot".into(), json!(managed_sel.root));
    dm.insert("selectedProjectName".into(), json!(profile_sel.name));
    dm.insert("selectedFramework".into(), json!(profile_sel.framework_label));
    dm.insert(
        "hasMultipleEcosystems".into(),
        json!(profile_sel.detected_ecosystems.len() > 1),
    );
    dm.insert("hasChildProjectsBanner".into(), json!(has_child_banner));
    dm.insert("childProjectsMessage".into(), json!(child_msg));
    dm.insert("hasMissingDeps".into(), json!(any_missing));
    dm.insert(
        "missingDepTitle".into(),
        json!(blocking_dep
            .map(|d| format!("缺少底层依赖：{}", d.name))
            .unwrap_or_default()),
    );
    dm.insert(
        "missingDepMessage".into(),
        json!(blocking_dep.map(|d| d.detail.clone()).unwrap_or_default()),
    );
    dm.insert("targetItems".into(), json!(target_items));
    dm.insert("selectedTarget".into(), json!(selected_target));
    dm.insert("targetWorkDir".into(), json!(target_work_dir));
    dm.insert(
        "targetWorkDirLabel".into(),
        json!(format!("执行目录：{target_work_dir}")),
    );
    dm.insert("buildConfig".into(), json!(managed_sel.build_config));
    dm.insert("extraArgs".into(), json!(managed_sel.extra_args));
    dm.insert(
        "cleanBeforeBuild".into(),
        json!(managed_sel.clean_before_build),
    );
    dm.insert("timeoutSecondsText".into(), json!(timeout.to_string()));
    dm.insert("dependencyItems".into(), json!(dep_items));
    dm.insert(
        "commandPreview".into(),
        json!(latest_outcome
            .map(|o| o.command_display.clone())
            .unwrap_or(cmd_preview)),
    );
    dm.insert("footerRight".into(), json!(footer_right));
    dm.insert("footerTone".into(), json!(footer_tone));

    if let Some(outcome) = latest_outcome {
        let diag = outcome.diagnostic.as_ref();
        let fix_cmd = diag
            .and_then(|d| d.fix_command.clone())
            .or_else(|| blocking_dep.and_then(|d| d.install_hint.clone()))
            .unwrap_or_default();
        dm.insert("hasDiagnostic".into(), json!(diag.is_some()));
        dm.insert(
            "diagnosticTitle".into(),
            json!(diag.map(|d| d.title.clone()).unwrap_or_default()),
        );
        dm.insert(
            "diagnosticReason".into(),
            json!(diag.map(|d| d.reason.clone()).unwrap_or_default()),
        );
        dm.insert("fixCommand".into(), json!(fix_cmd));
        dm.insert("hasFixCommand".into(), json!(!fix_cmd.is_empty()));
        dm.insert(
            "suggestSettings".into(),
            json!(diag.map(|d| d.suggest_settings).unwrap_or(false)),
        );
        dm.insert(
            "suggestRebuild".into(),
            json!(diag.map(|d| d.suggest_rebuild).unwrap_or(false)),
        );
        dm.insert(
            "suggestInstallDeps".into(),
            json!(diag.map(|d| d.suggest_install_deps).unwrap_or(false)),
        );
        dm.insert(
            "suggestTerminal".into(),
            json!(diag.map(|d| d.suggest_terminal).unwrap_or(false)),
        );
        let (badge_label, tone) = if outcome.running {
            ("运行中", "success")
        } else if outcome.ok {
            ("成功", "success")
        } else if outcome.timed_out {
            ("超时", "warning")
        } else if outcome.stage == "启动前依赖检测" {
            ("缺依赖", "danger")
        } else {
            ("失败", "danger")
        };
        dm.insert("outputStatusText".into(), json!(badge_label));
        dm.insert("outputStatusTone".into(), json!(tone));
        dm.insert("outputText".into(), json!(outcome.combined_output()));
    } else {
        let fix_cmd = blocking_dep
            .and_then(|d| d.install_hint.clone())
            .unwrap_or_default();
        dm.insert("hasDiagnostic".into(), json!(false));
        dm.insert("diagnosticTitle".into(), json!(""));
        dm.insert("diagnosticReason".into(), json!(""));
        dm.insert("fixCommand".into(), json!(fix_cmd));
        dm.insert("hasFixCommand".into(), json!(!fix_cmd.is_empty()));
        dm.insert("suggestSettings".into(), json!(any_missing));
        dm.insert("suggestRebuild".into(), json!(false));
        dm.insert("suggestInstallDeps".into(), json!(false));
        dm.insert("suggestTerminal".into(), json!(false));
        let live_job_view = active_job.and_then(|job| {
            read_managed_logs(&job.job_id).map(|logs| {
                let status_line = if logs.running {
                    format!("运行中 (PID {})", job.pid)
                } else {
                    format!("已退出（退出码 {}）", logs.exit_code.unwrap_or(0))
                };
                let body = if logs.text.trim().is_empty() {
                    format!("目录：{}\n状态：{status_line}\n\n（应用正在后台运行，暂无新控制台输出；点击右上角「刷新日志」可拉取最新输出。）", job.cwd)
                } else {
                    format!("目录：{}\n状态：{status_line}\n\n── 实时输出 ────────────────────────\n{}", job.cwd, logs.text.trim_end())
                };
                (logs.running, logs.exit_code, body)
            })
        });

        let (badge_label, badge_tone, output_body) = if let Some((running, exit_code, body)) = live_job_view {
            if running {
                ("运行中", "success", body)
            } else if exit_code.unwrap_or(0) == 0 {
                ("已退出", "neutral", body)
            } else {
                ("已退出", "warning", body)
            }
        } else {
            (
                managed_sel
                    .last_status
                    .as_deref()
                    .map(status_badge_label)
                    .unwrap_or("就绪"),
                managed_sel
                    .last_status
                    .as_deref()
                    .map(status_to_tone)
                    .unwrap_or("neutral"),
                managed_sel.last_output.clone().unwrap_or_else(|| {
                    format!(
                        "项目：{} ({})\n执行目录：{}\n\n点击中栏「直接启动」或「重新编译并启动」开始运行；支持同时运行多个不同项目并随时一键中断。",
                        profile_sel.name, profile_sel.framework_label, target_work_dir
                    )
                }),
            )
        };
        dm.insert("outputStatusText".into(), json!(badge_label));
        dm.insert("outputStatusTone".into(), json!(badge_tone));
        dm.insert("outputText".into(), json!(output_body));
    }

    dm
}

pub fn build_workspace_tree() -> PluginUiNode {
    // ── Left Pane: Managed Dev Projects ──────────────────────────────────────
    let left_header = ui::pane_header(vec![ui::grid(
        Some("*,Auto"),
        None,
        vec![
            ui::text("")
                .col(0)
                .prop("fontSize", json!(13))
                .prop("bold", json!(true))
                .bind("text", PluginUiBinding::path("projectCountText")),
            ui::row(
                2.0,
                vec![
                    ui::icon_button("close", "停止全部运行中的项目", "stop_all_projects")
                        .visible(PluginUiBinding::path("hasAnyRunning")),
                    ui::icon_button("refresh", "刷新项目与依赖状态", "refresh"),
                    ui::icon_button("plus", "扫描并添加本地开发项目", "open_scan_dialog"),
                ],
            )
            .col(1),
        ],
    )])
    .prop("border", json!(false))
    .padding("12,10,8,6");

    let left_search = ui::column(
        0.0,
        vec![ui::search_input("搜索项目名称、语言或路径…", "projectSearch")
            .id("project_search")
            .debounce_ms(180)
            .on("change", "filter_projects")],
    )
    .padding("10,2,10,6");

    let left_filter = ui::column(
        0.0,
        vec![ui::segmented_stretch(
            vec![
                ui_option("all", "全部"),
                ui_option("dotnet", ".NET"),
                ui_option("frontend", "前端"),
                ui_option("systems", "系统"),
                ui_option("other", "其他"),
            ],
            "ecosystemFilter",
        )
        .id("ecosystem_filter")
        .on("change", "filter_projects")],
    )
    .padding("10,0,10,6");

    let project_list = ui::list(
        "projectItems",
        "selectedProjectRoot",
        "尚未添加开发项目\n点击右上角「+」扫描大文件夹或添加单个项目目录",
    )
    .id("project_list")
    .variant("repos")
    .on("select", "select_project")
    .context_menu(vec![
        ctx_action("project_ctx_direct", "直接启动"),
        ctx_action("project_ctx_rebuild", "重新编译并启动"),
        ctx_action("project_ctx_stop", "停止运行"),
        ctx_action("open_project_folder", "在文件中打开"),
        ctx_action("open_project_terminal", "在终端中打开"),
        ctx_action("project_pin", "置顶 / 取消置顶"),
        ctx_action("project_remove", "从列表移除"),
    ]);

    let left_pane = ui::pane(vec![ui::grid(
        None,
        Some("Auto,Auto,Auto,*"),
        vec![
            left_header.row(0),
            left_search.row(1),
            left_filter.row(2),
            project_list.row(3),
        ],
    )]);

    // ── Middle Pane: Active Project Actions, Targets & Dependency Health ────
    let project_header = ui::pane_header(vec![ui::column(
        8.0,
        vec![
            ui::grid(
                Some("*,Auto,Auto"),
                None,
                vec![
                    ui::text_variant("", "title")
                        .col(0)
                        .bind("text", PluginUiBinding::path("selectedProjectName")),
                    ui::badge_chip("", Some("code"))
                        .col(1)
                        .bind("text", PluginUiBinding::path("selectedFramework")),
                    ui::button("切换栈", "ghost", "open_switch_ecosystem")
                        .col(2)
                        .tooltip("当前目录包含多种语言栈，点击切换")
                        .visible(PluginUiBinding::path("hasMultipleEcosystems")),
                ],
            )
            .col_spacing(6.0),
            ui::grid(
                Some("*,Auto"),
                None,
                vec![
                    ui::row(
                        6.0,
                        vec![
                            ui::button("直接启动", "primary", "run_direct")
                                .tooltip("后台直接启动目标项目，不阻塞界面，支持多项目并行")
                                .visible(PluginUiBinding::path("isSelectedRunning").not()),
                            ui::button("中断 / 停止", "primary", "stop_project")
                                .tooltip("终止当前正在后台运行的项目进程")
                                .visible(PluginUiBinding::path("isSelectedRunning")),
                            ui::button("重新编译并启动", "secondary", "run_rebuild")
                                .bind("label", PluginUiBinding::path("rebuildButtonLabel"))
                                .tooltip("先重新构建/编译，确认无错后再后台启动"),
                        ],
                    )
                    .col(0),
                    ui::row(
                        2.0,
                        vec![
                            ui::icon_button("refresh", "重新检测依赖", "check_deps"),
                            ui::icon_button("folder", "打开执行目录", "open_project_folder"),
                            ui::icon_button("terminal", "在执行目录打开终端", "open_project_terminal"),
                        ],
                    )
                    .col(1),
                ],
            ),
            ui::row(
                6.0,
                vec![
                    ui::button("仅构建", "ghost", "run_build"),
                    ui::button("安装/还原依赖", "ghost", "run_install_deps"),
                    ui::button("运行测试", "ghost", "run_test"),
                    ui::button("路径设置", "ghost", "open_settings"),
                ],
            ),
        ],
    )])
    .padding("12,10,12,8");

    let child_projects_banner = ui::banner("warning", "检测到父级项目目录", "")
        .margin("10,8,10,0")
        .bind("message", PluginUiBinding::path("childProjectsMessage"))
        .visible(PluginUiBinding::path("hasChildProjectsBanner"))
        .children(vec![ui::button(
            "扫描并导入内部子项目",
            "primary",
            "scan_selected_folder",
        )]);

    let missing_banner = ui::banner("danger", "", "")
        .margin("10,8,10,0")
        .bind("title", PluginUiBinding::path("missingDepTitle"))
        .bind("message", PluginUiBinding::path("missingDepMessage"))
        .visible(PluginUiBinding::path("hasMissingDeps"))
        .children(vec![
            ui::button("复制安装命令", "secondary", "copy_fix_command")
                .visible(PluginUiBinding::path("hasFixCommand")),
            ui::button("配置工具路径", "secondary", "open_settings"),
        ]);

    let middle_body = ui::scroll(vec![ui::column(
        10.0,
        vec![
            ui::card(
                "10",
                vec![ui::column(
                    6.0,
                    vec![
                        ui::text_variant("启动目标 / 脚本", "caption"),
                        ui::list("targetItems", "selectedTarget", "暂无可用启动目标")
                            .id("target_list")
                            .variant("files")
                            .max_height(155.0)
                            .on("select", "select_target"),
                    ],
                )],
            ),
            ui::card(
                "10",
                vec![ui::column(
                    8.0,
                    vec![
                        ui::text_variant("构建与运行参数", "caption"),
                        ui::grid(
                            Some("Auto,*"),
                            None,
                            vec![
                                ui::text_variant("构建模式", "caption")
                                    .col(0)
                                    .align_v("center"),
                                ui::segmented_stretch(
                                    vec![
                                        ui_option("Debug", "Debug"),
                                        ui_option("Release", "Release"),
                                    ],
                                    "buildConfig",
                                )
                                .id("build_config")
                                .col(1)
                                .on("change", "config_changed"),
                            ],
                        )
                        .col_spacing(8.0),
                        ui::text_input(
                            "附加运行参数（如 --urls http://localhost:5000）",
                            "extraArgs",
                        )
                        .id("extra_args")
                        .debounce_ms(300)
                        .on("change", "config_changed"),
                        ui::grid(
                            Some("*,90"),
                            None,
                            vec![
                                ui::toggle("重编译前彻底清理", "cleanBeforeBuild")
                                    .id("clean_toggle")
                                    .col(0)
                                    .on("change", "config_changed"),
                                ui::text_input("超时(秒)", "timeoutSecondsText")
                                    .id("timeout_input")
                                    .col(1)
                                    .tooltip("单次命令最长等待秒数（10–600）")
                                    .debounce_ms(300)
                                    .on("change", "config_changed"),
                            ],
                        )
                        .col_spacing(8.0),
                    ],
                )],
            ),
            ui::card(
                "10",
                vec![ui::column(
                    6.0,
                    vec![
                        ui::grid(
                            Some("*,Auto"),
                            None,
                            vec![
                                ui::text_variant("底层依赖体检", "caption").col(0),
                                ui::button("重新体检", "ghost", "check_deps").col(1),
                            ],
                        ),
                        ui::list("dependencyItems", "", "正在检测底层依赖…")
                            .id("dependency_list")
                            .variant("files")
                            .max_height(180.0),
                    ],
                )],
            ),
        ],
    )
    .padding("10,8,10,12")]);

    let active_middle = ui::grid(
        None,
        Some("Auto,Auto,*"),
        vec![
            project_header.row(0),
            ui::column(0.0, vec![child_projects_banner, missing_banner]).row(1),
            middle_body.row(2),
        ],
    )
    .visible(PluginUiBinding::path("hasSelectedProject"));

    let empty_middle = ui::empty_state(
        "code",
        "轻量启动本地开发项目",
        "支持 C#/.NET、前端、Rust、Go、Java、Python、Swift、Flutter、C/C++ 与 Docker。\n支持扫描大文件夹批量导入多个项目，自动识别执行目录与底层依赖。",
    )
    .children(vec![
        ui::button("扫描并添加项目", "primary", "open_scan_dialog").icon("plus"),
        ui::button("添加单个目录", "secondary", "add_project").icon("folder"),
    ])
    .visible(PluginUiBinding::path("hasSelectedProject").not());

    let middle_pane = ui::pane(vec![ui::overlay(vec![active_middle, empty_middle])]);

    // ── Right Pane: Compact Header (zero overlap), Dir+Command Bar & Output ──
    let right_header = ui::pane_header(vec![ui::grid(
        Some("Auto,*,Auto"),
        None,
        vec![
            ui::segmented(
                vec![ui_option("output", "运行输出"), ui_option("history", "历史")],
                "rightTab",
            )
            .id("right_tab")
            .col(0)
            .on("change", "switch_right_tab"),
            ui::spacer(8.0, 1.0).col(1),
            ui::row(
                4.0,
                vec![
                    ui::badge("", "neutral")
                        .bind("text", PluginUiBinding::path("outputStatusText"))
                        .bind("tone", PluginUiBinding::path("outputStatusTone")),
                    ui::button("刷新日志", "ghost", "refresh_logs")
                        .visible(PluginUiBinding::path("hasActiveJob")),
                    ui::button("复制日志", "ghost", "copy_output"),
                    ui::button("清空", "ghost", "clear_output"),
                ],
            )
            .col(2),
        ],
    )
    .col_spacing(8.0)])
    .padding("12,10,12,8");

    let cmd_bar = ui::card(
        "10",
        vec![ui::column(
            6.0,
            vec![
                ui::grid(
                    Some("*,Auto"),
                    None,
                    vec![
                        ui::text_variant("", "caption")
                            .col(0)
                            .align_v("center")
                            .bind("text", PluginUiBinding::path("targetWorkDirLabel")),
                        ui::row(
                            4.0,
                            vec![
                                ui::button("复制命令", "ghost", "copy_command"),
                                ui::button("终端启动", "secondary", "launch_in_terminal")
                                    .icon("terminal")
                                    .tooltip("复制命令并在执行目录打开终端，适合长驻服务与交互程序"),
                            ],
                        )
                        .col(1),
                    ],
                )
                .col_spacing(8.0),
                ui::text("")
                    .prop("monospace", json!(true))
                    .prop("fontSize", json!(12))
                    .prop("selectable", json!(true))
                    .bind("text", PluginUiBinding::path("commandPreview")),
            ],
        )],
    )
    .margin("10,8,10,0")
    .visible(PluginUiBinding::path("hasSelectedProject"));

    let diagnostic_banner = ui::banner("danger", "", "")
        .margin("10,8,10,0")
        .bind("title", PluginUiBinding::path("diagnosticTitle"))
        .bind("message", PluginUiBinding::path("diagnosticReason"))
        .visible(PluginUiBinding::path("hasDiagnostic"))
        .children(vec![
            ui::button("重新编译并启动", "primary", "run_rebuild")
                .visible(PluginUiBinding::path("suggestRebuild")),
            ui::button("安装依赖", "primary", "run_install_deps")
                .visible(PluginUiBinding::path("suggestInstallDeps")),
            ui::button("复制修复命令", "secondary", "copy_fix_command")
                .visible(PluginUiBinding::path("hasFixCommand")),
            ui::button("配置路径", "secondary", "open_settings")
                .visible(PluginUiBinding::path("suggestSettings")),
            ui::button("终端启动", "secondary", "launch_in_terminal")
                .visible(PluginUiBinding::path("suggestTerminal")),
        ]);

    let output_body = ui::scroll(vec![ui::card(
        "12",
        vec![ui::text("")
            .prop("monospace", json!(true))
            .prop("selectable", json!(true))
            .prop("wrap", json!(true))
            .bind("text", PluginUiBinding::path("outputText"))],
    )
    .padding("10,8,10,12")])
    .visible(PluginUiBinding::equals("rightTab", json!("output")));

    let history_body = ui::list("historyItems", "selectedHistoryId", "暂无运行历史记录")
        .id("history_list")
        .variant("history")
        .padding("8,6,8,8")
        .on("select", "select_history")
        .visible(PluginUiBinding::equals("rightTab", json!("history")));

    let right_pane = ui::pane(vec![ui::grid(
        None,
        Some("Auto,Auto,Auto,*"),
        vec![
            right_header.row(0),
            cmd_bar.row(1),
            diagnostic_banner.row(2),
            ui::overlay(vec![output_body, history_body]).row(3),
        ],
    )]);

    ui::workspace_split(
        &["250", "350", "*"],
        &[210.0, 300.0, 360.0],
        vec![left_pane, middle_pane, right_pane],
    )
}

fn ctx_action(id: &str, label: &str) -> PluginUiAction {
    PluginUiAction {
        id: id.into(),
        label: label.into(),
        style: "secondary".into(),
        enabled: true,
        payload: None,
    }
}

fn status_to_tone(status: &str) -> &'static str {
    match status {
        "running" | "ok" => "success",
        "timeout" => "warning",
        "missing" | "error" => "danger",
        _ => "neutral",
    }
}

fn status_badge_label(status: &str) -> &'static str {
    match status {
        "running" => "运行中",
        "ok" => "成功",
        "timeout" => "超时",
        "missing" => "缺依赖",
        "error" => "失败",
        _ => "记录",
    }
}

fn truncate_for_storage(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n\n…（输出过长，已截断保留前 {} KB）",
        &text[..end],
        max_bytes / 1024
    )
}
