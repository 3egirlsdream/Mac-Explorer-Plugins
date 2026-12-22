mod detector;
mod models;
mod preflight;
mod runner;
mod ui_workspace;

use detector::{detect_project, resolve_project_from_selection};
use macexplorer_plugin_sdk::*;
use models::{
    ensure_project_tracked, load_default_timeout, load_managed_projects, DependencyStatus,
    RunMode,
};
use preflight::{check_dependencies, first_blocking_missing};
use runner::{execute_project, preview_command_line};
use serde_json::json;
use std::collections::BTreeMap;

export_plugin!(handle);

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "sidebar_badge" => {
            let _req: PluginSidebarBadgeRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            serde_json::to_vec(&compute_sidebar_badge()).map_err(|e| e.to_string())
        }
        "load_menu" => {
            let req: PluginDynamicMenuRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            serde_json::to_vec(&load_dynamic_menu(&req)).map_err(|e| e.to_string())
        }
        "invoke_menu" => {
            let req: PluginMenuInvokeRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            serde_json::to_vec(&invoke_dynamic_menu(&req)).map_err(|e| e.to_string())
        }
        "open_surface" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let surface = ui_workspace::open_workspace(&req)?;
            serde_json::to_vec(&surface).map_err(|e| e.to_string())
        }
        "surface_event" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let upd = match ui_workspace::handle_surface_event(&req) {
                Ok(u) => u,
                Err(msg) => SurfaceV2Patch::new()
                    .set("isBusy", json!(false))
                    .set("activeAction", json!(""))
                    .toast(format!("操作失败：{msg}"), "danger")
                    .build(),
            };
            serde_json::to_vec(&upd).map_err(|e| e.to_string())
        }
        "prepare" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let prep = prepare_command(&inv)?;
            serde_json::to_vec(&prep).map_err(|e| e.to_string())
        }
        "execute" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| e.to_string())?;
            let res = execute_command(&inv)?;
            serde_json::to_vec(&res).map_err(|e| e.to_string())
        }
        _ => Err(format!("Unsupported action: {action}")),
    }
}

// ── Extension 1: Sidebar Badge ───────────────────────────────────────────────

fn compute_sidebar_badge() -> PluginSidebarBadgeResult {
    let running = runner::list_managed_jobs(false)
        .into_iter()
        .filter(|j| j.running)
        .count() as i32;
    if running > 0 {
        return PluginSidebarBadgeResult {
            count: running,
            tooltip: Some(format!("{running} 个开发项目正在后台运行")),
        };
    }
    let projects = load_managed_projects();
    let issue_count = projects
        .iter()
        .filter(|p| matches!(p.last_status.as_deref(), Some("missing") | Some("error")))
        .count() as i32;
    PluginSidebarBadgeResult {
        count: issue_count,
        tooltip: if issue_count > 0 {
            Some(format!("{issue_count} 个开发项目存在依赖缺失或上次启动失败"))
        } else {
            None
        },
    }
}

// ── Extension 2: Dynamic Context Menus ───────────────────────────────────────

fn load_dynamic_menu(req: &PluginDynamicMenuRequest) -> PluginDynamicMenuResult {
    let root = req
        .marker_root
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&req.directory_path);
    let profile = detect_project(root, None, false);

    let mut ws_payload = BTreeMap::new();
    ws_payload.insert("projectRoot".into(), json!(profile.root));

    let label_suffix = format!("（{}）", profile.framework_label);

    let items = vec![
        PluginDynamicMenuItem {
            id: "direct_run".into(),
            label: format!("直接启动{label_suffix}"),
            icon: Some("code".into()),
            enabled: true,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem {
            id: "rebuild_run".into(),
            label: format!("重新编译并启动{label_suffix}"),
            icon: Some("convert".into()),
            enabled: true,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem {
            id: "build_only".into(),
            label: "仅编译 / 构建".into(),
            icon: Some("options".into()),
            enabled: true,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem {
            id: "check_deps".into(),
            label: "检测底层依赖环境".into(),
            icon: Some("check".into()),
            enabled: true,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem::sep(),
        PluginDynamicMenuItem {
            id: "copy_launch_cmd".into(),
            label: "复制启动命令并在终端打开".into(),
            icon: Some("terminal".into()),
            enabled: true,
            kind: "action".into(),
            ..Default::default()
        },
        PluginDynamicMenuItem {
            id: "open_workspace".into(),
            label: "在开发启动器工作区中打开".into(),
            icon: Some("apps".into()),
            enabled: true,
            kind: "open_surface_tab".into(),
            surface_id: Some(ui_workspace::SURFACE_ID.into()),
            payload: Some(ws_payload),
            ..Default::default()
        },
    ];

    PluginDynamicMenuResult { items }
}

fn invoke_dynamic_menu(req: &PluginMenuInvokeRequest) -> PluginMenuInvokeResult {
    let root = req
        .marker_root
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&req.directory_path);
    let managed = ensure_project_tracked(root);
    let profile = detect_project(root, managed.preferred_ecosystem.as_deref(), true);
    let target = managed
        .selected_target
        .clone()
        .filter(|t| profile.targets.iter().any(|x| x.id == *t))
        .unwrap_or_else(|| profile.default_target_id());

    match req.item_id.as_str() {
        "direct_run" | "rebuild_run" | "build_only" => {
            let mode = RunMode::from_id(&req.item_id).unwrap_or(RunMode::DirectRun);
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
            let msg = if let Some(ref diag) = outcome.diagnostic {
                format!("{}：{}", diag.title, diag.reason)
            } else {
                outcome.summary.clone()
            };
            PluginMenuInvokeResult {
                ok: outcome.ok,
                message: Some(msg),
                notify_surface_ids: Some(vec![ui_workspace::SURFACE_ID.into()]),
                ..Default::default()
            }
        }
        "check_deps" => {
            let deps = check_dependencies(&profile, RunMode::DirectRun, &target, &managed.build_config);
            if let Some(missing) = first_blocking_missing(&deps) {
                PluginMenuInvokeResult {
                    ok: false,
                    message: Some(format!("缺少依赖 [{}]：{}", missing.name, missing.detail)),
                    ..Default::default()
                }
            } else {
                let ok_list: Vec<String> = deps
                    .iter()
                    .filter(|d| d.status == DependencyStatus::Ok)
                    .map(|d| format!("{} ({})", d.name, d.detail))
                    .collect();
                PluginMenuInvokeResult {
                    ok: true,
                    message: Some(format!("环境依赖正常：{}", ok_list.join("；"))),
                    ..Default::default()
                }
            }
        }
        "copy_launch_cmd" => {
            let work_dir = profile.resolve_work_dir(&target);
            let cmd = preview_command_line(
                &profile,
                RunMode::DirectRun,
                &target,
                &managed.build_config,
                &managed.extra_args,
                false,
            );
            PluginMenuInvokeResult {
                ok: true,
                message: Some(format!("已复制命令并在执行目录打开终端：{cmd}")),
                host_actions: Some(vec![
                    PluginHostAction::copy_text(cmd),
                    PluginHostAction::open_terminal(work_dir),
                ]),
                ..Default::default()
            }
        }
        _ => PluginMenuInvokeResult {
            ok: false,
            message: Some(format!("未知菜单项：{}", req.item_id)),
            ..Default::default()
        },
    }
}

// ── Extension 3: Right-Click Classic Commands (`.csproj`, `.sln`, folders) ──

fn prepare_command(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    if inv.command_id == "open-in-launcher" {
        let mut payload = BTreeMap::new();
        if let Some(first) = inv.files.first() {
            let (root, target) = resolve_project_from_selection(&first.path, first.is_directory);
            payload.insert("projectRoot".into(), json!(root));
            if let Some(t) = target {
                payload.insert("target".into(), json!(t));
            }
        }
        let dummy = PluginSurfaceV2EventRequest {
            surface_version: A2UI_VERSION,
            invocation: inv.clone(),
            surface_id: ui_workspace::SURFACE_ID.into(),
            action_id: "open_surface".into(),
            node_id: None,
            event_type: None,
            payload: Some(payload),
            data_model: None,
            form_values: None,
        };
        let surface = ui_workspace::open_workspace(&dummy)?;
        return Ok(PluginPreparation::with_surface_v2(surface));
    }

    // `quick-launch` and `rebuild-launch` execute directly with zero extra modal friction
    Ok(PluginPreparation::default())
}

fn execute_command(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let first = inv
        .files
        .first()
        .ok_or_else(|| "请先选择一个项目文件或目录。".to_string())?;
    let (root, file_target) = resolve_project_from_selection(&first.path, first.is_directory);
    let managed = ensure_project_tracked(&root);
    let profile = detect_project(&root, managed.preferred_ecosystem.as_deref(), true);
    let target = file_target
        .or_else(|| managed.selected_target.clone())
        .unwrap_or_else(|| profile.default_target_id());

    let mode = if inv.command_id == "rebuild-launch" {
        RunMode::RebuildAndRun
    } else {
        RunMode::DirectRun
    };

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

    let mut items = vec![
        PluginResultItem {
            label: "项目与生态".into(),
            value: format!("{} · {}", profile.name, profile.framework_label),
            copyable: false,
        },
        PluginResultItem {
            label: "执行目录".into(),
            value: outcome.work_dir.clone(),
            copyable: true,
        },
        PluginResultItem {
            label: "执行命令".into(),
            value: outcome.command_display.clone(),
            copyable: true,
        },
        PluginResultItem {
            label: "执行结果".into(),
            value: outcome.summary.clone(),
            copyable: false,
        },
    ];

    if let Some(ref diag) = outcome.diagnostic {
        items.push(PluginResultItem {
            label: "原因诊断".into(),
            value: format!("{} — {}", diag.title, diag.reason),
            copyable: true,
        });
        if let Some(ref fix) = diag.fix_command {
            items.push(PluginResultItem {
                label: "建议修复命令".into(),
                value: fix.clone(),
                copyable: true,
            });
        }
    }

    let output_snippet = outcome.combined_output();
    items.push(PluginResultItem {
        label: "输出日志".into(),
        value: output_snippet.clone(),
        copyable: true,
    });

    Ok(PluginResult {
        outputs: Vec::new(),
        warnings: if outcome.ok {
            Vec::new()
        } else {
            vec![outcome.summary.clone()]
        },
        notification: Some(outcome.summary.clone()),
        result_view: Some(PluginResultViewSchema {
            title: format!("{} · {}", profile.name, mode.label()),
            summary: Some(outcome.summary),
            items,
            copy_all_text: Some(output_snippet),
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Ecosystem, LaunchTarget, ProjectProfile};

    fn mock_fs_entry(name: &str, is_dir: bool) -> serde_json::Value {
        json!({ "name": name, "isDirectory": is_dir, "size": 0 })
    }

    #[test]
    fn detects_dotnet_solution_and_runs_direct_vs_rebuild() {
        let dir = "/Users/dev/MyCSharpApp";
        let outcome = mock_host::with_mock(
            move |op, req| match op {
                "fs.list" => Ok(json!({
                    "entries": [
                        mock_fs_entry("MyApp.sln", false),
                        mock_fs_entry("MyApp.csproj", false),
                        mock_fs_entry("App.axaml", false),
                        mock_fs_entry("bin", true),
                        mock_fs_entry("obj", true),
                    ]
                })),
                "fs.stat" => {
                    let p = req["path"].as_str().unwrap_or("");
                    if p.ends_with("obj/project.assets.json") {
                        Ok(json!({ "exists": true, "isDirectory": false, "size": 100 }))
                    } else if p.ends_with("/bin/Debug") || p.ends_with("/bin/Release") {
                        Ok(json!({ "exists": true, "isDirectory": true, "size": 0 }))
                    } else {
                        Ok(json!({ "exists": false, "isDirectory": false, "size": 0 }))
                    }
                }
                "process.exec" => {
                    let args: Vec<&str> = req["args"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|v| v.as_str())
                        .collect();
                    assert_eq!(req["executable"], "dotnet");
                    assert_eq!(req["executableSettingKey"], "dotnetPath");
                    if args == ["--list-sdks"] {
                        Ok(json!({ "notFound": false, "executable": "dotnet", "exitCode": 0, "stdout": "10.0.100 [/Users/dev/.dotnet/sdk]\n", "stderr": "", "timedOut": false, "truncated": false }))
                    } else if args.first() == Some(&"sln") {
                        Ok(json!({ "notFound": false, "executable": "dotnet", "exitCode": 0, "stdout": "Project(s)\n----------\nMyApp.csproj\n", "stderr": "", "timedOut": false, "truncated": false }))
                    } else {
                        Ok(json!({ "notFound": false, "executable": "dotnet", "exitCode": 0, "stdout": "Hello Avalonia!\n", "stderr": "", "timedOut": false, "truncated": false }))
                    }
                }
                _ => Ok(json!({})),
            },
            || {
                let profile = detect_project(dir, None, true);
                assert_eq!(profile.ecosystem, Ecosystem::DotNet);
                assert_eq!(profile.framework_label, "Avalonia / .NET");
                assert_eq!(profile.targets[0].id, "MyApp.csproj");

                let direct = execute_project(&profile, RunMode::DirectRun, "MyApp.csproj", "Debug", "", false, 60);
                assert!(direct.ok);
                assert_eq!(direct.work_dir, dir);
                assert_eq!(direct.command_display, "dotnet run --no-build -c Debug");

                let rebuild = execute_project(&profile, RunMode::RebuildAndRun, "MyApp.csproj", "Release", "--port 8080", true, 60);
                assert!(rebuild.ok);
                assert!(rebuild.command_display.contains("dotnet build -c Release --no-incremental"));
                assert!(rebuild.command_display.contains("dotnet run --no-build -c Release -- --port 8080"));
                rebuild
            },
        );
        assert!(outcome.stdout.contains("Hello Avalonia!"));
    }

    #[test]
    fn fails_fast_when_dotnet_not_built_for_direct_run() {
        let outcome = mock_host::with_mock(
            |op, req| match op {
                "fs.stat" => Ok(json!({ "exists": false, "isDirectory": false, "size": 0 })),
                "process.exec" => {
                    assert_eq!(req["executable"], "dotnet");
                    Ok(json!({ "notFound": false, "executable": "dotnet", "exitCode": 0, "stdout": "10.0.100 [/sdk]\n", "stderr": "", "timedOut": false, "truncated": false }))
                }
                _ => Ok(json!({})),
            },
            || {
                let profile = ProjectProfile {
                    root: "/repo/app".into(),
                    name: "app".into(),
                    ecosystem: Ecosystem::DotNet,
                    framework_label: "C# / .NET".into(),
                    package_manager: Some("dotnet".into()),
                    detected_ecosystems: vec![Ecosystem::DotNet],
                    targets: vec![LaunchTarget { id: "app.csproj".into(), label: "app".into(), detail: "app.csproj".into(), work_dir: "/repo/app".into(), project_file: None }],
                    marker_files: vec!["app.csproj".into()],
                };
                execute_project(&profile, RunMode::DirectRun, "app.csproj", "Debug", "", false, 60)
            },
        );
        assert!(!outcome.ok);
        assert_eq!(outcome.stage, "启动前依赖检测");
        let diag = outcome.diagnostic.expect("should produce diagnostic");
        assert!(diag.suggest_rebuild);
        assert!(diag.reason.contains("obj/project.assets.json"));
    }

    #[test]
    fn fails_fast_with_install_hint_when_sdk_missing() {
        let outcome = mock_host::with_mock(
            |op, _| match op {
                "process.exec" => Ok(json!({
                    "notFound": true,
                    "executable": "dotnet",
                    "exitCode": -1,
                    "stdout": "",
                    "stderr": "Executable not found",
                    "timedOut": false,
                    "truncated": false
                })),
                _ => Ok(json!({})),
            },
            || {
                let profile = ProjectProfile {
                    root: "/repo/app".into(),
                    name: "app".into(),
                    ecosystem: Ecosystem::DotNet,
                    framework_label: "C# / .NET".into(),
                    package_manager: Some("dotnet".into()),
                    detected_ecosystems: vec![Ecosystem::DotNet],
                    targets: vec![LaunchTarget { id: "app.csproj".into(), label: "app".into(), detail: "app.csproj".into(), work_dir: "/repo/app".into(), project_file: None }],
                    marker_files: vec!["app.csproj".into()],
                };
                execute_project(&profile, RunMode::RebuildAndRun, "app.csproj", "Debug", "", false, 60)
            },
        );
        assert!(!outcome.ok);
        let diag = outcome.diagnostic.expect("missing sdk diagnostic");
        assert!(diag.suggest_settings);
        assert_eq!(diag.fix_command.as_deref(), Some("brew install --cask dotnet-sdk"));
    }

    #[test]
    fn detects_missing_node_modules_and_docker_daemon_stopped() {
        // Case 1: JS missing node_modules
        let js_out = mock_host::with_mock(
            |op, _| match op {
                "fs.list" => Ok(json!({
                    "entries": [
                        mock_fs_entry("package.json", false),
                        mock_fs_entry("pnpm-lock.yaml", false),
                        mock_fs_entry("vite.config.ts", false),
                    ]
                })),
                "fs.stat" => Ok(json!({ "exists": false, "isDirectory": false, "size": 0 })),
                "process.exec" => Ok(json!({ "notFound": false, "executable": "pnpm", "exitCode": 0, "stdout": "9.12.0\n", "stderr": "", "timedOut": false, "truncated": false })),
                _ => Ok(json!({})),
            },
            || {
                let profile = detect_project("/repo/web", None, false);
                assert_eq!(profile.ecosystem, Ecosystem::JavaScript);
                assert_eq!(profile.framework_label, "Vite (pnpm)");
                execute_project(&profile, RunMode::DirectRun, "dev", "Debug", "", false, 60)
            },
        );
        assert!(!js_out.ok);
        let js_diag = js_out.diagnostic.unwrap();
        assert!(js_diag.suggest_install_deps);
        assert_eq!(js_diag.fix_command.as_deref(), Some("pnpm install"));

        // Case 2: Docker CLI exists, Daemon stopped
        let docker_out = mock_host::with_mock(
            |op, req| match op {
                "fs.list" => Ok(json!({
                    "entries": [mock_fs_entry("docker-compose.yml", false)]
                })),
                "process.exec" => {
                    let first = req["args"][0].as_str().unwrap_or("");
                    if first == "--version" {
                        Ok(json!({ "notFound": false, "executable": "docker", "exitCode": 0, "stdout": "Docker version 27.0\n", "stderr": "", "timedOut": false, "truncated": false }))
                    } else {
                        Ok(json!({ "notFound": false, "executable": "docker", "exitCode": 1, "stdout": "", "stderr": "Cannot connect to the Docker daemon", "timedOut": false, "truncated": false }))
                    }
                }
                _ => Ok(json!({})),
            },
            || {
                let profile = detect_project("/repo/infra", None, false);
                assert_eq!(profile.ecosystem, Ecosystem::Docker);
                execute_project(&profile, RunMode::DirectRun, "compose-up", "Debug", "", false, 60)
            },
        );
        assert!(!docker_out.ok);
        let d_diag = docker_out.diagnostic.unwrap();
        assert!(d_diag.reason.contains("Docker Desktop"));
    }

    #[test]
    fn diagnoses_netsdk1045_and_timeout_cleanly() {
        let profile = ProjectProfile {
            root: "/repo/app".into(),
            name: "app".into(),
            ecosystem: Ecosystem::DotNet,
            framework_label: "C# / .NET".into(),
            package_manager: Some("dotnet".into()),
            detected_ecosystems: vec![Ecosystem::DotNet],
            targets: vec![],
            marker_files: vec![],
        };

        let netsdk_res = ProcessExecResult {
            not_found: false,
            executable: "dotnet".into(),
            resolved_path: None,
            exit_code: 1,
            stdout: "error NETSDK1045: The current .NET SDK does not support targeting .NET 10.0.".into(),
            stderr: String::new(),
            timed_out: false,
            truncated: false,
        };
        let d1 = preflight::diagnose_failure(&profile, RunMode::RebuildAndRun, &netsdk_res, 120);
        assert!(d1.title.contains("NETSDK1045"));
        assert!(d1.suggest_settings);

        let timeout_res = ProcessExecResult {
            not_found: false,
            executable: "dotnet".into(),
            resolved_path: None,
            exit_code: -1,
            stdout: "Now listening on: http://localhost:5000".into(),
            stderr: String::new(),
            timed_out: true,
            truncated: false,
        };
        let d2 = preflight::diagnose_failure(&profile, RunMode::DirectRun, &timeout_res, 120);
        assert!(d2.title.contains("超时"));
        assert!(d2.suggest_terminal);
    }

    #[test]
    fn detects_all_mainstream_ecosystems_and_parses_targets() {
        // Rust cargo metadata
        let cargo_json = r#"{"packages":[{"name":"demo","targets":[{"name":"demo-cli","kind":["bin"]},{"name":"demo_lib","kind":["lib"]}]}]}"#;
        assert_eq!(detector::parse_cargo_bin_targets(cargo_json), vec!["demo-cli"]);

        // npm run scripts
        let npm_out = "Lifecycle scripts included in web@1.0.0:\n  start\n    vite\n\navailable via `npm run-script`:\n  dev\n    vite --port 3000\n  build\n    vite build\n";
        let scripts = detector::parse_npm_run_scripts(npm_out);
        assert!(scripts.contains(&"dev".to_string()));
        assert!(scripts.contains(&"build".to_string()));

        // CMake / Go / Java / Python / Swift / Flutter
        for (marker, expected) in [
            ("go.mod", Ecosystem::Go),
            ("pom.xml", Ecosystem::Java),
            ("build.gradle.kts", Ecosystem::Java),
            ("pyproject.toml", Ecosystem::Python),
            ("Package.swift", Ecosystem::Swift),
            ("CMakeLists.txt", Ecosystem::Cpp),
            ("Makefile", Ecosystem::Cpp),
        ] {
            let detected = mock_host::with_mock(
                move |op, _| match op {
                    "fs.list" => Ok(json!({ "entries": [mock_fs_entry(marker, false)] })),
                    "fs.stat" => Ok(json!({ "exists": false, "isDirectory": false, "size": 0 })),
                    _ => Ok(json!({})),
                },
                || detect_project("/repo/p", None, false),
            );
            assert_eq!(detected.ecosystem, expected, "marker={marker}");
        }
    }

    #[test]
    fn workspace_tree_has_three_panes_and_strict_manifest_whitelist() {
        let tree = ui_workspace::build_workspace_tree();
        assert_eq!(tree.node_type, "split_pane");
        assert_eq!(tree.children.as_ref().unwrap().len(), 3);

        // Verify plugin.json adheres strictly to official forbidden-command rules
        let manifest_raw = include_str!("../plugin.json");
        let manifest: serde_json::Value = serde_json::from_str(manifest_raw).unwrap();
        let allowed = manifest["allowedCommands"].as_array().unwrap();
        assert!(!allowed.is_empty() && allowed.len() <= 32);
        let forbidden = [
            "sh", "bash", "zsh", "fish", "csh", "tcsh", "dash", "ksh", "osascript",
            "python", "python3", "perl", "ruby", "node", "deno", "bun", "php",
            "sudo", "su", "doas", "env", "xargs", "eval", "exec", "open", "launchctl",
            "dscl", "security", "nohup",
        ];
        for item in allowed {
            let cmd = item.as_str().unwrap();
            assert!(!forbidden.contains(&cmd), "forbidden command found: {cmd}");
            assert!(!cmd.contains('/') && !cmd.contains('\\'));
        }

        // Verify context menu requiresMarkers stays within host/marketplace limit (<= 16)
        for menu in manifest["contributions"]["contextMenus"].as_array().unwrap() {
            let markers = menu["requiresMarkers"].as_array().unwrap();
            assert!(
                markers.len() <= 16,
                "requiresMarkers exceeds host limit of 16: {}",
                markers.len()
            );
        }
    }

    #[test]
    fn end_to_end_surface_and_right_click_command_flows() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(BTreeMap::<String, String>::new()));
        let store_clone = store.clone();

        mock_host::with_mock(
            move |op, req| match op {
                "storage.get" => {
                    let k = req["key"].as_str().unwrap_or("");
                    let val = store_clone.borrow().get(k).cloned();
                    Ok(json!({ "value": val }))
                }
                "storage.set" => {
                    let k = req["key"].as_str().unwrap_or("").to_string();
                    let v = req["value"].as_str().unwrap_or("").to_string();
                    store_clone.borrow_mut().insert(k, v);
                    Ok(json!({}))
                }
                "host.listAuthorizedDirectories" => Ok(json!({ "directories": [] })),
                "fs.list" => Ok(json!({
                    "entries": [
                        mock_fs_entry("Demo.csproj", false),
                        mock_fs_entry("Program.cs", false),
                    ]
                })),
                "fs.stat" => {
                    let p = req["path"].as_str().unwrap_or("");
                    if p.ends_with("obj/project.assets.json") || p.ends_with("/bin/Debug") || p.ends_with("/bin/Release") {
                        Ok(json!({ "exists": true, "isDirectory": !p.ends_with(".json"), "size": 10 }))
                    } else {
                        Ok(json!({ "exists": false, "isDirectory": false, "size": 0 }))
                    }
                }
                "process.exec" => {
                    let args: Vec<&str> = req["args"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|v| v.as_str())
                        .collect();
                    if args == ["--list-sdks"] {
                        Ok(json!({ "notFound": false, "executable": "dotnet", "exitCode": 0, "stdout": "10.0.100 [/sdk]\n", "stderr": "", "timedOut": false, "truncated": false }))
                    } else {
                        Ok(json!({ "notFound": false, "executable": "dotnet", "exitCode": 0, "stdout": "App started!\n", "stderr": "", "timedOut": false, "truncated": false }))
                    }
                }
                _ => Ok(json!({})),
            },
            || {
                // 1. Open workspace via open_surface with a projectRoot payload
                let mut payload = BTreeMap::new();
                payload.insert("projectRoot".into(), json!("/Users/dev/DemoApp"));
                let open_req = PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: PluginInvocation {
                        invocation_id: "inv1".into(),
                        command_id: String::new(),
                        files: vec![],
                        work_directory: "/work".into(),
                        parameters: None,
                        culture: "zh-CN".into(),
                    },
                    surface_id: ui_workspace::SURFACE_ID.into(),
                    action_id: "open_surface".into(),
                    node_id: None,
                    event_type: None,
                    payload: Some(payload),
                    data_model: None,
                    form_values: None,
                };
                let surface = ui_workspace::open_workspace(&open_req).unwrap();
                assert_eq!(surface.a2_ui_version, A2UI_VERSION);
                let send_keys = surface.send_data_keys.as_ref().expect("send_data_keys must be set");
                assert!(!send_keys.contains(&"outputText".to_string()));
                assert_eq!(surface.data_model.as_ref().unwrap()["selectedProjectName"], json!("DemoApp"));

                // 2. Trigger run_rebuild surface_event
                let mut dm = BTreeMap::new();
                dm.insert("selectedProjectRoot".into(), json!("/Users/dev/DemoApp"));
                dm.insert("buildConfig".into(), json!("Debug"));
                dm.insert("commandPreview".into(), json!("dotnet run --no-build -c Debug --project Demo.csproj"));
                let run_req = PluginSurfaceV2EventRequest {
                    action_id: "run_rebuild".into(),
                    payload: None,
                    data_model: Some(dm.clone()),
                    ..open_req.clone()
                };
                let upd = ui_workspace::handle_surface_event(&run_req).unwrap();
                let patch = upd.patch_data.unwrap();
                assert_eq!(patch["outputStatusTone"], json!("success"));
                assert!(patch["outputText"].as_str().unwrap().contains("App started!"));

                // 3. Trigger launch_in_terminal -> copy_text + open_terminal host actions
                let term_req = PluginSurfaceV2EventRequest {
                    action_id: "launch_in_terminal".into(),
                    payload: None,
                    data_model: Some(dm),
                    ..open_req
                };
                let term_upd = ui_workspace::handle_surface_event(&term_req).unwrap();
                let actions = term_upd.host_actions.unwrap();
                assert!(actions.iter().any(|a| a.action_type == "open_terminal"));
                assert!(actions.iter().any(|a| a.action_type == "copy_text"));

                // 4. Right-click `.csproj` command execution
                let inv = PluginInvocation {
                    invocation_id: "inv2".into(),
                    command_id: "rebuild-launch".into(),
                    files: vec![PluginFile {
                        path: "/Users/dev/DemoApp/Demo.csproj".into(),
                        source: "local".into(),
                        is_directory: false,
                        virtual_path: None,
                        file_name: Some("Demo.csproj".into()),
                    }],
                    work_directory: "/work".into(),
                    parameters: None,
                    culture: "zh-CN".into(),
                };
                let res = execute_command(&inv).unwrap();
                assert!(res.warnings.is_empty());
                assert!(res.result_view.unwrap().title.contains("DemoApp"));

                // 5. Dynamic context menu load + check_deps
                let menu = load_dynamic_menu(&PluginDynamicMenuRequest {
                    menu_id: "dev-launcher-menu".into(),
                    scope: "background".into(),
                    directory_path: "/Users/dev/DemoApp".into(),
                    marker_root: Some("/Users/dev/DemoApp".into()),
                    files: vec![],
                    culture: "zh-CN".into(),
                    relative_directory: None,
                    platform: None,
                });
                assert!(menu.items.iter().any(|i| i.id == "direct_run"));
                assert!(menu.items.iter().any(|i| i.id == "rebuild_run"));

                let dep_res = invoke_dynamic_menu(&PluginMenuInvokeRequest {
                    menu_id: "dev-launcher-menu".into(),
                    item_id: "check_deps".into(),
                    directory_path: "/Users/dev/DemoApp".into(),
                    marker_root: Some("/Users/dev/DemoApp".into()),
                    files: vec![],
                    payload: None,
                    culture: "zh-CN".into(),
                    relative_directory: None,
                    platform: None,
                });
                assert!(dep_res.ok);
            },
        );
    }

    #[test]
    fn checks_python_java_flutter_and_cmake_missing_dependencies() {
        // Python missing uv explains sandbox rule cleanly
        let py_out = mock_host::with_mock(
            |op, _| match op {
                "fs.list" => Ok(json!({ "entries": [mock_fs_entry("pyproject.toml", false), mock_fs_entry("main.py", false)] })),
                "fs.stat" => Ok(json!({ "exists": false, "isDirectory": false, "size": 0 })),
                "process.exec" => Ok(json!({ "notFound": true, "executable": "uv", "exitCode": -1, "stdout": "", "stderr": "", "timedOut": false, "truncated": false })),
                _ => Ok(json!({})),
            },
            || {
                let p = detect_project("/repo/pyapp", None, false);
                execute_project(&p, RunMode::DirectRun, "main.py", "Debug", "", false, 60)
            },
        );
        assert!(!py_out.ok);
        let py_diag = py_out.diagnostic.unwrap();
        assert!(py_diag.reason.contains("python3"));
        assert_eq!(py_diag.fix_command.as_deref(), Some("brew install uv"));

        // Java has mvn + java, but missing javac (JRE-only)
        let java_out = mock_host::with_mock(
            |op, req| match op {
                "fs.list" => Ok(json!({ "entries": [mock_fs_entry("pom.xml", false)] })),
                "process.exec" => {
                    let exe = req["executable"].as_str().unwrap_or("");
                    if exe == "javac" {
                        Ok(json!({ "notFound": true, "executable": "javac", "exitCode": -1, "stdout": "", "stderr": "", "timedOut": false, "truncated": false }))
                    } else {
                        Ok(json!({ "notFound": false, "executable": exe, "exitCode": 0, "stdout": "ok\n", "stderr": "", "timedOut": false, "truncated": false }))
                    }
                }
                _ => Ok(json!({})),
            },
            || {
                let p = detect_project("/repo/spring", None, false);
                execute_project(&p, RunMode::BuildOnly, "spring-boot:run", "Debug", "", false, 60)
            },
        );
        assert!(!java_out.ok);
        assert!(java_out.summary.contains("javac"));

        // Flutter missing .dart_tool/package_config.json on DirectRun
        let flutter_out = mock_host::with_mock(
            |op, _| match op {
                "fs.list" => Ok(json!({ "entries": [mock_fs_entry("pubspec.yaml", false), mock_fs_entry("macos", true)] })),
                "fs.stat" => Ok(json!({ "exists": false, "isDirectory": false, "size": 0 })),
                "process.exec" => Ok(json!({ "notFound": false, "executable": "flutter", "exitCode": 0, "stdout": "Flutter 3.24.0\n", "stderr": "", "timedOut": false, "truncated": false })),
                _ => Ok(json!({})),
            },
            || {
                let p = detect_project("/repo/flapp", None, false);
                assert_eq!(p.ecosystem, Ecosystem::Flutter);
                execute_project(&p, RunMode::DirectRun, "macos", "Debug", "", false, 60)
            },
        );
        assert!(!flutter_out.ok);
        assert_eq!(flutter_out.diagnostic.unwrap().fix_command.as_deref(), Some("flutter pub get"));

        // CMake auto-configures when build/ does not exist
        let cmake_cmd = mock_host::with_mock(
            |op, _| match op {
                "fs.list" => Ok(json!({ "entries": [mock_fs_entry("CMakeLists.txt", false)] })),
                "fs.stat" => Ok(json!({ "exists": false, "isDirectory": false, "size": 0 })),
                _ => Ok(json!({})),
            },
            || {
                let p = detect_project("/repo/cpp", None, false);
                preview_command_line(&p, RunMode::DirectRun, "cmake-build", "Debug", "", false)
            },
        );
        assert!(cmake_cmd.contains("cmake -B build -DCMAKE_BUILD_TYPE=Debug"));
        assert!(cmake_cmd.contains("cmake --build build"));
    }

    #[test]
    fn auto_discovers_dotnet_under_user_home_when_gui_path_misses_it() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let store = Rc::new(RefCell::new(BTreeMap::<String, String>::new()));
        let s1 = store.clone();

        let deps = mock_host::with_mock(
            move |op, req| match op {
                "storage.get" => {
                    let k = req["key"].as_str().unwrap_or("");
                    Ok(json!({ "value": s1.borrow().get(k).cloned() }))
                }
                "storage.set" => {
                    let k = req["key"].as_str().unwrap_or("").to_string();
                    let v = req["value"].as_str().unwrap_or("").to_string();
                    s1.borrow_mut().insert(k, v);
                    Ok(json!({}))
                }
                "storage.delete" => {
                    let k = req["key"].as_str().unwrap_or("");
                    s1.borrow_mut().remove(k);
                    Ok(json!({}))
                }
                "host.listAuthorizedDirectories" => Ok(json!({ "directories": [] })),
                "process.exec" => {
                    // Simulate macOS GUI PATH missing dotnet, but `~/.dotnet/dotnet` working!
                    let configured = s1.borrow().get("settings:dotnetPath").cloned();
                    if configured.as_deref() == Some("/Users/alice/.dotnet/dotnet") {
                        Ok(json!({
                            "notFound": false,
                            "executable": "dotnet",
                            "resolvedPath": "/Users/alice/.dotnet/dotnet",
                            "exitCode": 0,
                            "stdout": "10.0.100 [/Users/alice/.dotnet/sdk]\n",
                            "stderr": "",
                            "timedOut": false,
                            "truncated": false
                        }))
                    } else {
                        Ok(json!({
                            "notFound": true,
                            "executable": "dotnet",
                            "exitCode": -1,
                            "stdout": "",
                            "stderr": "not found",
                            "timedOut": false,
                            "truncated": false
                        }))
                    }
                }
                _ => Ok(json!({})),
            },
            || {
                let profile = ProjectProfile {
                    root: "/Users/alice/Documents/FKFinder".into(),
                    name: "FKFinder".into(),
                    ecosystem: Ecosystem::DotNet,
                    framework_label: "Avalonia / .NET".into(),
                    package_manager: Some("dotnet".into()),
                    detected_ecosystems: vec![Ecosystem::DotNet],
                    targets: vec![LaunchTarget {
                        id: "MacExplorer.csproj".into(),
                        label: "MacExplorer".into(),
                        detail: "MacExplorer.csproj".into(),
                        work_dir: "/Users/alice/Documents/FKFinder".into(),
                        project_file: None,
                    }],
                    marker_files: vec!["MacExplorer.csproj".into()],
                };
                check_dependencies(&profile, RunMode::RebuildAndRun, "MacExplorer.csproj", "Debug")
            },
        );

        assert_eq!(deps[0].status, DependencyStatus::Ok);
        assert!(deps[0].detail.contains("10.0.100"));
        assert_eq!(
            store.borrow().get("settings:dotnetPath").map(|s| s.as_str()),
            Some("/Users/alice/.dotnet/dotnet")
        );
    }

    #[test]
    fn resolves_exact_subdir_workdir_for_solution_and_scans_parent_folder() {
        let (sln_cwd, scanned) = mock_host::with_mock(
            |op, req| match op {
                "fs.list" => {
                    let p = req["path"].as_str().unwrap_or("");
                    match p {
                        "/Users/dev/Projects" => Ok(json!({
                            "entries": [
                                mock_fs_entry("MySolution", true),
                                mock_fs_entry("WebApp", true),
                                mock_fs_entry("RustWorker", true),
                                mock_fs_entry("node_modules", true),
                            ]
                        })),
                        "/Users/dev/Projects/MySolution" => Ok(json!({
                            "entries": [
                                mock_fs_entry("MySolution.sln", false),
                                mock_fs_entry("src", true),
                            ]
                        })),
                        "/Users/dev/Projects/MySolution/src" => Ok(json!({
                            "entries": [mock_fs_entry("WebApi", true)]
                        })),
                        "/Users/dev/Projects/MySolution/src/WebApi" => Ok(json!({
                            "entries": [mock_fs_entry("WebApi.csproj", false)]
                        })),
                        "/Users/dev/Projects/WebApp" => Ok(json!({
                            "entries": [
                                mock_fs_entry("package.json", false),
                                mock_fs_entry("vite.config.ts", false),
                            ]
                        })),
                        "/Users/dev/Projects/RustWorker" => Ok(json!({
                            "entries": [mock_fs_entry("Cargo.toml", false)]
                        })),
                        _ => Ok(json!({ "entries": [] })),
                    }
                }
                "fs.stat" => Ok(json!({ "exists": false, "isDirectory": false, "size": 0 })),
                _ => Ok(json!({})),
            },
            || {
                let scanned = detector::scan_dev_projects("/Users/dev/Projects", 3, false);
                let sln_profile = detect_project("/Users/dev/Projects/MySolution", None, false);
                assert_eq!(sln_profile.targets[0].id, "src/WebApi/WebApi.csproj");
                assert_eq!(
                    sln_profile.targets[0].work_dir,
                    "/Users/dev/Projects/MySolution/src/WebApi"
                );
                let steps = runner::plan_execution_steps(
                    &sln_profile,
                    RunMode::DirectRun,
                    "src/WebApi/WebApi.csproj",
                    "Debug",
                    "",
                    false,
                );
                assert_eq!(steps[0].1.cwd, "/Users/dev/Projects/MySolution/src/WebApi");
                assert_eq!(steps[0].1.display_command(), "dotnet run --no-build -c Debug");
                (steps[0].1.cwd.clone(), scanned)
            },
        );

        assert_eq!(sln_cwd, "/Users/dev/Projects/MySolution/src/WebApi");
        assert_eq!(scanned.len(), 3);
        let names: Vec<&str> = scanned.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"MySolution"));
        assert!(names.contains(&"WebApp"));
        assert!(names.contains(&"RustWorker"));
    }

    #[test]
    fn retries_dotnet_run_with_no_launch_profile_when_launch_settings_exe_missing() {
        let outcome = mock_host::with_mock(
            |op, req| match op {
                "fs.stat" => Ok(json!({ "exists": true, "isDirectory": !req["path"].as_str().unwrap_or("").ends_with(".json"), "size": 10 })),
                "process.spawn" => {
                    let args: Vec<&str> = req["args"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|v| v.as_str())
                        .collect();
                    if args.contains(&"--no-launch-profile") {
                        Ok(json!({
                            "notFound": false,
                            "jobId": "job-retry",
                            "pid": 2002,
                            "executable": "dotnet",
                            "cwd": "/Users/dev/FKFinder",
                            "label": "FKFinder",
                            "running": true,
                            "output": "Started directly without stale launchSettings!\n",
                            "stderr": ""
                        }))
                    } else {
                        Ok(json!({
                            "notFound": false,
                            "jobId": "job-fail",
                            "pid": 2001,
                            "executable": "dotnet",
                            "cwd": "/Users/dev/FKFinder",
                            "label": "FKFinder",
                            "running": false,
                            "exitCode": 1,
                            "output": "Unhandled exception: An error occurred trying to start process 'bin/Debug/net10.0/osx-arm64/Mac Explorer.app/Contents/MacOS/MacExplorer' with working directory '/Users/dev/FKFinder'. No such file or directory",
                            "stderr": ""
                        }))
                    }
                }
                "process.exec" => {
                    let args: Vec<&str> = req["args"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|v| v.as_str())
                        .collect();
                    if args == ["--list-sdks"] {
                        Ok(json!({ "notFound": false, "executable": "dotnet", "exitCode": 0, "stdout": "10.0.404 [/sdk]\n", "stderr": "", "timedOut": false, "truncated": false }))
                    } else if args.first() == Some(&"build") {
                        Ok(json!({ "notFound": false, "executable": "dotnet", "exitCode": 0, "stdout": "Build succeeded.\n", "stderr": "", "timedOut": false, "truncated": false }))
                    } else {
                        Ok(json!({ "notFound": false, "executable": "dotnet", "exitCode": 0, "stdout": "", "stderr": "", "timedOut": false, "truncated": false }))
                    }
                }
                _ => Ok(json!({})),
            },
            || {
                let profile = ProjectProfile {
                    root: "/Users/dev/FKFinder".into(),
                    name: "FKFinder".into(),
                    ecosystem: Ecosystem::DotNet,
                    framework_label: "Avalonia / .NET".into(),
                    package_manager: Some("dotnet".into()),
                    detected_ecosystems: vec![Ecosystem::DotNet],
                    targets: vec![LaunchTarget {
                        id: "MacExplorer.csproj".into(),
                        label: "MacExplorer".into(),
                        detail: "MacExplorer.csproj".into(),
                        work_dir: "/Users/dev/FKFinder".into(),
                        project_file: None,
                    }],
                    marker_files: vec!["MacExplorer.csproj".into()],
                };
                execute_project(&profile, RunMode::RebuildAndRun, "MacExplorer.csproj", "Release", "", false, 120)
            },
        );
        assert!(outcome.ok, "Expected automatic --no-launch-profile retry to succeed: {}", outcome.combined_output());
        assert!(outcome.stdout.contains("--no-launch-profile"));
        assert!(outcome.stdout.contains("Started directly without stale launchSettings!"));
    }

    #[test]
    fn discovers_all_csproj_across_multiple_slnx_and_ranks_runnable_first() {
        let profile = mock_host::with_mock(
            |op, req| match op {
                "fs.list" => match req["path"].as_str().unwrap_or("") {
                    "/Users/dev/Watermark.Win" => Ok(json!({
                        "entries": [
                            mock_fs_entry("Watermark.Avalonia.Mobile.slnx", false),
                            mock_fs_entry("Watermark.Avalonia.slnx", false),
                            mock_fs_entry("Watermark.Avalonia", true),
                            mock_fs_entry("Watermark.Shared", true),
                            mock_fs_entry("Watermark.Workspace", true),
                        ]
                    })),
                    "/Users/dev/Watermark.Win/Watermark.Avalonia" => Ok(json!({
                        "entries": [
                            mock_fs_entry("Watermark.Avalonia.csproj", false),
                            mock_fs_entry("Program.cs", false),
                            mock_fs_entry("App.axaml", false),
                        ]
                    })),
                    "/Users/dev/Watermark.Win/Watermark.Shared" => Ok(json!({
                        "entries": [mock_fs_entry("Watermark.Shared.csproj", false)]
                    })),
                    "/Users/dev/Watermark.Win/Watermark.Workspace" => Ok(json!({
                        "entries": [mock_fs_entry("Watermark.Workspace.csproj", false)]
                    })),
                    _ => Ok(json!({ "entries": [] })),
                },
                "fs.stat" => {
                    let p = req["path"].as_str().unwrap_or("");
                    Ok(json!({ "exists": p.ends_with("Watermark.Avalonia/App.axaml"), "isDirectory": false, "size": 0 }))
                }
                "process.exec" => {
                    // Even if first slnx only lists Mobile/Shared/Workspace, shallow scan still discovers Watermark.Avalonia!
                    Ok(json!({
                        "notFound": false,
                        "executable": "dotnet",
                        "exitCode": 0,
                        "stdout": "Project(s)\n----------\nWatermark.Shared/Watermark.Shared.csproj\nWatermark.Workspace/Watermark.Workspace.csproj\n",
                        "stderr": "",
                        "timedOut": false,
                        "truncated": false
                    }))
                }
                _ => Ok(json!({})),
            },
            || detect_project("/Users/dev/Watermark.Win", None, true),
        );

        assert_eq!(profile.framework_label, "Avalonia / .NET");
        assert!(
            profile.targets.iter().any(|t| t.id == "Watermark.Avalonia/Watermark.Avalonia.csproj"),
            "Watermark.Avalonia.csproj must be discovered"
        );
        // Runnable Avalonia app should be ranked #1 ahead of Library projects
        assert_eq!(profile.targets[0].id, "Watermark.Avalonia/Watermark.Avalonia.csproj");
        assert_eq!(
            profile.targets[0].work_dir,
            "/Users/dev/Watermark.Win/Watermark.Avalonia"
        );

        // Also verify .NET 10 Library OutputType error produces clean Chinese diagnostic
        let lib_err = ProcessExecResult {
            not_found: false,
            executable: "dotnet".into(),
            resolved_path: None,
            exit_code: 1,
            stdout: String::new(),
            stderr: "Unable to proceed with project 'Watermark.Workspace.csproj'.\nEnsure you have a runnable project type.\nThe current OutputType is 'Library'.".into(),
            timed_out: false,
            truncated: false,
        };
        let diag = preflight::diagnose_failure(&profile, RunMode::DirectRun, &lib_err, 120);
        assert!(diag.title.contains("不是可执行程序"));
    }

    #[test]
    fn supports_parallel_managed_jobs_stop_and_idle_timer_noop() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let jobs = Rc::new(RefCell::new(vec![
            json!({
                "jobId": "job-1",
                "pid": 1001,
                "executable": "dotnet",
                "cwd": "/Users/dev/AppA",
                "label": "AppA",
                "running": true,
                "logLength": 12
            }),
            json!({
                "jobId": "job-2",
                "pid": 1002,
                "executable": "cargo",
                "cwd": "/Users/dev/AppB",
                "label": "AppB",
                "running": true,
                "logLength": 18
            }),
        ]));
        let j_ref = jobs.clone();

        mock_host::with_mock(
            move |op, req| match op {
                "process.list" => Ok(json!({ "jobs": *j_ref.borrow() })),
                "process.stop" => {
                    let id = req["jobId"].as_str().unwrap_or("");
                    for item in j_ref.borrow_mut().iter_mut() {
                        if item["jobId"].as_str() == Some(id) {
                            item["running"] = json!(false);
                            item["exitCode"] = json!(0);
                        }
                    }
                    Ok(json!({ "jobId": id, "stopped": true, "running": false, "exitCode": 0, "output": "stopped ok" }))
                }
                "process.readLogs" => Ok(json!({
                    "jobId": req["jobId"],
                    "running": true,
                    "offset": 0,
                    "nextOffset": 12,
                    "text": "Server listening...\n",
                    "truncated": false
                })),
                "storage.get" => Ok(json!({ "value": null })),
                "storage.set" => Ok(json!({})),
                "host.listAuthorizedDirectories" => Ok(json!({ "directories": [] })),
                "fs.list" => Ok(json!({ "entries": [mock_fs_entry("AppA.csproj", false)] })),
                "fs.stat" => Ok(json!({ "exists": true, "isDirectory": false, "size": 10 })),
                _ => Ok(json!({})),
            },
            || {
                // Sidebar badge reports 2 concurrently running projects
                let badge = compute_sidebar_badge();
                assert_eq!(badge.count, 2);

                // Stop job-1 independently while job-2 stays running
                let res = runner::stop_managed_job("job-1").unwrap();
                assert!(res.stopped && !res.running);
                assert_eq!(compute_sidebar_badge().count, 1);

                // Stop job-2 -> idle timer refresh should return empty no-op patch
                let _ = runner::stop_managed_job("job-2").unwrap();
                assert_eq!(compute_sidebar_badge().count, 0);

                let mut dm = BTreeMap::new();
                dm.insert("runningCount".into(), json!(0));
                dm.insert("isSelectedRunning".into(), json!(false));
                let timer_req = PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: PluginInvocation {
                        invocation_id: "t".into(),
                        command_id: String::new(),
                        files: vec![],
                        work_directory: "/work".into(),
                        parameters: None,
                        culture: "zh-CN".into(),
                    },
                    surface_id: ui_workspace::SURFACE_ID.into(),
                    action_id: "refresh".into(),
                    node_id: None,
                    event_type: Some("timer".into()),
                    payload: None,
                    data_model: Some(dm),
                    form_values: None,
                };
                let upd = ui_workspace::handle_surface_event(&timer_req).unwrap();
                assert!(upd.patch_data.is_none(), "idle timer must be a zero-cost no-op");
            },
        );
    }

    /// Real local-machine E2E verification against mock projects on disk (run with `--ignored --nocapture`).
    #[test]
    #[ignore]
    fn real_machine_e2e_verify_all_mock_projects() {
        use std::cell::RefCell;
        use std::path::Path;
        use std::process::Command;
        use std::rc::Rc;

        let base = std::env::var("DEV_LAUNCHER_MOCK_ROOT").expect("set DEV_LAUNCHER_MOCK_ROOT");
        let store = Rc::new(RefCell::new(BTreeMap::<String, String>::new()));
        let s_ref = store.clone();
        // Simulate macOS GUI app PATH (no ~/.dotnet, no ~/.cargo/bin, no ~/.local/bin, no /usr/local/share/dotnet)
        let gui_path = "/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/bin:/opt/homebrew/bin";

        mock_host::with_mock(
            move |op, req| match op {
                "storage.get" => {
                    let k = req["key"].as_str().unwrap_or("");
                    Ok(json!({ "value": s_ref.borrow().get(k).cloned() }))
                }
                "storage.set" => {
                    let k = req["key"].as_str().unwrap_or("").to_string();
                    let v = req["value"].as_str().unwrap_or("").to_string();
                    s_ref.borrow_mut().insert(k, v);
                    Ok(json!({}))
                }
                "storage.delete" => {
                    let k = req["key"].as_str().unwrap_or("");
                    s_ref.borrow_mut().remove(k);
                    Ok(json!({}))
                }
                "host.listAuthorizedDirectories" => Ok(json!({ "directories": [] })),
                "fs.stat" => {
                    let p = req["path"].as_str().unwrap_or("");
                    match std::fs::metadata(p) {
                        Ok(m) => Ok(json!({ "exists": true, "isDirectory": m.is_dir(), "size": m.len() })),
                        Err(_) => Ok(json!({ "exists": false, "isDirectory": false, "size": 0 })),
                    }
                }
                "fs.list" => {
                    let p = req["path"].as_str().unwrap_or("");
                    let mut entries = Vec::new();
                    if let Ok(rd) = std::fs::read_dir(p) {
                        for e in rd.flatten() {
                            let name = e.file_name().to_string_lossy().to_string();
                            let meta = e.metadata().ok();
                            entries.push(json!({
                                "name": name,
                                "isDirectory": meta.as_ref().map(|m| m.is_dir()).unwrap_or(false),
                                "size": meta.as_ref().map(|m| m.len()).unwrap_or(0),
                            }));
                        }
                    }
                    Ok(json!({ "entries": entries }))
                }
                "process.exec" => {
                    let exe = req["executable"].as_str().unwrap_or("");
                    let setting_key = req["executableSettingKey"].as_str();
                    let args: Vec<String> = req["args"]
                        .as_array()
                        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
                        .unwrap_or_default();
                    let cwd = req["cwd"].as_str();

                    let custom = setting_key
                        .and_then(|k| s_ref.borrow().get(&format!("settings:{k}")).cloned())
                        .filter(|s| !s.trim().is_empty());

                    let resolved: Option<String> = if let Some(c) = custom {
                        if Path::new(&c).is_file() { Some(c) } else { None }
                    } else {
                        gui_path
                            .split(':')
                            .map(|d| format!("{d}/{exe}"))
                            .find(|cand| Path::new(cand).is_file())
                    };

                    let Some(bin_path) = resolved else {
                        return Ok(json!({
                            "notFound": true,
                            "executable": exe,
                            "exitCode": -1,
                            "stdout": "",
                            "stderr": format!("Executable not found: {exe}"),
                            "timedOut": false,
                            "truncated": false
                        }));
                    };

                    let mut cmd = Command::new(&bin_path);
                    cmd.args(&args);
                    // Put resolved binary's parent dir onto child PATH (matches typical host behavior)
                    let parent = Path::new(&bin_path)
                        .parent()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let child_path = if parent.is_empty() {
                        gui_path.to_string()
                    } else {
                        format!("{parent}:{gui_path}")
                    };
                    cmd.env("PATH", child_path);
                    if let Some(dir) = cwd {
                        cmd.current_dir(dir);
                    }
                    match cmd.output() {
                        Ok(out) => Ok(json!({
                            "notFound": false,
                            "executable": exe,
                            "resolvedPath": bin_path,
                            "exitCode": out.status.code().unwrap_or(-1),
                            "stdout": String::from_utf8_lossy(&out.stdout),
                            "stderr": String::from_utf8_lossy(&out.stderr),
                            "timedOut": false,
                            "truncated": false
                        })),
                        Err(e) => Ok(json!({
                            "notFound": true,
                            "executable": exe,
                            "exitCode": -1,
                            "stdout": "",
                            "stderr": e.to_string(),
                            "timedOut": false,
                            "truncated": false
                        })),
                    }
                }
                _ => Ok(json!({})),
            },
            || {
                // 0. Parent folder batch scan
                let scanned = detector::scan_dev_projects(&base, 3, false);
                println!("\n=== [0] 父目录扫描结果: 发现 {} 个项目 ===", scanned.len());
                for s in &scanned {
                    println!("  - {:24} | {:24} | {}", s.name, s.framework_label, s.root);
                }
                assert_eq!(scanned.len(), 11, "Expected all 11 mock projects discovered");

                // 1. C# / .NET Solution: direct run before build MUST fail cleanly -> rebuild & run MUST succeed -> direct run MUST succeed!
                let cs_root = format!("{base}/01-csharp-solution");
                let cs_prof = detect_project(&cs_root, None, true);
                let cs_tgt = cs_prof.default_target_id();
                println!("\n=== [1] C#/.NET ({}) target={} work_dir={} ===", cs_prof.framework_label, cs_tgt, cs_prof.resolve_work_dir(&cs_tgt));
                let cs_pre = execute_project(&cs_prof, RunMode::DirectRun, &cs_tgt, "Debug", "", false, 60);
                println!("  未编译前直接启动 -> ok={} summary={}", cs_pre.ok, cs_pre.summary);
                assert!(!cs_pre.ok && cs_pre.diagnostic.as_ref().unwrap().suggest_rebuild);

                let cs_reb = execute_project(&cs_prof, RunMode::RebuildAndRun, &cs_tgt, "Debug", "", false, 120);
                println!("  重新编译并启动 -> ok={} summary={} stdout={}", cs_reb.ok, cs_reb.summary, cs_reb.stdout.lines().last().unwrap_or(""));
                assert!(cs_reb.ok, "C# rebuild failed: {}", cs_reb.combined_output());
                assert!(cs_reb.stdout.contains("CSHARP_MOCK_OK"));
                assert!(cs_reb.stdout.contains("01-csharp-solution/src/DemoApp"));

                let cs_dir = execute_project(&cs_prof, RunMode::DirectRun, &cs_tgt, "Debug", "", false, 60);
                println!("  编译后直接启动 -> ok={} summary={} stdout={}", cs_dir.ok, cs_dir.summary, cs_dir.stdout.trim());
                assert!(cs_dir.ok, "C# direct run failed: {}", cs_dir.combined_output());
                assert!(cs_dir.stdout.contains("CSHARP_MOCK_OK"));

                // 2. JS / npm: direct run without node_modules MUST fail cleanly -> rebuild (install+build+dev) MUST succeed!
                let js_root = format!("{base}/02-js-npm-app");
                let js_prof = detect_project(&js_root, None, true);
                let js_tgt = js_prof.default_target_id();
                println!("\n=== [2] JS/TS ({}) target={} ===", js_prof.framework_label, js_tgt);
                let js_pre = execute_project(&js_prof, RunMode::DirectRun, &js_tgt, "Debug", "", false, 60);
                println!("  缺 node_modules 直接启动 -> ok={} summary={}", js_pre.ok, js_pre.summary);
                assert!(!js_pre.ok && js_pre.diagnostic.as_ref().unwrap().suggest_install_deps);
                let js_reb = execute_project(&js_prof, RunMode::RebuildAndRun, &js_tgt, "Debug", "", false, 60);
                println!("  RebuildAndRun -> ok={} summary={} stdout={}", js_reb.ok, js_reb.summary, js_reb.stdout.lines().last().unwrap_or(""));
                assert!(js_reb.ok, "JS rebuild failed: {}", js_reb.combined_output());
                assert!(js_reb.stdout.contains("JS_MOCK_OK"));

                // 3. Rust (Cargo)
                let rs_root = format!("{base}/03-rust-cargo-app");
                let rs_prof = detect_project(&rs_root, None, true);
                let rs_tgt = rs_prof.default_target_id();
                println!("\n=== [3] Rust ({}) target={} ===", rs_prof.framework_label, rs_tgt);
                let rs_reb = execute_project(&rs_prof, RunMode::RebuildAndRun, &rs_tgt, "Debug", "", false, 120);
                println!("  RebuildAndRun -> ok={} summary={} stdout={}", rs_reb.ok, rs_reb.summary, rs_reb.stdout.trim());
                assert!(rs_reb.ok, "Rust failed: {}", rs_reb.combined_output());
                assert!(rs_reb.stdout.contains("RUST_MOCK_OK"));

                // 4. Go (not installed on this Mac -> must report missing go cleanly)
                let go_root = format!("{base}/04-go-mod-app");
                let go_prof = detect_project(&go_root, None, true);
                let go_tgt = go_prof.default_target_id();
                println!("\n=== [4] Go ({}) target={} ===", go_prof.framework_label, go_tgt);
                let go_res = execute_project(&go_prof, RunMode::DirectRun, &go_tgt, "Debug", "", false, 30);
                println!("  缺 Go 工具链 -> ok={} summary={} fix={:?}", go_res.ok, go_res.summary, go_res.diagnostic.as_ref().and_then(|d| d.fix_command.clone()));
                assert!(!go_res.ok);

                // 5. Java / Maven
                let jv_root = format!("{base}/05-java-maven-app");
                let jv_prof = detect_project(&jv_root, None, true);
                println!("\n=== [5] Java ({}) ===", jv_prof.framework_label);
                let jv_deps = check_dependencies(&jv_prof, RunMode::BuildOnly, "exec:java", "Debug");
                for d in &jv_deps {
                    println!("  dep {:18} | {:?} | {}", d.name, d.status, d.detail);
                }
                let jv_build = execute_project(&jv_prof, RunMode::BuildOnly, "exec:java", "Debug", "", false, 120);
                println!("  BuildOnly (mvn compile) -> ok={} summary={}", jv_build.ok, jv_build.summary);
                if !jv_build.ok {
                    println!("  [Java output]: {}", jv_build.combined_output());
                }

                // 6. Python (uv)
                let py_root = format!("{base}/06-python-uv-app");
                let py_prof = detect_project(&py_root, None, true);
                let py_tgt = py_prof.default_target_id();
                println!("\n=== [6] Python ({}) target={} ===", py_prof.framework_label, py_tgt);
                let py_run = execute_project(&py_prof, RunMode::DirectRun, &py_tgt, "Debug", "", false, 60);
                println!("  DirectRun -> ok={} summary={} stdout={}", py_run.ok, py_run.summary, py_run.stdout.trim());
                assert!(py_run.ok, "Python uv failed: {}", py_run.combined_output());
                assert!(py_run.stdout.contains("PYTHON_UV_MOCK_OK"));

                // 7. Swift (Package.swift)
                let sw_root = format!("{base}/07-swift-spm-app");
                let sw_prof = detect_project(&sw_root, None, true);
                let sw_tgt = sw_prof.default_target_id();
                println!("\n=== [7] Swift ({}) target={} ===", sw_prof.framework_label, sw_tgt);
                let sw_reb = execute_project(&sw_prof, RunMode::RebuildAndRun, &sw_tgt, "Debug", "", false, 120);
                println!("  RebuildAndRun -> ok={} summary={} stdout={}", sw_reb.ok, sw_reb.summary, sw_reb.stdout.lines().last().unwrap_or(""));
                assert!(sw_reb.ok, "Swift failed: {}", sw_reb.combined_output());
                assert!(sw_reb.stdout.contains("SWIFT_MOCK_OK"));

                // 8. Flutter (not installed on this Mac -> must report missing flutter cleanly)
                let fl_root = format!("{base}/08-flutter-app");
                let fl_prof = detect_project(&fl_root, None, true);
                println!("\n=== [8] Flutter ({}) ===", fl_prof.framework_label);
                let fl_res = execute_project(&fl_prof, RunMode::DirectRun, "macos", "Debug", "", false, 30);
                println!("  缺 Flutter SDK -> ok={} summary={} fix={:?}", fl_res.ok, fl_res.summary, fl_res.diagnostic.as_ref().and_then(|d| d.fix_command.clone()));
                assert!(!fl_res.ok);

                // 9. C / C++ (CMake + CTest)
                let cm_root = format!("{base}/09-cpp-cmake-app");
                let cm_prof = detect_project(&cm_root, None, true);
                println!("\n=== [9] C/C++ ({}) ===", cm_prof.framework_label);
                let cm_reb = execute_project(&cm_prof, RunMode::RebuildAndRun, "cmake-build", "Debug", "", false, 120);
                println!("  RebuildAndRun (configure+build) -> ok={} summary={}", cm_reb.ok, cm_reb.summary);
                assert!(cm_reb.ok, "CMake failed: {}", cm_reb.combined_output());
                let cm_test = execute_project(&cm_prof, RunMode::Test, "ctest", "Debug", "", false, 60);
                println!("  CTest -> ok={} summary={}", cm_test.ok, cm_test.summary);
                assert!(cm_test.ok, "CTest failed: {}", cm_test.combined_output());

                // 10. C / C++ (Makefile)
                let mk_root = format!("{base}/10-cpp-make-app");
                let mk_prof = detect_project(&mk_root, None, true);
                println!("\n=== [10] C/C++ ({}) ===", mk_prof.framework_label);
                let mk_reb = execute_project(&mk_prof, RunMode::RebuildAndRun, "run", "Debug", "", false, 60);
                println!("  RebuildAndRun (make + make run) -> ok={} summary={} stdout={}", mk_reb.ok, mk_reb.summary, mk_reb.stdout.lines().last().unwrap_or(""));
                assert!(mk_reb.ok, "Make failed: {}", mk_reb.combined_output());
                assert!(mk_reb.stdout.contains("CPP_MAKE_MOCK_OK"));

                // 11. Docker Compose (validate CLI + daemon check)
                let dk_root = format!("{base}/11-docker-compose-app");
                let dk_prof = detect_project(&dk_root, None, true);
                println!("\n=== [11] Docker ({}) ===", dk_prof.framework_label);
                let dk_test = execute_project(&dk_prof, RunMode::Test, "compose-up", "Debug", "", false, 30);
                println!("  Docker compose config -> ok={} summary={}", dk_test.ok, dk_test.summary);
            },
        );
    }

    #[test]
    fn windows_host_uses_path_api_winget_hints_and_skips_homebrew_probing() {
        use crate::models::{folder_name, infer_user_home, join_path};
        use crate::runner::find_running_job_for_project;
        use std::cell::RefCell;
        use std::rc::Rc;

        let storage_writes = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
        let writes_ref = storage_writes.clone();

        mock_host::with_mock(
            move |op, req| match op {
                "path.info" => {
                    let p = req["path"].as_str().unwrap_or("");
                    let norm = p.replace('/', "\\").trim_end_matches('\\').to_string();
                    let norm = if norm.len() == 2 && norm.as_bytes()[1] == b':' {
                        format!("{norm}\\")
                    } else {
                        norm
                    };
                    let idx = norm.rfind('\\');
                    let file_name = idx.map(|i| norm[i + 1..].to_string()).unwrap_or_else(|| norm.clone());
                    let directory = idx.map(|i| if i <= 2 { norm[..3].to_string() } else { norm[..i].to_string() }).unwrap_or_default();
                    Ok(json!({
                        "normalized": norm,
                        "fileName": file_name,
                        "directory": directory,
                        "root": "C:\\",
                        "isRoot": norm.eq_ignore_ascii_case("C:\\"),
                        "isAbsolute": true,
                        "separator": "\\",
                        "caseInsensitive": true,
                        "platform": "windows"
                    }))
                }
                "path.join" => {
                    let base = req["base"].as_str().unwrap_or("").replace('/', "\\");
                    let mut acc = base.trim_end_matches('\\').to_string();
                    if let Some(parts) = req["parts"].as_array() {
                        for p in parts {
                            if let Some(s) = p.as_str() {
                                let cleaned = s.replace('/', "\\").trim_matches('\\').to_string();
                                if !cleaned.is_empty() && cleaned != "." {
                                    acc = format!("{acc}\\{cleaned}");
                                }
                            }
                        }
                    }
                    Ok(json!({ "path": acc }))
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
                "storage.set" => {
                    writes_ref.borrow_mut().push((
                        req["key"].as_str().unwrap_or("").to_string(),
                        req["value"].as_str().unwrap_or("").to_string(),
                    ));
                    Ok(json!({}))
                }
                "process.exec" => Ok(json!({
                    "notFound": true,
                    "executable": req["executable"],
                    "exitCode": -1,
                    "stdout": "",
                    "stderr": "not found",
                    "timedOut": false,
                    "truncated": false
                })),
                _ => Ok(json!({})),
            },
            || {
                assert_eq!(folder_name(r"C:\Users\alice\DemoApp\"), "DemoApp");
                assert_eq!(join_path(r"C:\Users\alice\DemoApp", "src/main.rs"), r"C:\Users\alice\DemoApp\src\main.rs");
                assert_eq!(
                    resolve_project_from_selection(r"C:\Users\alice\DemoApp\Demo.csproj", false),
                    (r"C:\Users\alice\DemoApp".to_string(), Some("Demo.csproj".to_string()))
                );
                assert_eq!(
                    infer_user_home(Some(r"C:\Users\alice\DemoApp")),
                    Some(r"C:\Users\alice".to_string())
                );
                assert_eq!(
                    crate::preflight::default_install_hint("dotnet"),
                    Some("winget install Microsoft.DotNet.SDK.10")
                );
                let job = ManagedProcessInfo {
                    job_id: "j1".into(),
                    pid: 1,
                    executable: "dotnet".into(),
                    resolved_path: None,
                    cwd: r"c:\users\alice\demoapp\src".into(),
                    label: "Demo".into(),
                    running: true,
                    exit_code: None,
                    started_at: Some(String::new()),
                    exited_at: None,
                    log_length: 0,
                };
                assert!(find_running_job_for_project(&[job], r"C:\Users\alice\DemoApp").is_some());

                // Must NOT probe /opt/homebrew/... paths when host reports windows
                let _ = crate::runner::exec_tool_probe(
                    "dotnet",
                    Some("dotnetPath"),
                    &["--list-sdks"],
                    Some(r"C:\Users\alice\DemoApp"),
                    5,
                );
                assert!(storage_writes.borrow().is_empty());

                let cmd = crate::runner::CommandSpec {
                    executable: "dotnet".into(),
                    setting_key: Some("dotnetPath".into()),
                    args: vec!["run".into(), "--project".into(), r"C:\My App\Demo.csproj".into()],
                    cwd: r"C:\My App".into(),
                };
                assert!(cmd.display_command().contains("\"C:\\My App\\Demo.csproj\""));
            },
        );
    }
}
