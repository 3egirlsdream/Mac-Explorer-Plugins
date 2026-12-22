mod svn;

use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use svn::*;

export_plugin!(handle);

const REPOS_STORAGE_KEY: &str = "svn_managed_repos_v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManagedRepo {
    root: String,
    pinned: bool,
}

#[derive(Debug, Clone, Default)]
struct RepoSnapshot {
    root: String,
    name: String,
    pinned: bool,
    branch: String,
    revision: String,
    changes: Vec<SvnStatusItem>,
    error: Option<String>,
    svn_missing: bool,
}

impl RepoSnapshot {
    fn dirty_count(&self) -> usize {
        self.changes.len()
    }

    fn conflict_count(&self) -> usize {
        self.changes.iter().filter(|c| c.is_conflicted()).count()
    }
}

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "sidebar_badge" => {
            let _req: PluginSidebarBadgeRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let res = compute_sidebar_badge();
            serde_json::to_vec(&res).map_err(|e| e.to_string())
        }
        "decorate_directory" => {
            let req: PluginDecorateDirectoryRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let res = decorate_directory(&req);
            serde_json::to_vec(&res).map_err(|e| e.to_string())
        }
        "load_menu" => {
            let req: PluginDynamicMenuRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let res = load_dynamic_menu(&req);
            serde_json::to_vec(&res).map_err(|e| e.to_string())
        }
        "invoke_menu" => {
            let req: PluginMenuInvokeRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let res = invoke_dynamic_menu(&req);
            serde_json::to_vec(&res).map_err(|e| e.to_string())
        }
        "open_surface" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let surface = open_surface(&req)?;
            serde_json::to_vec(&surface).map_err(|e| e.to_string())
        }
        "surface_event" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let upd = handle_surface_event_safe(&req);
            serde_json::to_vec(&upd).map_err(|e| e.to_string())
        }
        "prepare" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let dummy = PluginSurfaceV2EventRequest {
                surface_version: A2UI_VERSION,
                invocation: inv,
                surface_id: "workspace".into(),
                action_id: "open_surface".into(),
                node_id: None,
                event_type: None,
                payload: None,
                data_model: None,
                form_values: None,
            };
            let surface = open_surface(&dummy)?;
            serde_json::to_vec(&PluginPreparation::with_surface_v2(surface))
                .map_err(|e| e.to_string())
        }
        _ => Err(format!("Unsupported action: {action}")),
    }
}

// ── Managed Repository Storage ───────────────────────────────────────────────

fn load_managed_repos() -> Vec<ManagedRepo> {
    let mut repos: Vec<ManagedRepo> = host::storage_get(REPOS_STORAGE_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    // Auto-merge any host-authorized directories that contain `.svn`
    if let Ok(auth_dirs) = host::list_authorized_directories() {
        let mut changed = false;
        for dir in auth_dirs {
            let norm = normalize_host_path(&dir);
            if repos.iter().any(|r| host_paths_equal(&r.root, &norm)) {
                continue;
            }
            if is_svn_working_copy(&norm) {
                repos.push(ManagedRepo {
                    root: norm,
                    pinned: false,
                });
                changed = true;
            }
        }
        if changed {
            save_managed_repos(&repos);
        }
    }
    repos
}

fn save_managed_repos(repos: &[ManagedRepo]) {
    if let Ok(json_str) = serde_json::to_string(repos) {
        let _ = host::storage_set(REPOS_STORAGE_KEY, &json_str);
    }
}

fn ensure_repo_tracked(root: &str) {
    let norm = normalize_host_path(root);
    if norm.is_empty() {
        return;
    }
    let mut repos = load_managed_repos();
    if !repos.iter().any(|r| host_paths_equal(&r.root, &norm)) {
        repos.push(ManagedRepo {
            root: norm,
            pinned: false,
        });
        save_managed_repos(&repos);
    }
}

fn is_svn_working_copy(dir: &str) -> bool {
    let svn_dir = join_host_path(dir, ".svn");
    host::fs_stat(&svn_dir)
        .map(|s| s.exists && s.is_directory)
        .unwrap_or(false)
}

fn inspect_repo(repo: &ManagedRepo) -> RepoSnapshot {
    let name = folder_name(&repo.root);
    let mut snap = RepoSnapshot {
        root: repo.root.clone(),
        name,
        pinned: repo.pinned,
        branch: "trunk".into(),
        revision: String::new(),
        changes: Vec::new(),
        error: None,
        svn_missing: false,
    };

    match fetch_info(&repo.root) {
        Ok(info) => {
            snap.branch = if !info.relative_url.is_empty() {
                info.relative_url
            } else if !info.url.is_empty() {
                info.url
            } else {
                "working copy".into()
            };
            snap.revision = if info.revision.is_empty() {
                String::new()
            } else {
                format!("r{}", info.revision)
            };
        }
        Err(err) => {
            snap.svn_missing = err.is_not_found();
            snap.error = Some(err.message().to_string());
            return snap;
        }
    }

    match fetch_status(&repo.root) {
        Ok(items) => snap.changes = items,
        Err(err) => {
            snap.svn_missing = err.is_not_found();
            snap.error = Some(err.message().to_string());
        }
    }
    snap
}

// ── Extension 1: Sidebar Badge ───────────────────────────────────────────────

fn compute_sidebar_badge() -> PluginSidebarBadgeResult {
    let repos = load_managed_repos();
    let mut dirty_repos = 0;
    for r in &repos {
        if let Ok(items) = fetch_status(&r.root) {
            if !items.is_empty() {
                dirty_repos += 1;
            }
        }
    }
    PluginSidebarBadgeResult {
        count: dirty_repos,
        tooltip: if dirty_repos > 0 {
            Some(format!("{dirty_repos} 个 SVN 工作副本有未提交变更"))
        } else {
            None
        },
    }
}

// ── Extension 2: File List Status Decorations ────────────────────────────────

fn decorate_directory(req: &PluginDecorateDirectoryRequest) -> PluginDecorateDirectoryResult {
    let items = match fetch_status(&req.marker_root) {
        Ok(list) => list,
        Err(_) => return PluginDecorateDirectoryResult::default(),
    };

    let rel_dir = req
        .relative_directory
        .clone()
        .unwrap_or_else(|| relative_to_root(&req.marker_root, &req.directory_path));
    let mut badges = BTreeMap::new();

    for entry_name in &req.entry_names {
        let entry_rel = if rel_dir.is_empty() || rel_dir == "." {
            entry_name.clone()
        } else {
            format!("{rel_dir}/{entry_name}")
        };

        // Direct match on file or directory
        if let Some(exact) = items.iter().find(|i| i.path == entry_rel) {
            let text = exact.badge_text();
            if !text.is_empty() {
                badges.insert(
                    entry_name.clone(),
                    PluginFileBadge {
                        text: text.into(),
                        color: exact.badge_color().into(),
                        tooltip: Some(format!("SVN: {}", exact.item_status)),
                        has_changes: true,
                    },
                );
                continue;
            }
        }

        // Subdirectory rollup: mark folder if any nested child has changes or conflicts
        let prefix = format!("{entry_rel}/");
        let mut has_child = false;
        let mut has_conflict = false;
        for st in &items {
            if st.path.starts_with(&prefix) {
                has_child = true;
                if st.is_conflicted() {
                    has_conflict = true;
                    break;
                }
            }
        }
        if has_child {
            badges.insert(
                entry_name.clone(),
                PluginFileBadge {
                    text: if has_conflict { "C".into() } else { "M".into() },
                    color: if has_conflict {
                        "#FF5722".into()
                    } else {
                        "#E2B714".into()
                    },
                    tooltip: Some(if has_conflict {
                        "SVN: 目录内存在冲突".into()
                    } else {
                        "SVN: 目录内存在未提交更改".into()
                    }),
                    has_changes: true,
                },
            );
        }
    }

    PluginDecorateDirectoryResult {
        repo_root: Some(req.marker_root.clone()),
        items: badges,
    }
}

// ── Extension 3: Dynamic Context Menus (Selection & Background) ──────────────

fn load_dynamic_menu(req: &PluginDynamicMenuRequest) -> PluginDynamicMenuResult {
    let Some(root) = req.marker_root.as_deref() else {
        return PluginDynamicMenuResult::default();
    };

    let status_items = fetch_status(root).unwrap_or_default();
    let targets = collect_relative_targets(root, &req.directory_path, &req.files);
    let matching: Vec<&SvnStatusItem> = status_items
        .iter()
        .filter(|st| {
            targets.iter().any(|t| {
                t == "." || st.path == *t || st.path.starts_with(&format!("{t}/"))
            })
        })
        .collect();

    let has_diff = matching.iter().any(|s| !s.is_unversioned());
    let has_unversioned = matching.iter().any(|s| s.is_unversioned());
    let has_revertable = matching.iter().any(|s| s.can_revert());
    let has_conflict = matching.iter().any(|s| s.is_conflicted());

    let single_rel = if targets.len() == 1 && targets[0] != "." {
        Some(targets[0].clone())
    } else {
        None
    };

    let mut ws_payload = BTreeMap::new();
    ws_payload.insert("repoRoot".into(), json!(root));
    if let Some(ref f) = single_rel {
        ws_payload.insert("filePath".into(), json!(f));
    }

    let mut items = vec![
        PluginDynamicMenuItem {
            id: "diff".into(),
            label: "查看差异 (Diff)".into(),
            icon: Some("diff".into()),
            enabled: has_diff,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem {
            id: "history".into(),
            label: "查看提交历史".into(),
            icon: Some("history".into()),
            enabled: true,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem::sep(),
        PluginDynamicMenuItem {
            id: "add".into(),
            label: "加入版本控制 (SVN Add)".into(),
            icon: Some("plus".into()),
            enabled: has_unversioned,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem {
            id: "revert".into(),
            label: "放弃更改 (SVN Revert)".into(),
            icon: Some("undo".into()),
            enabled: has_revertable,
            kind: "action".into(),
            confirm: Some(
                PluginConfirmModal::new(
                    "放弃 SVN 更改",
                    format!(
                        "确定要还原所选 {} 项的本地更改吗？此操作无法撤销。",
                        targets.len()
                    ),
                    "revert",
                )
                .labels("放弃更改", "取消")
                .destructive(true),
            ),
            ..Default::default()
        },
    ];

    if has_conflict {
        items.push(PluginDynamicMenuItem {
            id: "resolve".into(),
            label: "标记冲突已解决 (Accept Working)".into(),
            icon: Some("check".into()),
            enabled: true,
            kind: "action".into(),
            ..Default::default()
        });
    }

    items.extend([
        PluginDynamicMenuItem {
            id: "update".into(),
            label: "更新工作副本 (SVN Update)".into(),
            icon: Some("down".into()),
            enabled: true,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem {
            id: "cleanup".into(),
            label: "清理工作副本 (SVN Cleanup)".into(),
            icon: Some("refresh".into()),
            enabled: true,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem::sep(),
        PluginDynamicMenuItem {
            id: "open_root".into(),
            label: "打开工作副本根目录".into(),
            icon: Some("folder".into()),
            enabled: true,
            kind: "open_folder".into(),
            target_path: Some(root.to_string()),
            ..Default::default()
        },
        PluginDynamicMenuItem {
            id: "open_terminal".into(),
            label: "在终端中打开".into(),
            icon: Some("terminal".into()),
            enabled: true,
            kind: "open_terminal".into(),
            target_path: Some(root.to_string()),
            ..Default::default()
        },
        PluginDynamicMenuItem::sep(),
        PluginDynamicMenuItem {
            id: "open_workspace".into(),
            label: "在 SVN 工作区中打开".into(),
            icon: Some("svn".into()),
            enabled: true,
            kind: "open_surface_tab".into(),
            surface_id: Some("workspace".into()),
            payload: Some(ws_payload),
            ..Default::default()
        },
    ]);

    PluginDynamicMenuResult { items }
}

fn invoke_dynamic_menu(req: &PluginMenuInvokeRequest) -> PluginMenuInvokeResult {
    let Some(root) = req.marker_root.as_deref() else {
        return PluginMenuInvokeResult {
            ok: false,
            message: Some("当前目录不在 SVN 工作副本内。".into()),
            ..Default::default()
        };
    };
    ensure_repo_tracked(root);
    let targets = collect_relative_targets(root, &req.directory_path, &req.files);
    let target_refs: Vec<&str> = targets.iter().map(|s| s.as_str()).collect();

    match req.item_id.as_str() {
        "diff" => {
            let single = if targets.len() == 1 && targets[0] != "." {
                Some(targets[0].as_str())
            } else {
                None
            };
            match fetch_diff(root, single) {
                Ok(diff_text) => PluginMenuInvokeResult {
                    ok: true,
                    open_surface_v2: Some(build_diff_dialog(root, single, &diff_text)),
                    ..Default::default()
                },
                Err(e) => PluginMenuInvokeResult {
                    ok: false,
                    message: Some(e.message().to_string()),
                    ..Default::default()
                },
            }
        }
        "history" => {
            let single = if targets.len() == 1 && targets[0] != "." {
                Some(targets[0].as_str())
            } else {
                None
            };
            match fetch_log(root, single, 40) {
                Ok(entries) => PluginMenuInvokeResult {
                    ok: true,
                    open_surface_v2: Some(build_history_dialog(root, single, &entries)),
                    ..Default::default()
                },
                Err(e) => PluginMenuInvokeResult {
                    ok: false,
                    message: Some(e.message().to_string()),
                    ..Default::default()
                },
            }
        }
        "add" => match svn_add(root, &target_refs) {
            Ok(_) => PluginMenuInvokeResult {
                ok: true,
                message: Some("已加入 SVN 版本控制".into()),
                refresh_directory: true,
                invalidate_decorations_root: Some(root.into()),
                notify_surface_ids: Some(vec!["workspace".into()]),
                ..Default::default()
            },
            Err(e) => PluginMenuInvokeResult {
                ok: false,
                message: Some(e.message().to_string()),
                ..Default::default()
            },
        },
        "revert" => match svn_revert(root, &target_refs) {
            Ok(_) => PluginMenuInvokeResult {
                ok: true,
                message: Some("已还原本地更改".into()),
                refresh_directory: true,
                invalidate_decorations_root: Some(root.into()),
                notify_surface_ids: Some(vec!["workspace".into()]),
                ..Default::default()
            },
            Err(e) => PluginMenuInvokeResult {
                ok: false,
                message: Some(e.message().to_string()),
                ..Default::default()
            },
        },
        "resolve" => match svn_resolve_working(root, &target_refs) {
            Ok(_) => PluginMenuInvokeResult {
                ok: true,
                message: Some("已将冲突标记为使用本地版本解决".into()),
                refresh_directory: true,
                invalidate_decorations_root: Some(root.into()),
                notify_surface_ids: Some(vec!["workspace".into()]),
                ..Default::default()
            },
            Err(e) => PluginMenuInvokeResult {
                ok: false,
                message: Some(e.message().to_string()),
                ..Default::default()
            },
        },
        "update" => match svn_update(root) {
            Ok(out) => PluginMenuInvokeResult {
                ok: true,
                message: Some(first_summary_line(&out, "SVN Update 完成")),
                refresh_directory: true,
                invalidate_decorations_root: Some(root.into()),
                notify_surface_ids: Some(vec!["workspace".into()]),
                ..Default::default()
            },
            Err(e) => PluginMenuInvokeResult {
                ok: false,
                message: Some(e.message().to_string()),
                ..Default::default()
            },
        },
        "cleanup" => match svn_cleanup(root) {
            Ok(_) => PluginMenuInvokeResult {
                ok: true,
                message: Some("SVN Cleanup 完成".into()),
                refresh_directory: true,
                invalidate_decorations_root: Some(root.into()),
                notify_surface_ids: Some(vec!["workspace".into()]),
                ..Default::default()
            },
            Err(e) => PluginMenuInvokeResult {
                ok: false,
                message: Some(e.message().to_string()),
                ..Default::default()
            },
        },
        _ => PluginMenuInvokeResult::default(),
    }
}

// ── Extension 4: Three-Pane SVN Workspace & Diff/History Surfaces ────────────

fn open_surface(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Schema, String> {
    let target_root = req.payload_str("repoRoot").map(|s| s.to_string());
    let target_file = req.payload_str("filePath").map(|s| s.to_string());
    if let Some(ref root) = target_root {
        ensure_repo_tracked(root);
    }

    let dm = build_workspace_data(
        target_root.as_deref(),
        target_file.as_deref(),
        "all",
        "",
        "changes",
        None,
        "",
        false,
        None,
        40,
    );

    let subtitle = dm
        .get("selectedRepoName")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    let mut surface = PluginSurfaceV2Schema::new("workspace", "SVN 工作区")
        .icon("svn")
        .presentation("tab")
        .size(1180, 760)
        .min_size(720, 480)
        .resizable(true)
        .hide_header(true)
        .footer_keys(Some("footerLeft"), Some("footerRight"), Some("footerTone"))
        .data_map(dm)
        .send_data_keys(&[
            "repoFilter", "repoSearch", "middleTab", "selectedRepoRoot",
            "selectedRepoBranch", "selectedChangePath", "selectedRevision",
            "diffMode", "historySearch", "historyFileFilter", "historyLimit",
            "checkedPaths", "commitMessage", "scanRoot", "scanChecked",
            "scanItems", "historyRepoRoot", "historyTarget", "isBusy",
        ])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("middleTab", json!("changes"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("middleTab", json!("history"))]),
            PluginSurfaceShortcut::action("r", "refresh"),
        ])
        .root(build_workspace_tree());
    if let Some(sub) = subtitle {
        surface = surface.subtitle(sub);
    }
    Ok(surface)
}

fn build_workspace_tree() -> PluginUiV2Node {
    // ── Left Pane: Managed SVN Working Copies (matches GitWorkspaceView left pane) ──
    let left_header = ui_v2::pane_header(vec![ui_v2::grid(
        Some("*,Auto"),
        None,
        vec![
            ui_v2::text("")
                .col(0)
                .font_size(13.0)
                .font_weight("semibold")
                .bind("text", PluginUiV2Binding::path("repoCountText")),
            ui_v2::row(
                2.0,
                vec![
                    ui_v2::icon_button("refresh", "刷新全部工作副本", "refresh"),
                    ui_v2::icon_button("down", "全部更新 (SVN Update)", "update_all")
                        .enabled(PluginUiV2Binding::path("isBusy").not())
                        .local_on(
                            "click",
                            vec![
                                PluginLocalAction::set("isBusy", json!(true)),
                                PluginLocalAction::set("activeAction", json!("update_all")),
                            ],
                        ),
                    ui_v2::icon_button("plus", "扫描并添加 SVN 工作副本", "open_scan_dialog"),
                ],
            )
            .col(1),
        ],
    )])
    .prop("border", json!(false))
    .padding("12,10,8,6");

    let left_search = ui_v2::column(
        0.0,
        vec![ui_v2::search_input("搜索工作副本或分支…", "repoSearch")
            .id("repo_search")
            .on("change", "filter_repos")],
    )
    .padding("10,2,10,8");

    let left_filter = ui_v2::column(
        0.0,
        vec![ui_v2::segmented_stretch(
            vec![
                ui_option("all", "全部"),
                ui_option("dirty", "有变更"),
                ui_option("conflict", "冲突"),
            ],
            "repoFilter",
        )
        .id("repo_filter")
        .on("change", "filter_repos")],
    )
    .padding("10,0,10,6");

    let repo_list = ui_v2::list(
        "repoItems",
        "selectedRepoRoot",
        "尚未添加工作副本\n点击右上角「+」添加或扫描目录",
    )
    .id("repo_list")
    .variant("repos")
    .on("select", "select_repo")
    .context_menu(vec![
        ctx_action("repo_update", "更新 (SVN Update)"),
        ctx_action("repo_cleanup", "清理 (SVN Cleanup)"),
        ctx_action("repo_open_folder", "在文件中打开"),
        ctx_action("repo_open_terminal", "在终端中打开"),
        ctx_action("repo_pin", "置顶 / 取消置顶"),
        ctx_action("repo_remove", "从列表移除"),
    ]);

    let left_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,Auto,Auto,*"),
        vec![
            left_header.row(0),
            left_search.row(1),
            left_filter.row(2),
            repo_list.row(3),
        ],
    )]);

    // ── Middle Pane: Active Repo Header + Changes / History Tabs OR Clean Empty State ──
    let repo_header = ui_v2::pane_header(vec![ui_v2::column(
        8.0,
        vec![
            ui_v2::grid(
                Some("*,Auto,Auto"),
                None,
                vec![
                    ui_v2::text_variant("", "title")
                        .col(0)
                        .bind("text", PluginUiV2Binding::path("selectedRepoName")),
                    ui_v2::badge_chip("", Some("git"))
                        .col(1)
                        .bind("text", PluginUiV2Binding::path("selectedRepoBranch")),
                    ui_v2::badge_chip("", None)
                        .col(2)
                        .visible(PluginUiV2Binding::not_empty("selectedRepoRevision"))
                        .bind("text", PluginUiV2Binding::path("selectedRepoRevision")),
                ],
            )
            .col_spacing(6.0),
            ui_v2::grid(
                Some("*,Auto"),
                None,
                vec![
                    ui_v2::row(
                        4.0,
                        vec![
                            ui_v2::button("更新", "ghost", "update_repo")
                                .icon("down")
                                .tooltip("更新工作副本 (SVN Update)")
                                .bind(
                                    "label",
                                    PluginUiV2Binding::expr("activeAction == 'update' ? '更新中…' : '更新'"),
                                )
                                .enabled(PluginUiV2Binding::path("isBusy").not())
                                .local_on(
                                    "click",
                                    vec![
                                        PluginLocalAction::set("isBusy", json!(true)),
                                        PluginLocalAction::set("activeAction", json!("update")),
                                    ],
                                ),
                            ui_v2::button("清理", "ghost", "cleanup_repo")
                                .icon("refresh")
                                .tooltip("清理工作副本锁定 (SVN Cleanup)")
                                .bind(
                                    "label",
                                    PluginUiV2Binding::expr("activeAction == 'cleanup' ? '清理中…' : '清理'"),
                                )
                                .enabled(PluginUiV2Binding::path("isBusy").not())
                                .local_on(
                                    "click",
                                    vec![
                                        PluginLocalAction::set("isBusy", json!(true)),
                                        PluginLocalAction::set("activeAction", json!("cleanup")),
                                    ],
                                ),
                        ],
                    )
                    .col(0),
                    ui_v2::row(
                        2.0,
                        vec![
                            ui_v2::icon_button("refresh", "刷新当前工作副本", "refresh"),
                            ui_v2::icon_button("folder", "在文件中打开", "open_repo_folder"),
                            ui_v2::icon_button("terminal", "在终端中打开", "open_repo_terminal"),
                        ],
                    )
                    .col(1),
                ],
            ),
        ],
    )])
    .padding("12,10,12,8");

    let svn_missing_banner = ui_v2::banner(
        "warning",
        "未检测到 svn 命令行工具",
        "请安装 Subversion（macOS 可执行 `brew install svn`，Windows 可安装 TortoiseSVN / SlikSvn），或点击下方按钮指定 svn 路径。",
    )
    .bind("message", PluginUiV2Binding::path("svnMissingMessage"))
    .margin("10,8,10,0")
    .visible(PluginUiV2Binding::path("svnMissing"))
    .children(vec![ui_v2::button(
        "配置 svn 路径",
        "secondary",
        "open_svn_settings",
    )]);

    let conflict_banner = ui_v2::banner("danger", "工作副本存在冲突", "")
        .margin("10,8,10,0")
        .bind("message", PluginUiV2Binding::path("conflictMessage"))
        .visible(PluginUiV2Binding::path("hasConflicts"))
        .children(vec![
            ui_v2::button("打开终端处理", "secondary", "open_repo_terminal"),
            ui_v2::button("刷新状态", "secondary", "refresh"),
        ]);

    let error_banner = ui_v2::banner("danger", "SVN 操作提示", "")
        .margin("10,8,10,0")
        .bind("message", PluginUiV2Binding::path("repoError"))
        .visible(PluginUiV2Binding::path("hasRepoError"));

    // Changes Tab Body (preserves uncommitted 1.0.2 compact spacing!)
    let changes_body = ui_v2::grid(
        None,
        Some("Auto,*,Auto"),
        vec![
            ui_v2::grid(
                Some("*,Auto"),
                None,
                vec![
                    ui_v2::text_variant("", "caption")
                        .col(0)
                        .bind("text", PluginUiV2Binding::path("changesSummary")),
                    ui_v2::button("全选/反选", "ghost", "toggle_all_checks").col(1),
                ],
            )
            .row(0)
            .padding("10,0,6,0"),
            ui_v2::list(
                "changeItems",
                "selectedChangePath",
                "工作副本很干净，没有未提交的更改",
            )
            .id("changes_list")
            .row(1)
            .variant("files")
            .prop("spacing", json!(1))
            .prop("padding", json!("6,0"))
            .checkable(true)
            .collapsible_groups(true)
            .on("select", "select_change")
            .on("check", "toggle_check_change")
            .on("item_action", "change_item_action")
            .context_menu(vec![
                ctx_action("ctx_add", "加入版本控制 (Add)"),
                ctx_action("ctx_revert", "放弃更改 (Revert)"),
                ctx_action("ctx_resolve", "标记冲突已解决"),
                ctx_action("ctx_file_history", "查看文件历史"),
                ctx_action("ctx_copy_path", "复制相对路径"),
            ]),
            ui_v2::pane_footer(vec![ui_v2::column(
                8.0,
                vec![
                    ui_v2::commit_input(
                        match current_host_platform().as_deref() {
                            Some("windows") => "输入提交说明…（Ctrl+Enter 提交）",
                            _ => "输入提交说明…（⌘+Enter 提交）",
                        },
                        62.0,
                        "commitMessage",
                    )
                        .id("commit_msg")
                        .on("submit", "commit"),
                    ui_v2::grid(
                        Some("*,Auto"),
                        None,
                        vec![
                            ui_v2::text_variant("", "caption")
                                .col(0)
                                .bind("text", PluginUiV2Binding::path("checkedSummary")),
                            ui_v2::button("提交 (Commit)", "primary", "commit")
                                .col(1)
                                .icon("up")
                                .bind(
                                    "label",
                                    PluginUiV2Binding::expr("activeAction == 'commit' ? '提交中…' : '提交 (Commit)'"),
                                )
                                .enabled(PluginUiV2Binding::path("isBusy").not())
                                .local_on(
                                    "click",
                                    vec![
                                        PluginLocalAction::set("isBusy", json!(true)),
                                        PluginLocalAction::set("activeAction", json!("commit")),
                                    ],
                                ),
                        ],
                    )
                    .col_spacing(8.0),
                ],
            )])
            .row(2),
        ],
    )
    .tab("changes", "变更");

    // History Tab Body with collapsible expander + sortable table for commit files
    let commit_files_table = ui_v2::table(
        "commitFileItems",
        "selectedCommitFile",
        vec![
            table_column("badge", "状态", "52", true, "center"),
            table_column("title", "文件", "160", true, "left"),
            table_column("detail", "目录", "*", true, "left"),
        ],
    )
    .id("commit_files_table")
    .max_height(150.0)
    .on("select", "select_commit_file");

    let history_body = ui_v2::grid(
        None,
        Some("Auto,Auto,*,Auto"),
        vec![
            ui_v2::row(
                6.0,
                vec![
                    ui_v2::badge("", "accent").bind("text", PluginUiV2Binding::path("historyScopeText")),
                    ui_v2::icon_button("close", "清除单文件筛选", "clear_file_history"),
                ],
            )
            .row(0)
            .padding("10,4,10,0")
            .visible(PluginUiV2Binding::path("hasFileHistoryFilter")),
            ui_v2::column(
                0.0,
                vec![ui_v2::search_input("搜索提交说明、作者或版本号…", "historySearch")
                    .id("history_search")
                    .on("change", "search_history")],
            )
            .row(1)
            .padding("10,4,10,4"),
            ui_v2::list("historyItems", "selectedRevision", "暂无提交记录")
                .id("history_list")
                .row(2)
                .variant("history")
                .on("select", "select_commit")
                .on("load_more", "load_more_history"),
            ui_v2::pane_footer(vec![ui_v2::expander(
                "本次提交变更的文件",
                true,
                vec![commit_files_table],
            )])
            .row(3)
            .padding("6,6,6,4")
            .visible(PluginUiV2Binding::path("hasCommitFiles")),
        ],
    )
    .tab("history", "历史");

    let middle_tabs = ui_v2::tabs("middleTab", vec![changes_body, history_body])
        .id("middle_tabs")
        .local_on("change", vec![PluginLocalAction::set_from("middleTab", "$value")])
        .on("change", "switch_tab");

    let active_repo_view = ui_v2::grid(
        None,
        Some("Auto,Auto,*"),
        vec![
            repo_header.row(0),
            ui_v2::column(0.0, vec![svn_missing_banner.clone(), conflict_banner, error_banner])
                .row(1),
            middle_tabs.row(2),
        ],
    )
    .visible(PluginUiV2Binding::path("hasSelectedRepo"));

    let middle_empty = ui_v2::grid(
        None,
        Some("Auto,*"),
        vec![
            svn_missing_banner.row(0),
            ui_v2::empty_state(
                "svn",
                "选择或添加 SVN 工作副本",
                "支持同时管理多个本地 SVN 工作副本，实时查看变更状态、双栏 Diff 差异与提交历史。",
            )
            .row(1)
            .children(vec![
                ui_v2::button("扫描并添加工作副本", "primary", "open_scan_dialog").icon("plus"),
                ui_v2::button("手动选择单个目录", "secondary", "add_repo").icon("folder"),
            ]),
        ],
    )
    .visible(PluginUiV2Binding::path("hasSelectedRepo").not());

    let middle_pane = ui_v2::pane(vec![ui_v2::overlay(vec![active_repo_view, middle_empty])]);

    // ── Right Pane: Built-in Dual-Pane / Unified Diff Preview (matches Git diff pane) ──
    let diff_header = ui_v2::pane_header(vec![ui_v2::grid(
        Some("Auto,*,Auto"),
        None,
        vec![
            ui_v2::badge("", "neutral")
                .col(0)
                .variant("status")
                .visible(PluginUiV2Binding::path("hasDiffBadge"))
                .bind("text", PluginUiV2Binding::path("diffBadge"))
                .bind("tone", PluginUiV2Binding::path("diffBadgeTone")),
            ui_v2::text_variant("差异预览", "mono")
                .col(1)
                .bind("text", PluginUiV2Binding::path("diffTitle")),
            ui_v2::segmented(
                vec![ui_option("split", "双栏"), ui_option("unified", "统一")],
                "diffMode",
            )
            .col(2),
        ],
    )
    .col_spacing(8.0)])
    .padding("12,7")
    .min_height(44.0);

    let diff_viewer = ui_v2::diff_viewer(
        "diffText",
        PluginUiV2Binding::equals("diffMode", json!("unified")),
        "在中间列表选择一个变更文件或历史提交以查看差异",
    )
    .id("svn_diff_view");

    let right_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,*"),
        vec![diff_header.row(0), diff_viewer.row(1)],
    )]);

    ui_v2::workspace_split(
        &["244", "324", "*"],
        &[190.0, 260.0, 280.0],
        vec![left_pane, middle_pane, right_pane],
    )
}

fn build_diff_dialog(root: &str, target: Option<&str>, diff_text: &str) -> PluginSurfaceV2Schema {
    let mut dm = BTreeMap::new();
    dm.insert("diffText".into(), json!(diff_text));
    dm.insert("diffMode".into(), json!("split"));

    let label = target.unwrap_or(root);
    PluginSurfaceV2Schema::new("svn-diff", "SVN 差异对比")
        .subtitle(label)
        .icon("diff")
        .presentation("dialog")
        .size(960, 660)
        .resizable(true)
        .data_map(dm)
        .root(ui_v2::pane(vec![ui_v2::grid(
            None,
            Some("Auto,*"),
            vec![
                ui_v2::pane_header(vec![ui_v2::grid(
                    Some("*,Auto"),
                    None,
                    vec![
                        ui_v2::text_variant(label, "mono").col(0),
                        ui_v2::segmented(
                            vec![ui_option("split", "双栏"), ui_option("unified", "统一")],
                            "diffMode",
                        )
                        .col(1),
                    ],
                )])
                .row(0)
                .padding("12,7"),
                ui_v2::diff_viewer(
                    "diffText",
                    PluginUiV2Binding::equals("diffMode", json!("unified")),
                    "没有可显示的文本差异（可能是新增文件或二进制文件）。",
                )
                .row(1),
            ],
        )]))
}

fn build_history_dialog(
    root: &str,
    target: Option<&str>,
    entries: &[SvnLogEntry],
) -> PluginSurfaceV2Schema {
    let mut dm = BTreeMap::new();
    dm.insert("historyRepoRoot".into(), json!(root));
    dm.insert("historyTarget".into(), json!(target.unwrap_or("")));
    dm.insert("historyItems".into(), json!(format_history_items(entries)));
    dm.insert("diffMode".into(), json!("split"));
    let first_rev = entries.first().map(|e| e.revision.clone()).unwrap_or_default();
    let initial_diff = if !first_rev.is_empty() {
        fetch_revision_diff(root, &first_rev, target).unwrap_or_default()
    } else {
        String::new()
    };
    dm.insert("selectedRevision".into(), json!(first_rev));
    dm.insert("diffText".into(), json!(initial_diff));

    PluginSurfaceV2Schema::new("svn-history", "SVN 提交历史")
        .subtitle(target.unwrap_or(root))
        .icon("history")
        .presentation("dialog")
        .size(1020, 680)
        .resizable(true)
        .data_map(dm)
        .root(ui_v2::workspace_split(
            &["320", "*"],
            &[240.0, 320.0],
            vec![
                ui_v2::pane(vec![ui_v2::list("historyItems", "selectedRevision", "暂无提交记录")
                    .id("dlg_history_list")
                    .variant("history")
                    .on("select", "dialog_select_commit")]),
                ui_v2::pane(vec![ui_v2::grid(
                    None,
                    Some("Auto,*"),
                    vec![
                        ui_v2::pane_header(vec![ui_v2::row(
                            0.0,
                            vec![ui_v2::segmented(
                                vec![ui_option("split", "双栏"), ui_option("unified", "统一")],
                                "diffMode",
                            )],
                        )
                        .align_h("right")])
                        .row(0)
                        .padding("12,7"),
                        ui_v2::diff_viewer(
                            "diffText",
                            PluginUiV2Binding::equals("diffMode", json!("unified")),
                            "选择一个提交查看差异",
                        )
                        .row(1),
                    ],
                )]),
            ],
        ))
}

fn build_scan_repos_dialog() -> PluginSurfaceV2Schema {
    let mut dm = BTreeMap::new();
    dm.insert("scanRoot".into(), json!(""));
    dm.insert("scanItems".into(), json!([]));
    dm.insert("scanChecked".into(), json!([]));
    dm.insert("scanSelected".into(), json!(""));
    dm.insert("scanSummary".into(), json!("请选择要扫描的文件夹，自动发现本地 SVN 工作副本："));
    dm.insert("toggleScanAllText".into(), json!("全选"));
    dm.insert("hasScanCandidates".into(), json!(false));
    dm.insert("hasScanSelection".into(), json!(false));
    dm.insert("addScanButtonText".into(), json!("添加选中工作副本 (0)"));

    let top_row = ui_v2::pane_header(vec![ui_v2::grid(
        Some("Auto,*,Auto,Auto"),
        None,
        vec![
            ui_v2::text("扫描文件夹").col(0),
            ui_v2::text_input("点击右侧「选择…」指定目录", "scanRoot")
                .id("scan_root_input")
                .col(1),
            ui_v2::button("选择…", "secondary", "pick_scan_dir").col(2),
            ui_v2::button("重新扫描", "secondary", "rescan_dir")
                .col(3)
                .enabled(PluginUiV2Binding::not_empty("scanRoot")),
        ],
    )
    .col_spacing(8.0)])
    .prop("border", json!(false))
    .padding("16,12,16,8");

    let summary_row = ui_v2::grid(
        Some("*,Auto"),
        None,
        vec![
            ui_v2::text_variant("", "muted")
                .col(0)
                .bind("text", PluginUiV2Binding::path("scanSummary")),
            ui_v2::button("取消全选", "ghost", "toggle_scan_all")
                .col(1)
                .visible(PluginUiV2Binding::path("hasScanCandidates"))
                .bind("label", PluginUiV2Binding::path("toggleScanAllText")),
        ],
    )
    .padding("16,4,16,6");

    let list_box = ui_v2::column(
        0.0,
        vec![ui_v2::list(
            "scanItems",
            "scanSelected",
            "尚未扫描到新的 SVN 工作副本，点击右上角「选择…」开始扫描，或左下角手动添加。",
        )
        .id("scan_list")
        .checkable(true)
        .on("check", "toggle_scan_check")],
    )
    .bg("SurfaceMutedBrush")
    .radius(10.0)
    .padding("6")
    .margin("16,0,16,12");

    let footer = ui_v2::pane_footer(vec![ui_v2::grid(
        Some("Auto,*,Auto,Auto"),
        None,
        vec![
            ui_v2::button("手动添加工作副本", "secondary", "manual_add_repo").col(0),
            ui_v2::spacer(8.0, 1.0).col(1),
            ui_v2::button("取消", "secondary", "cancel_scan").col(2),
            ui_v2::button("添加选中工作副本 (0)", "primary", "confirm_add_scanned")
                .col(3)
                .enabled(PluginUiV2Binding::path("hasScanSelection"))
                .bind("label", PluginUiV2Binding::path("addScanButtonText")),
        ],
    )
    .col_spacing(8.0)])
    .padding("16,10");

    PluginSurfaceV2Schema::new("svn-scan-repos", "扫描并添加 SVN 工作副本")
        .icon("svn")
        .presentation("dialog")
        .size(620, 480)
        .resizable(true)
        .data_map(dm)
        .root(ui_v2::pane(vec![ui_v2::grid(
            None,
            Some("Auto,Auto,*,Auto"),
            vec![
                top_row.row(0),
                summary_row.row(1),
                list_box.row(2),
                footer.row(3),
            ],
        )
        .row_spacing(0.0)]))
}

fn build_scan_patch(parent: &str, checked_override: Option<&BTreeSet<String>>) -> BTreeMap<String, Value> {
    let tracked = load_managed_repos();
    let mut found = Vec::new();
    if !parent.trim().is_empty() {
        scan_svn_dirs(parent.trim(), 3, &mut found);
    }
    found.sort();
    found.dedup_by(|a, b| host_paths_equal(a, b));
    let candidates: Vec<String> = found
        .into_iter()
        .filter(|dir| !tracked.iter().any(|t| host_paths_equal(&t.root, dir)))
        .collect();

    let checked: BTreeSet<String> = match checked_override {
        Some(set) => candidates.iter().filter(|d| set.contains(*d)).cloned().collect(),
        None => candidates.iter().cloned().collect(),
    };

    let items: Vec<Value> = candidates
        .iter()
        .map(|dir| {
            let branch = fetch_info(dir)
                .ok()
                .map(|i| {
                    if !i.relative_url.is_empty() {
                        i.relative_url
                    } else if !i.revision.is_empty() {
                        format!("r{}", i.revision)
                    } else {
                        "svn".into()
                    }
                })
                .unwrap_or_else(|| "svn".into());
            json!({
                "id": dir,
                "title": folder_name(dir),
                "subtitle": dir,
                "rightText": branch,
                "checked": checked.contains(dir),
                "tooltip": dir
            })
        })
        .collect();

    let all_checked = !candidates.is_empty() && checked.len() == candidates.len();
    let mut patch = BTreeMap::new();
    patch.insert("scanRoot".into(), json!(parent));
    patch.insert("scanItems".into(), json!(items));
    patch.insert("scanChecked".into(), json!(checked.iter().cloned().collect::<Vec<_>>()));
    patch.insert("hasScanCandidates".into(), json!(!candidates.is_empty()));
    patch.insert("hasScanSelection".into(), json!(!checked.is_empty()));
    patch.insert(
        "scanSummary".into(),
        json!(if candidates.is_empty() {
            "未在该目录下发现尚未添加的 SVN 工作副本。".to_string()
        } else {
            format!("发现 {} 个尚未添加的 SVN 工作副本：", candidates.len())
        }),
    );
    patch.insert(
        "toggleScanAllText".into(),
        json!(if all_checked { "取消全选" } else { "全选" }),
    );
    patch.insert(
        "addScanButtonText".into(),
        json!(format!("添加选中工作副本 ({})", checked.len())),
    );
    patch
}

// ── Workspace Event Handling ─────────────────────────────────────────────────

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(mut upd) => {
            upd.a2_ui_version = A2UI_VERSION;
            let patch = upd.patch_data.get_or_insert_with(BTreeMap::new);
            patch.entry("isBusy".into()).or_insert_with(|| json!(false));
            patch.entry("activeAction".into()).or_insert_with(|| json!(""));
            upd
        }
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("activeAction", json!(""))
            .set("repoError", json!(err.clone()))
            .set("hasRepoError", json!(true))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    if req.action_id == "dialog_select_commit" {
        let rev = req.payload_str("itemId").unwrap_or("");
        let root = req.data_str("historyRepoRoot").unwrap_or("");
        let target = req.data_str("historyTarget").filter(|s| !s.is_empty());
        let diff = fetch_revision_diff(root, rev, target).unwrap_or_default();
        return Ok(SurfaceV2Patch::new()
            .set("selectedRevision", json!(rev))
            .set("diffText", json!(diff))
            .build());
    }

    // ── Scan & Add SVN Working Copies Child Dialog Events ──
    match req.action_id.as_str() {
        "open_scan_dialog" => {
            return Ok(SurfaceV2Patch::new()
                .child_surface(build_scan_repos_dialog())
                .build());
        }
        "pick_scan_dir" => {
            if let Some(parent) = host::pick_directory(Some("选择要扫描 SVN 工作副本的文件夹"))? {
                return Ok(SurfaceV2Patch::new()
                    .merge_map(build_scan_patch(&parent, None))
                    .build());
            }
            return Ok(PluginSurfaceV2Update::default());
        }
        "rescan_dir" => {
            let parent = req.data_str("scanRoot").unwrap_or("").trim().to_string();
            if parent.is_empty() {
                return Ok(PluginSurfaceV2Update::default());
            }
            return Ok(SurfaceV2Patch::new()
                .merge_map(build_scan_patch(&parent, None))
                .build());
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
            return Ok(SurfaceV2Patch::new()
                .merge_map(build_scan_patch(parent, Some(&set)))
                .build());
        }
        "toggle_scan_all" => {
            let parent = req.data_str("scanRoot").unwrap_or("");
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
            return Ok(SurfaceV2Patch::new()
                .merge_map(build_scan_patch(parent, next))
                .build());
        }
        "confirm_add_scanned" => {
            let selected = read_string_set(req, "scanChecked");
            if selected.is_empty() {
                return Ok(PluginSurfaceV2Update::default());
            }
            for dir in &selected {
                ensure_repo_tracked(dir);
            }
            return Ok(SurfaceV2Patch::new()
                .result(PluginResult::default(), true)
                .toast(format!("已添加 {} 个 SVN 工作副本", selected.len()), "success")
                .build());
        }
        "manual_add_repo" => {
            if let Some(dir) = host::pick_directory(Some("选择 SVN 工作副本文件夹"))? {
                if !is_svn_working_copy(&dir) {
                    return Ok(SurfaceV2Patch::new()
                        .toast("所选文件夹不包含 .svn 目录，请尝试扫描父文件夹。", "error")
                        .build());
                }
                ensure_repo_tracked(&dir);
                return Ok(SurfaceV2Patch::new()
                    .result(PluginResult::default(), true)
                    .toast(format!("已添加工作副本：{}", folder_name(&dir)), "success")
                    .build());
            }
            return Ok(PluginSurfaceV2Update::default());
        }
        "cancel_scan" => {
            return Ok(PluginSurfaceV2Update {
                a2_ui_version: A2UI_VERSION,
                completed: true,
                result: None,
                ..Default::default()
            });
        }
        _ => {}
    }

    let filter = req.data_str("repoFilter").unwrap_or("all").to_string();
    let search = req.data_str("repoSearch").unwrap_or("").to_string();
    let middle_tab = req.data_str("middleTab").unwrap_or("changes").to_string();
    let selected_root = req
        .data_str("selectedRepoRoot")
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let selected_change = req
        .data_str("selectedChangePath")
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let diff_mode = req.data_str("diffMode").unwrap_or("split").to_string();
    let history_search = req.data_str("historySearch").unwrap_or("").to_string();
    let history_file = req
        .data_str("historyFileFilter")
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let history_limit = req.data_f64("historyLimit").unwrap_or(40.0) as usize;
    let checked_set = read_checked_set(req);

    match req.action_id.as_str() {
        "open_svn_settings" => {
            return Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::open_plugin_settings())
                .build());
        }
        "add_repo" => {
            if let Some(dir) = host::pick_directory(Some("选择 SVN 工作副本文件夹"))? {
                if !is_svn_working_copy(&dir) {
                    return Ok(SurfaceV2Patch::new()
                        .toast("所选文件夹不包含 .svn 目录，请尝试「扫描文件夹」。", "error")
                        .build());
                }
                ensure_repo_tracked(&dir);
                let dm = build_workspace_data(
                    Some(&dir),
                    None,
                    &filter,
                    &search,
                    "changes",
                    None,
                    &history_search,
                    false,
                    None,
                    40,
                );
                return Ok(SurfaceV2Patch::new()
                    .merge_map(dm)
                    .toast(format!("已添加工作副本：{}", folder_name(&dir)), "success")
                    .host_action(PluginHostAction::refresh_directory(Some(dir)))
                    .build());
            }
            Ok(PluginSurfaceV2Update::default())
        }
        "scan_repos" => {
            if let Some(parent) = host::pick_directory(Some("选择要扫描 SVN 工作副本的父目录"))? {
                let mut found = Vec::new();
                scan_svn_dirs(&parent, 3, &mut found);
                for r in &found {
                    ensure_repo_tracked(r);
                }
                let first = found.first().map(|s| s.as_str()).or(selected_root.as_deref());
                let dm = build_workspace_data(
                    first,
                    None,
                    &filter,
                    &search,
                    &middle_tab,
                    None,
                    &history_search,
                    false,
                    None,
                    40,
                );
                return Ok(SurfaceV2Patch::new()
                    .merge_map(dm)
                    .toast(format!("扫描完成，发现 {} 个 SVN 工作副本", found.len()), "success")
                    .build());
            }
            Ok(PluginSurfaceV2Update::default())
        }
        "select_target" => {
            let root = req.payload_str("repoRoot").map(|s| s.to_string());
            let file = req.payload_str("filePath").map(|s| s.to_string());
            if let Some(ref r) = root {
                ensure_repo_tracked(r);
            }
            let dm = build_workspace_data(
                root.as_deref().or(selected_root.as_deref()),
                file.as_deref(),
                &filter,
                &search,
                "changes",
                None,
                &history_search,
                false,
                None,
                40,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "refresh" | "filter_repos" => {
            let next_filter = if req.action_id == "filter_repos" {
                req.payload_str("value")
                    .filter(|v| matches!(*v, "all" | "dirty" | "conflict"))
                    .unwrap_or(&filter)
                    .to_string()
            } else {
                filter
            };
            let dm = build_workspace_data(
                selected_root.as_deref(),
                selected_change.as_deref(),
                &next_filter,
                &search,
                &middle_tab,
                history_file.as_deref(),
                &history_search,
                diff_mode == "unified",
                Some(&checked_set),
                history_limit,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "select_repo" => {
            let Some(root) = req.payload_str("itemId").filter(|s| !s.is_empty()) else {
                return Ok(PluginSurfaceV2Update::default());
            };
            let managed = load_managed_repos();
            let repo = managed
                .into_iter()
                .find(|r| host_paths_equal(&r.root, root))
                .unwrap_or(ManagedRepo {
                    root: root.to_string(),
                    pinned: false,
                });
            let snap = inspect_repo(&repo);
            let mut dm = BTreeMap::new();
            populate_selected_repo_data(
                &mut dm,
                &snap,
                None,
                &middle_tab,
                None,
                "",
                None,
                40,
                snap.svn_missing,
            );
            Ok(SurfaceV2Patch::new()
                .subtitle(snap.name)
                .merge_map(dm)
                .build())
        }
        "switch_tab" => {
            let tab = req.payload_str("value").unwrap_or(&middle_tab);
            let dm = build_workspace_data(
                selected_root.as_deref(),
                selected_change.as_deref(),
                &filter,
                &search,
                tab,
                history_file.as_deref(),
                &history_search,
                diff_mode == "unified",
                Some(&checked_set),
                history_limit,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "select_change" => {
            let path = req.payload_str("itemId").unwrap_or("");
            let (diff, badge, tone) = match selected_root.as_deref() {
                Some(r) if !path.is_empty() => {
                    let st = fetch_status(r).unwrap_or_default();
                    let found = st.iter().find(|c| c.path == path);
                    let b = found.map(|c| c.badge_text()).unwrap_or("");
                    let t = found.map(|c| c.badge_tone()).unwrap_or("neutral");
                    (fetch_diff(r, Some(path)).unwrap_or_default(), b, t)
                }
                _ => (String::new(), "", "neutral"),
            };
            Ok(SurfaceV2Patch::new()
                .set("selectedChangePath", json!(path))
                .set("hasDiffBadge", json!(!badge.is_empty()))
                .set("diffBadge", json!(badge))
                .set("diffBadgeTone", json!(tone))
                .set("diffTitle", json!(if path.is_empty() { "差异预览" } else { path }))
                .set("diffText", json!(diff))
                .build())
        }
        "toggle_check_change" => {
            let path = req.payload_str("itemId").unwrap_or("").to_string();
            let checked = req.payload_bool("checked").unwrap_or(false);
            let mut next = checked_set;
            if checked {
                next.insert(path);
            } else {
                next.remove(&path);
            }
            let dm = build_workspace_data(
                selected_root.as_deref(),
                selected_change.as_deref(),
                &filter,
                &search,
                &middle_tab,
                history_file.as_deref(),
                &history_search,
                false,
                Some(&next),
                history_limit,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "toggle_all_checks" => {
            let next = if checked_set.is_empty() {
                selected_root
                    .as_deref()
                    .and_then(|r| fetch_status(r).ok())
                    .map(|list| list.into_iter().map(|i| i.path).collect())
                    .unwrap_or_default()
            } else {
                BTreeSet::new()
            };
            let dm = build_workspace_data(
                selected_root.as_deref(),
                selected_change.as_deref(),
                &filter,
                &search,
                &middle_tab,
                history_file.as_deref(),
                &history_search,
                false,
                Some(&next),
                history_limit,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "change_item_action" | "ctx_add" | "ctx_revert" | "ctx_resolve" | "ctx_file_history" | "ctx_copy_path" => {
            let item_path = req.payload_str("itemId").unwrap_or("").to_string();
            let sub_action = if req.action_id == "change_item_action" {
                req.payload_str("actionId").unwrap_or("")
            } else {
                req.action_id.trim_start_matches("ctx_")
            };
            let Some(root) = selected_root.as_deref() else {
                return Ok(PluginSurfaceV2Update::default());
            };
            match sub_action {
                "add" => {
                    svn_add(root, &[&item_path]).map_err(|e| e.message().to_string())?;
                    refresh_after_mutation(
                        root,
                        Some(&item_path),
                        &filter,
                        &search,
                        &middle_tab,
                        &format!("已加入版本控制：{item_path}"),
                    )
                }
                "revert" => {
                    Ok(SurfaceV2Patch::new()
                        .confirm(
                            PluginConfirmModal::new(
                                "放弃 SVN 更改",
                                format!("确定要还原 {item_path} 的本地更改吗？此操作无法撤销。"),
                                "confirm_revert_file",
                            )
                            .labels("放弃更改", "取消")
                            .destructive(true)
                            .with_payload("itemId", json!(item_path)),
                        )
                        .build())
                }
                "resolve" => {
                    svn_resolve_working(root, &[&item_path]).map_err(|e| e.message().to_string())?;
                    refresh_after_mutation(
                        root,
                        Some(&item_path),
                        &filter,
                        &search,
                        &middle_tab,
                        &format!("已标记冲突解决：{item_path}"),
                    )
                }
                "file_history" => {
                    let dm = build_workspace_data(
                        Some(root),
                        None,
                        &filter,
                        &search,
                        "history",
                        Some(&item_path),
                        "",
                        false,
                        Some(&checked_set),
                        40,
                    );
                    Ok(SurfaceV2Patch::new().merge_map(dm).build())
                }
                "copy_path" => Ok(SurfaceV2Patch::new()
                    .host_action(PluginHostAction::copy_text(item_path))
                    .toast("已复制相对路径", "success")
                    .build()),
                _ => Ok(PluginSurfaceV2Update::default()),
            }
        }
        "confirm_revert_file" => {
            let item_path = req.payload_str("itemId").unwrap_or("").to_string();
            let Some(root) = selected_root.as_deref() else {
                return Ok(PluginSurfaceV2Update::default());
            };
            svn_revert(root, &[&item_path]).map_err(|e| e.message().to_string())?;
            refresh_after_mutation(
                root,
                None,
                &filter,
                &search,
                &middle_tab,
                &format!("已还原更改：{item_path}"),
            )
        }
        "commit" => {
            let Some(root) = selected_root.as_deref() else {
                return Ok(PluginSurfaceV2Update::default());
            };
            let msg = req.data_str("commitMessage").unwrap_or("").trim().to_string();
            if msg.is_empty() {
                return Ok(SurfaceV2Patch::new().toast("请先填写提交说明", "error").build());
            }
            let status_items = fetch_status(root).map_err(|e| e.message().to_string())?;
            let chosen: Vec<&SvnStatusItem> = if checked_set.is_empty() {
                status_items.iter().filter(|i| !i.is_unversioned()).collect()
            } else {
                status_items
                    .iter()
                    .filter(|i| checked_set.contains(&i.path))
                    .collect()
            };
            if chosen.is_empty() {
                return Ok(SurfaceV2Patch::new().toast("没有勾选可提交的变更文件", "error").build());
            }
            let to_add: Vec<&str> = chosen
                .iter()
                .filter(|i| i.is_unversioned())
                .map(|i| i.path.as_str())
                .collect();
            if !to_add.is_empty() {
                svn_add(root, &to_add).map_err(|e| e.message().to_string())?;
            }
            let commit_paths: Vec<&str> = chosen.iter().map(|i| i.path.as_str()).collect();
            let out = svn_commit(root, &msg, &commit_paths).map_err(|e| e.message().to_string())?;
            let mut dm = build_workspace_data(
                Some(root),
                None,
                &filter,
                &search,
                &middle_tab,
                history_file.as_deref(),
                &history_search,
                false,
                None,
                history_limit,
            );
            dm.insert("commitMessage".into(), json!(""));
            Ok(SurfaceV2Patch::new()
                .merge_map(dm)
                .toast(first_summary_line(&out, "SVN 提交成功"), "success")
                .host_action(PluginHostAction::refresh_directory(Some(root.into())))
                .build())
        }
        "update_repo" | "repo_update" => {
            let root = req
                .payload_str("itemId")
                .or(selected_root.as_deref())
                .unwrap_or("");
            if root.is_empty() {
                return Ok(PluginSurfaceV2Update::default());
            }
            let out = svn_update(root).map_err(|e| e.message().to_string())?;
            refresh_after_mutation(
                root,
                selected_change.as_deref(),
                &filter,
                &search,
                &middle_tab,
                &first_summary_line(&out, "SVN Update 完成"),
            )
        }
        "update_all" => {
            let repos = load_managed_repos();
            let mut ok_cnt = 0;
            for r in &repos {
                if svn_update(&r.root).is_ok() {
                    ok_cnt += 1;
                }
            }
            let dm = build_workspace_data(
                selected_root.as_deref(),
                selected_change.as_deref(),
                &filter,
                &search,
                &middle_tab,
                history_file.as_deref(),
                &history_search,
                false,
                Some(&checked_set),
                history_limit,
            );
            Ok(SurfaceV2Patch::new()
                .merge_map(dm)
                .toast(format!("已更新 {ok_cnt}/{} 个 SVN 工作副本", repos.len()), "success")
                .host_action(PluginHostAction::refresh_directory(None))
                .build())
        }
        "cleanup_repo" | "repo_cleanup" => {
            let root = req
                .payload_str("itemId")
                .or(selected_root.as_deref())
                .unwrap_or("");
            if root.is_empty() {
                return Ok(PluginSurfaceV2Update::default());
            }
            svn_cleanup(root).map_err(|e| e.message().to_string())?;
            refresh_after_mutation(
                root,
                selected_change.as_deref(),
                &filter,
                &search,
                &middle_tab,
                "SVN Cleanup 完成",
            )
        }
        "open_repo_folder" | "repo_open_folder" => {
            let root = req
                .payload_str("itemId")
                .or(selected_root.as_deref())
                .unwrap_or("");
            if root.is_empty() {
                return Ok(PluginSurfaceV2Update::default());
            }
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::open_folder(root))
                .build())
        }
        "open_repo_terminal" | "repo_open_terminal" => {
            let root = req
                .payload_str("itemId")
                .or(selected_root.as_deref())
                .unwrap_or("");
            if root.is_empty() {
                return Ok(PluginSurfaceV2Update::default());
            }
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::open_terminal(root))
                .build())
        }
        "repo_pin" => {
            if let Some(root) = req.payload_str("itemId") {
                let mut repos = load_managed_repos();
                if let Some(r) = repos.iter_mut().find(|r| host_paths_equal(&r.root, root)) {
                    r.pinned = !r.pinned;
                    save_managed_repos(&repos);
                }
            }
            let dm = build_workspace_data(
                selected_root.as_deref(),
                selected_change.as_deref(),
                &filter,
                &search,
                &middle_tab,
                history_file.as_deref(),
                &history_search,
                false,
                Some(&checked_set),
                history_limit,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "repo_remove" => {
            if let Some(root) = req.payload_str("itemId") {
                let mut repos = load_managed_repos();
                repos.retain(|r| !host_paths_equal(&r.root, root));
                save_managed_repos(&repos);
                let _ = host::revoke_authorized_directory(root);
            }
            let dm = build_workspace_data(
                None,
                None,
                &filter,
                &search,
                &middle_tab,
                None,
                "",
                false,
                None,
                40,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "select_commit" => {
            let rev = req.payload_str("itemId").unwrap_or("");
            let Some(root) = selected_root.as_deref() else {
                return Ok(PluginSurfaceV2Update::default());
            };
            let entries = fetch_log(root, history_file.as_deref(), history_limit).unwrap_or_default();
            let chosen = entries.iter().find(|e| e.revision == rev);
            let commit_files = chosen
                .map(|e| format_commit_file_items(&e.paths))
                .unwrap_or_default();
            let diff = fetch_revision_diff(root, rev, history_file.as_deref()).unwrap_or_default();
            Ok(SurfaceV2Patch::new()
                .set("selectedRevision", json!(rev))
                .set("hasCommitFiles", json!(!commit_files.is_empty()))
                .set("commitFileItems", json!(commit_files))
                .set("selectedCommitFile", json!(""))
                .set("hasDiffBadge", json!(false))
                .set("diffBadge", json!(""))
                .set("diffTitle", json!(format!("r{rev} · 提交差异")))
                .set("diffText", json!(diff))
                .build())
        }
        "select_commit_file" => {
            let raw_path = req.payload_str("itemId").unwrap_or("");
            let rev = req.data_str("selectedRevision").unwrap_or("");
            let Some(root) = selected_root.as_deref() else {
                return Ok(PluginSurfaceV2Update::default());
            };
            let branch_prefix = req
                .data_str("selectedRepoBranch")
                .unwrap_or("")
                .trim_start_matches('^');
            let rel_path = strip_repo_branch_prefix(raw_path, branch_prefix);
            let diff = fetch_revision_diff(root, rev, Some(&rel_path)).unwrap_or_default();
            Ok(SurfaceV2Patch::new()
                .set("selectedCommitFile", json!(raw_path))
                .set("hasDiffBadge", json!(false))
                .set("diffBadge", json!(""))
                .set("diffTitle", json!(format!("r{rev} · {rel_path}")))
                .set("diffText", json!(diff))
                .build())
        }
        "search_history" => {
            let dm = build_workspace_data(
                selected_root.as_deref(),
                selected_change.as_deref(),
                &filter,
                &search,
                "history",
                history_file.as_deref(),
                &history_search,
                false,
                Some(&checked_set),
                history_limit,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "clear_file_history" => {
            let dm = build_workspace_data(
                selected_root.as_deref(),
                selected_change.as_deref(),
                &filter,
                &search,
                "history",
                None,
                &history_search,
                false,
                Some(&checked_set),
                40,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "load_more_history" => {
            let next_limit = (history_limit + 40).min(200);
            let dm = build_workspace_data(
                selected_root.as_deref(),
                selected_change.as_deref(),
                &filter,
                &search,
                "history",
                history_file.as_deref(),
                &history_search,
                false,
                Some(&checked_set),
                next_limit,
            );
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn refresh_after_mutation(
    root: &str,
    selected_change: Option<&str>,
    filter: &str,
    search: &str,
    middle_tab: &str,
    toast: &str,
) -> Result<PluginSurfaceV2Update, String> {
    let dm = build_workspace_data(
        Some(root),
        selected_change,
        filter,
        search,
        middle_tab,
        None,
        "",
        false,
        None,
        40,
    );
    Ok(SurfaceV2Patch::new()
        .merge_map(dm)
        .toast(toast, "success")
        .host_action(PluginHostAction::refresh_directory(Some(root.into())))
        .build())
}

#[allow(clippy::too_many_arguments)]
fn build_workspace_data(
    preferred_root: Option<&str>,
    preferred_change: Option<&str>,
    filter: &str,
    search: &str,
    middle_tab: &str,
    history_file: Option<&str>,
    history_search: &str,
    _unified: bool,
    checked_override: Option<&BTreeSet<String>>,
    history_limit: usize,
) -> BTreeMap<String, Value> {
    let managed = load_managed_repos();
    let mut snapshots: Vec<RepoSnapshot> = managed.iter().map(inspect_repo).collect();
    snapshots.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| a.name.cmp(&b.name)));

    let query_lower = search.trim().to_lowercase();
    let filtered: Vec<&RepoSnapshot> = snapshots
        .iter()
        .filter(|s| {
            let match_filter = match filter {
                "dirty" => s.dirty_count() > 0,
                "conflict" => s.conflict_count() > 0,
                _ => true,
            };
            let match_search = query_lower.is_empty()
                || s.name.to_lowercase().contains(&query_lower)
                || s.root.to_lowercase().contains(&query_lower)
                || s.branch.to_lowercase().contains(&query_lower);
            match_filter && match_search
        })
        .collect();

    let repo_items: Vec<Value> = filtered
        .iter()
        .map(|s| {
            let dirty = s.dirty_count();
            let has_conflict = s.conflict_count() > 0;
            let count_tone = if has_conflict { "danger" } else { "warning" };
            let mut obj = json!({
                "id": s.root,
                "title": s.name,
                "pinned": s.pinned,
                "subtitle": s.branch,
                "detail": s.revision,
                "icon": "git",
                "tooltip": s.root
            });
            if let Some(map) = obj.as_object_mut() {
                if dirty > 0 {
                    map.insert("countBadge".into(), json!(dirty.to_string()));
                    map.insert("countTone".into(), json!(count_tone));
                } else if s.error.is_none() {
                    map.insert("cleanDot".into(), json!(true));
                }
            }
            obj
        })
        .collect();

    let dirty_repo_count = snapshots.iter().filter(|s| s.dirty_count() > 0).count();
    let svn_version = detect_svn_version();
    let svn_missing_global = svn_version.is_none();

    let footer_left = if snapshots.is_empty() {
        "共 0 个工作副本".to_string()
    } else if dirty_repo_count > 0 {
        format!("共 {} 个工作副本 · {} 个有未提交变更", snapshots.len(), dirty_repo_count)
    } else {
        format!("共 {} 个工作副本 · 全部干净", snapshots.len())
    };
    let (footer_right, footer_tone) = match svn_version {
        Some(ver) => (format!("Subversion {ver} · 上次刷新：刚刚"), "success"),
        None => ("未检测到 svn 命令行 · 请安装或配置路径".to_string(), "warning"),
    };

    let selected = preferred_root
        .and_then(|r| snapshots.iter().find(|s| host_paths_equal(&s.root, r)))
        .or_else(|| filtered.first().copied())
        .or_else(|| snapshots.first());

    let mut dm = BTreeMap::new();
    dm.insert(
        "repoCountText".into(),
        json!(format!("工作副本 ({})", snapshots.len())),
    );
    dm.insert("footerLeft".into(), json!(footer_left));
    dm.insert("footerRight".into(), json!(footer_right));
    dm.insert("footerTone".into(), json!(footer_tone));
    dm.insert("repoFilter".into(), json!(filter));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("activeAction".into(), json!(""));
    dm.insert("repoSearch".into(), json!(search));
    dm.insert("repoItems".into(), json!(repo_items));
    dm.insert("middleTab".into(), json!(middle_tab));
    dm.insert("diffMode".into(), json!(if _unified { "unified" } else { "split" }));
    dm.insert("historySearch".into(), json!(history_search));
    dm.insert("historyLimit".into(), json!(history_limit as i64));
    dm.insert(
        "historyFileFilter".into(),
        json!(history_file.unwrap_or("")),
    );
    dm.insert(
        "hasFileHistoryFilter".into(),
        json!(history_file.is_some()),
    );
    dm.insert(
        "historyScopeText".into(),
        json!(history_file.map(|f| format!("文件: {f}")).unwrap_or_default()),
    );

    let Some(sel) = selected else {
        dm.insert("hasSelectedRepo".into(), json!(false));
        dm.insert("selectedRepoRoot".into(), json!(""));
        dm.insert("selectedRepoName".into(), json!(""));
        dm.insert("selectedRepoBranch".into(), json!(""));
        dm.insert("selectedRepoRevision".into(), json!(""));
        dm.insert("svnMissing".into(), json!(svn_missing_global));
    dm.insert("svnMissingMessage".into(), json!(svn_missing_help_text()));
        dm.insert("hasConflicts".into(), json!(false));
        dm.insert("conflictMessage".into(), json!(""));
        dm.insert("hasRepoError".into(), json!(false));
        dm.insert("repoError".into(), json!(""));
        dm.insert("changeItems".into(), json!([]));
        dm.insert("checkedPaths".into(), json!([]));
        dm.insert("changesSummary".into(), json!("0 个变更"));
        dm.insert("checkedSummary".into(), json!("已勾选 0 项"));
        dm.insert("historyItems".into(), json!([]));
        dm.insert("hasCommitFiles".into(), json!(false));
        dm.insert("commitFileItems".into(), json!([]));
        dm.insert("hasDiffBadge".into(), json!(false));
        dm.insert("diffBadge".into(), json!(""));
        dm.insert("diffBadgeTone".into(), json!("neutral"));
        dm.insert("diffTitle".into(), json!("差异预览"));
        dm.insert("diffText".into(), json!(""));
        return dm;
    };

    populate_selected_repo_data(
        &mut dm,
        sel,
        preferred_change,
        middle_tab,
        history_file,
        history_search,
        checked_override,
        history_limit,
        svn_missing_global,
    );

    dm
}

#[allow(clippy::too_many_arguments)]
fn populate_selected_repo_data(
    dm: &mut BTreeMap<String, Value>,
    sel: &RepoSnapshot,
    preferred_change: Option<&str>,
    middle_tab: &str,
    history_file: Option<&str>,
    history_search: &str,
    checked_override: Option<&BTreeSet<String>>,
    history_limit: usize,
    svn_missing_global: bool,
) {
    dm.insert("hasSelectedRepo".into(), json!(true));
    dm.insert("selectedRepoRoot".into(), json!(sel.root));
    dm.insert("selectedRepoName".into(), json!(sel.name));
    dm.insert("selectedRepoBranch".into(), json!(sel.branch));
    dm.insert("selectedRepoRevision".into(), json!(sel.revision));
    dm.insert("svnMissing".into(), json!(sel.svn_missing || svn_missing_global));
    dm.insert("hasConflicts".into(), json!(sel.conflict_count() > 0));
    dm.insert(
        "conflictMessage".into(),
        json!(format!("检测到 {} 个冲突文件，请先解决冲突后再提交。", sel.conflict_count())),
    );
    dm.insert(
        "hasRepoError".into(),
        json!(sel.error.is_some() && !sel.svn_missing),
    );
    dm.insert("repoError".into(), json!(sel.error.clone().unwrap_or_default()));

    // Checked items default to all versioned modified/added/deleted items
    let checked: BTreeSet<String> = match checked_override {
        Some(set) => set
            .iter()
            .filter(|p| sel.changes.iter().any(|c| &c.path == *p))
            .cloned()
            .collect(),
        None => sel
            .changes
            .iter()
            .filter(|c| !c.is_unversioned())
            .map(|c| c.path.clone())
            .collect(),
    };

    let mut sorted_changes = sel.changes.clone();
    sorted_changes.sort_by_key(|c| {
        if c.is_conflicted() {
            0
        } else if !c.is_unversioned() {
            1
        } else {
            2
        }
    });

    let change_items: Vec<Value> = sorted_changes
        .iter()
        .map(|c| {
            let (file_name, parent) = split_file_dir(&c.path);
            let group_name = if c.is_conflicted() {
                "冲突"
            } else if c.is_unversioned() {
                "未纳管文件"
            } else {
                "已纳管变更"
            };
            let mut actions = Vec::new();
            if c.is_unversioned() {
                actions.push(json!({ "id": "add", "icon": "plus", "label": "加入版本控制" }));
            }
            if c.is_conflicted() {
                actions.push(json!({ "id": "resolve", "icon": "check", "label": "标记已解决" }));
            }
            if c.can_revert() {
                actions.push(json!({ "id": "revert", "icon": "undo", "label": "放弃更改" }));
            }
            json!({
                "id": c.path,
                "title": file_name,
                "detail": parent,
                "group": group_name,
                "badge": c.badge_text(),
                "badgeTone": c.badge_tone(),
                "badgeColor": c.badge_color(),
                "checked": checked.contains(&c.path),
                "tooltip": c.path,
                "actions": actions
            })
        })
        .collect();

    let checked_vec: Vec<String> = checked.iter().cloned().collect();
    dm.insert("changeItems".into(), json!(change_items));
    dm.insert("checkedPaths".into(), json!(checked_vec));
    dm.insert(
        "changesSummary".into(),
        json!(format!("共 {} 项变更", sel.changes.len())),
    );
    dm.insert(
        "checkedSummary".into(),
        json!(format!("已勾选 {} 项提交", checked.len())),
    );

    if middle_tab == "history" {
        let log_entries = fetch_log(&sel.root, history_file, history_limit).unwrap_or_default();
        let hq = history_search.trim().to_lowercase();
        let filtered_log: Vec<SvnLogEntry> = log_entries
            .into_iter()
            .filter(|e| {
                hq.is_empty()
                    || e.message.to_lowercase().contains(&hq)
                    || e.author.to_lowercase().contains(&hq)
                    || e.revision.contains(&hq)
            })
            .collect();
        let first_entry = filtered_log.first();
        let first_rev = first_entry.map(|e| e.revision.clone()).unwrap_or_default();
        let commit_files = first_entry
            .map(|e| format_commit_file_items(&e.paths))
            .unwrap_or_default();
        let diff = if !first_rev.is_empty() {
            fetch_revision_diff(&sel.root, &first_rev, history_file).unwrap_or_default()
        } else {
            String::new()
        };

        dm.insert("historyItems".into(), json!(format_history_items(&filtered_log)));
        dm.insert("selectedRevision".into(), json!(first_rev));
        dm.insert("hasCommitFiles".into(), json!(!commit_files.is_empty()));
        dm.insert("commitFileItems".into(), json!(commit_files));
        dm.insert("selectedCommitFile".into(), json!(""));
        dm.insert("hasDiffBadge".into(), json!(false));
        dm.insert("diffBadge".into(), json!(""));
        dm.insert("diffBadgeTone".into(), json!("neutral"));
        dm.insert(
            "diffTitle".into(),
            json!(if first_rev.is_empty() {
                "差异预览".into()
            } else {
                format!("r{first_rev} · 提交差异")
            }),
        );
        dm.insert("diffText".into(), json!(diff));
    } else {
        let active_item = preferred_change
            .and_then(|p| sel.changes.iter().find(|c| c.path == p))
            .or_else(|| sel.changes.first());
        let active_change = active_item.map(|c| c.path.as_str());
        let diff = match active_change {
            Some(path) => fetch_diff(&sel.root, Some(path)).unwrap_or_default(),
            None => String::new(),
        };
        let badge = active_item.map(|c| c.badge_text()).unwrap_or("");
        let tone = active_item.map(|c| c.badge_tone()).unwrap_or("neutral");
        dm.insert("selectedChangePath".into(), json!(active_change.unwrap_or("")));
        dm.insert("hasDiffBadge".into(), json!(!badge.is_empty()));
        dm.insert("diffBadge".into(), json!(badge));
        dm.insert("diffBadgeTone".into(), json!(tone));
        dm.insert(
            "diffTitle".into(),
            json!(active_change.unwrap_or("差异预览")),
        );
        dm.insert("diffText".into(), json!(diff));
        dm.insert("historyItems".into(), json!([]));
        dm.insert("hasCommitFiles".into(), json!(false));
        dm.insert("commitFileItems".into(), json!([]));
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn ctx_action(id: &str, label: &str) -> PluginUiAction {
    PluginUiAction::ghost(id, label)
}

fn svn_missing_help_text() -> &'static str {
    match current_host_platform().as_deref() {
        Some("windows") => "未检测到 svn.exe。请安装 TortoiseSVN（勾选 command line client tools）或 SlikSvn，或点击下方按钮指定 svn.exe 完整路径。",
        _ => "macOS 默认未预装 Subversion。请先执行 `brew install svn`，或点击下方按钮指定 svn 路径。",
    }
}

fn current_host_platform() -> Option<String> {
    host::path_info(".").ok().map(|i| i.platform).filter(|p| !p.is_empty())
}

fn normalize_host_path(path: &str) -> String {
    if let Ok(info) = host::path_info(path) {
        if !info.normalized.is_empty() {
            return info.normalized;
        }
    }
    let trimmed = path.trim();
    if is_windows_like_path(trimmed) {
        let s = trimmed.replace('/', "\\");
        if s.len() == 2 && s.as_bytes()[1] == b':' {
            return format!("{s}\\");
        }
        if s.len() == 3 && s.as_bytes()[1] == b':' && s.as_bytes()[2] == b'\\' {
            return s;
        }
        return s.trim_end_matches('\\').to_string();
    }
    if trimmed == "/" {
        "/".to_string()
    } else {
        trimmed.trim_end_matches('/').to_string()
    }
}

fn join_host_path(base: &str, name: &str) -> String {
    if let Ok(joined) = host::path_join(base, &[name]) {
        if !joined.is_empty() {
            return joined;
        }
    }
    let b = normalize_host_path(base);
    if is_windows_like_path(&b) {
        if b.ends_with('\\') {
            format!("{b}{}", name.trim_start_matches(['\\', '/']))
        } else {
            format!("{b}\\{}", name.trim_start_matches(['\\', '/']))
        }
    } else {
        format!("{}/{}", b.trim_end_matches('/'), name.trim_start_matches('/'))
    }
}

fn host_paths_equal(left: &str, right: &str) -> bool {
    if let Ok(eq) = host::path_equals(left, right) {
        return eq;
    }
    let l = normalize_host_path(left);
    let r = normalize_host_path(right);
    if is_windows_like_path(&l) || is_windows_like_path(&r) {
        l.eq_ignore_ascii_case(&r)
    } else {
        l == r
    }
}

fn is_windows_like_path(path: &str) -> bool {
    let b = path.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || path.starts_with("\\\\")
}

fn scan_svn_dirs(root: &str, depth: usize, out: &mut Vec<String>) {
    let norm = normalize_host_path(root);
    if is_svn_working_copy(&norm) {
        out.push(norm);
        return;
    }
    if depth == 0 {
        return;
    }
    if let Ok(entries) = host::fs_list(&norm) {
        for e in entries {
            if !e.is_directory || e.name.starts_with('.') {
                continue;
            }
            let child = join_host_path(&norm, &e.name);
            scan_svn_dirs(&child, depth - 1, out);
        }
    }
}

fn read_checked_set(req: &PluginSurfaceV2EventRequest) -> BTreeSet<String> {
    read_string_set(req, "checkedPaths")
}

fn read_string_set(req: &PluginSurfaceV2EventRequest, key: &str) -> BTreeSet<String> {
    req.data_strings(key).into_iter().collect()
}

fn format_history_items(entries: &[SvnLogEntry]) -> Vec<Value> {
    entries
        .iter()
        .map(|e| {
            let subject = e
                .message
                .lines()
                .next()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("(无提交说明)");
            let short_date = e.date.get(0..10).unwrap_or(&e.date);
            json!({
                "id": e.revision,
                "title": subject,
                "subtitle": format!("{} · {}", e.author, short_date),
                "rightText": format!("r{}", e.revision),
                "tooltip": e.message
            })
        })
        .collect()
}

fn format_commit_file_items(paths: &[SvnLogPath]) -> Vec<Value> {
    paths
        .iter()
        .map(|p| {
            let (name, dir) = split_file_dir(&p.path);
            let (color, tone) = match p.action.as_str() {
                "A" => ("#4CAF50", "success"),
                "D" => ("#F44336", "danger"),
                "R" => ("#2196F3", "accent"),
                _ => ("#E2B714", "warning"),
            };
            json!({
                "id": p.path,
                "title": name,
                "detail": dir,
                "badge": p.action,
                "badgeTone": tone,
                "badgeColor": color,
                "tooltip": p.path
            })
        })
        .collect()
}

fn collect_relative_targets(root: &str, dir_path: &str, files: &[PluginFile]) -> Vec<String> {
    if files.is_empty() {
        let rel = relative_to_root(root, dir_path);
        return vec![if rel.is_empty() { ".".into() } else { rel }];
    }
    let mut out = Vec::new();
    for f in files {
        let rel = relative_to_root(root, &f.path);
        out.push(if rel.is_empty() { ".".into() } else { rel });
    }
    out
}

fn relative_to_root(root: &str, path: &str) -> String {
    if let Ok(res) = host::path_relative(root, path) {
        if res.is_within_root {
            return res.relative_path;
        }
        return res.relative_path;
    }
    let r = normalize_host_path(root).replace('\\', "/");
    let p = normalize_host_path(path).replace('\\', "/");
    let win = is_windows_like_path(&r) || is_windows_like_path(&p);
    let r_cmp = r.trim_end_matches('/');
    let p_cmp = p.trim_end_matches('/');
    if (win && p_cmp.eq_ignore_ascii_case(r_cmp)) || (!win && p_cmp == r_cmp) {
        return String::new();
    }
    let prefix = format!("{r_cmp}/");
    if win {
        if p_cmp.len() > prefix.len() && p_cmp[..prefix.len()].eq_ignore_ascii_case(&prefix) {
            return p_cmp[prefix.len()..].to_string();
        }
    } else if let Some(rest) = p_cmp.strip_prefix(&prefix) {
        return rest.to_string();
    }
    p_cmp.to_string()
}

fn folder_name(path: &str) -> String {
    if let Ok(info) = host::path_info(path) {
        if !info.file_name.is_empty() {
            return info.file_name;
        }
        if !info.normalized.is_empty() {
            return info.normalized;
        }
    }
    let norm = normalize_host_path(path);
    norm.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&norm)
        .to_string()
}

fn split_file_dir(path: &str) -> (String, String) {
    let trimmed = path.trim_start_matches('/');
    match trimmed.rsplit_once('/') {
        Some((dir, name)) => (name.to_string(), dir.to_string()),
        None => (trimmed.to_string(), String::new()),
    }
}

fn strip_repo_branch_prefix(log_path: &str, branch_prefix: &str) -> String {
    let p = log_path.trim();
    if !branch_prefix.is_empty() {
        let pref = format!("{}/", branch_prefix.trim_end_matches('/'));
        if let Some(rest) = p.strip_prefix(&pref) {
            return rest.to_string();
        }
    }
    p.trim_start_matches('/').to_string()
}

fn first_summary_line(output: &str, fallback: &str) -> String {
    output
        .lines()
        .rev()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_tree_has_three_pane_split_and_diff_viewer() {
        let tree = build_workspace_tree();
        assert_eq!(tree.node_type, "split_pane");
        let children = tree.children.as_ref().expect("three panes");
        assert_eq!(children.len(), 3);
        let json_str = serde_json::to_string(&tree).unwrap();
        assert!(json_str.contains("diff_viewer"));
        assert!(json_str.contains("changes_list"));
        assert!(json_str.contains("history_list"));
        assert!(json_str.contains("\"tabs\""));
        assert!(json_str.contains("\"table\""));
        assert!(json_str.contains("\"expander\""));
        assert!(json_str.contains("localOn"));
        // Verify 1.0.2 compact spacing tweak on changes_list is preserved
        assert!(json_str.contains("\"spacing\":1"));
        assert!(json_str.contains("\"padding\":\"6,0\""));
        assert!(json_str.contains("\"padding\":\"10,0,6,0\""));
        assert_eq!(
            strip_repo_branch_prefix("/trunk/src/main.rs", "/trunk"),
            "src/main.rs"
        );
    }

    #[test]
    fn surface_v2_event_resets_busy_flag_on_error_and_opens_v2_scan_dialog() {
        let scan_upd = handle_surface_event_safe(&PluginSurfaceV2EventRequest {
            surface_version: A2UI_VERSION,
            invocation: PluginInvocation {
                invocation_id: "1".into(),
                command_id: "".into(),
                files: vec![],
                work_directory: "/work".into(),
                parameters: None,
                culture: "zh-CN".into(),
            },
            surface_id: "workspace".into(),
            action_id: "open_scan_dialog".into(),
            node_id: None,
            event_type: Some("click".into()),
            payload: None,
            data_model: None,
            form_values: None,
        });
        assert_eq!(scan_upd.a2_ui_version, 2);
        let scan_schema = scan_upd.child_surface_v2.as_ref().unwrap();
        assert_eq!(scan_schema.surface_id, "svn-scan-repos");
        assert!(validate_surface_v2(scan_schema).is_empty(), "scan issues: {:?}", validate_surface_v2(scan_schema));
        assert!(validate_surface_v2(&build_diff_dialog("/repo", Some("a.rs"), "--- a\n+++ b\n")).is_empty());
        assert!(validate_surface_v2(&build_history_dialog("/repo", None, &[])).is_empty());
        let ws = mock_host::with_mock(
            |op, _| match op {
                "storage.get" => Ok(json!({ "value": null })),
                "host.listAuthorizedDirectories" => Ok(json!({ "directories": [] })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                open_surface(&PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: PluginInvocation {
                        invocation_id: "1".into(),
                        command_id: "".into(),
                        files: vec![],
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
                }).unwrap()
            },
        );
        assert!(validate_surface_v2(&ws).is_empty(), "ws issues: {:?}", validate_surface_v2(&ws));
        assert_eq!(ws.shortcuts.as_ref().unwrap()[0].key, "D1");
        assert_eq!(ws.shortcuts.as_ref().unwrap()[1].key, "D2");
        assert_eq!(scan_upd.patch_data.unwrap()["isBusy"], json!(false));

        let menu_diff = mock_host::with_mock(
            |op, _| match op {
                "storage.get" => Ok(json!({ "value": null })),
                "storage.set" => Ok(json!({})),
                "host.listAuthorizedDirectories" => Ok(json!({ "directories": [] })),
                "process.exec" => Ok(json!({
                    "notFound": false, "executable": "svn", "exitCode": 0,
                    "stdout": "Index: a.rs\n--- a.rs\n+++ a.rs\n", "stderr": "",
                    "timedOut": false, "truncated": false
                })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                invoke_dynamic_menu(&PluginMenuInvokeRequest {
                    menu_id: "svn-menu".into(),
                    item_id: "diff".into(),
                    directory_path: "/repo".into(),
                    marker_root: Some("/repo".into()),
                    files: vec![PluginFile {
                        path: "/repo/a.rs".into(),
                        source: "local".into(),
                        is_directory: false,
                        virtual_path: None,
                        file_name: Some("a.rs".into()),
                    }],
                    payload: None,
                    culture: "zh-CN".into(),
                    relative_directory: None,
                    platform: None,
                })
            },
        );
        assert!(menu_diff.ok);
        assert!(menu_diff.open_surface_v2.is_some());
        assert!(menu_diff.open_surface.is_none());

        let err_upd = mock_host::with_mock(
            |op, _| match op {
                "process.exec" => Ok(json!({
                    "notFound": false,
                    "executable": "svn",
                    "exitCode": 1,
                    "stdout": "",
                    "stderr": "svn: E155007: not a working copy",
                    "timedOut": false,
                    "truncated": false
                })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                handle_surface_event_safe(&PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: PluginInvocation {
                        invocation_id: "1".into(),
                        command_id: "".into(),
                        files: vec![],
                        work_directory: "/work".into(),
                        parameters: None,
                        culture: "zh-CN".into(),
                    },
                    surface_id: "workspace".into(),
                    action_id: "update_repo".into(),
                    node_id: None,
                    event_type: Some("click".into()),
                    payload: None,
                    data_model: Some(BTreeMap::from([
                        ("selectedRepoRoot".into(), json!("/repo")),
                        ("isBusy".into(), json!(true)),
                        ("activeAction".into(), json!("update")),
                    ])),
                    form_values: None,
                })
            },
        );
        let patch = err_upd.patch_data.unwrap();
        assert_eq!(patch["isBusy"], json!(false));
        assert_eq!(patch["activeAction"], json!(""));
        assert_eq!(patch["hasRepoError"], json!(true));
    }

    #[test]
    fn relative_path_resolution_handles_root_and_children() {
        assert_eq!(relative_to_root("/repo/app", "/repo/app"), "");
        assert_eq!(
            relative_to_root("/repo/app", "/repo/app/src/main.rs"),
            "src/main.rs"
        );
    }

    #[test]
    fn mock_host_verifies_svn_decoration_and_menu_end_to_end() {
        let status_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<status><target path=".">
  <entry path="README.md"><wc-status item="modified" props="none" revision="10"/></entry>
  <entry path="sub/file.txt"><wc-status item="conflicted" props="none"/></entry>
</target></status>"#;

        let res = mock_host::with_mock(
            move |op, _| match op {
                "process.exec" => Ok(json!({
                    "notFound": false,
                    "executable": "svn",
                    "exitCode": 0,
                    "stdout": status_xml,
                    "stderr": "",
                    "timedOut": false,
                    "truncated": false
                })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                decorate_directory(&PluginDecorateDirectoryRequest {
                    directory_path: "/repo".into(),
                    marker_root: "/repo".into(),
                    entry_names: vec!["README.md".into(), "sub".into()],
                    culture: "zh-CN".into(),
                    relative_directory: None,
                    platform: None,
                })
            },
        );
        assert_eq!(res.items["README.md"].text, "M");
        assert_eq!(res.items["sub"].text, "C");
    }

    #[test]
    fn mock_host_handles_windows_paths_and_drive_roots() {
        let status_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<status><target path=".">
  <entry path="src/main.rs"><wc-status item="modified" props="none" revision="12"/></entry>
  <entry path="sub/conflict.txt"><wc-status item="conflicted" props="none"/></entry>
</target></status>"#;

        let res = mock_host::with_mock(
            move |op, req| match op {
                "path.info" => {
                    let p = req["path"].as_str().unwrap_or("");
                    let norm = p.replace('/', "\\");
                    let name = norm.trim_end_matches('\\').rsplit('\\').next().unwrap_or("").to_string();
                    Ok(json!({
                        "normalized": norm,
                        "fileName": name,
                        "directory": "C:\\Repo",
                        "root": "C:\\",
                        "isRoot": norm.eq_ignore_ascii_case("C:\\"),
                        "isAbsolute": true,
                        "separator": "\\",
                        "caseInsensitive": true,
                        "platform": "windows"
                    }))
                }
                "path.relative" => {
                    let r = req["root"].as_str().unwrap_or("").replace('\\', "/").trim_end_matches('/').to_lowercase();
                    let p = req["path"].as_str().unwrap_or("").replace('\\', "/").trim_end_matches('/').to_string();
                    let pl = p.to_lowercase();
                    let prefix = format!("{r}/");
                    if pl == r {
                        Ok(json!({ "relativePath": "", "isWithinRoot": true }))
                    } else if pl.starts_with(&prefix) {
                        Ok(json!({ "relativePath": p[prefix.len()..].to_string(), "isWithinRoot": true }))
                    } else {
                        Ok(json!({ "relativePath": p, "isWithinRoot": false }))
                    }
                }
                "path.equals" => {
                    let l = req["left"].as_str().unwrap_or("").replace('/', "\\").trim_end_matches('\\').to_lowercase();
                    let r = req["right"].as_str().unwrap_or("").replace('/', "\\").trim_end_matches('\\').to_lowercase();
                    Ok(json!({ "equal": l == r }))
                }
                "process.exec" => Ok(json!({
                    "notFound": false,
                    "executable": "svn",
                    "exitCode": 0,
                    "stdout": status_xml,
                    "stderr": "",
                    "timedOut": false,
                    "truncated": false
                })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                assert_eq!(folder_name(r"C:\Projects\MyRepo\"), "MyRepo");
                assert_eq!(relative_to_root(r"C:\Projects\MyRepo", r"c:\projects\myrepo\src\main.rs"), "src/main.rs");
                assert!(host_paths_equal(r"C:\Projects\MyRepo\", r"c:/projects/myrepo"));
                assert!(svn_missing_help_text().contains("TortoiseSVN"));
                decorate_directory(&PluginDecorateDirectoryRequest {
                    directory_path: r"c:\projects\myrepo\src".into(),
                    marker_root: r"C:\Projects\MyRepo".into(),
                    entry_names: vec!["main.rs".into()],
                    culture: "zh-CN".into(),
                    relative_directory: Some("src".into()),
                    platform: Some("windows".into()),
                })
            },
        );
        assert_eq!(res.items["main.rs"].text, "M");
    }
}
