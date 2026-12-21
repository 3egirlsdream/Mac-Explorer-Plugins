use crate::models::{
    is_windows_host, join_path, paths_equal, DependencyItem, DependencyStatus, DiagnosticHint,
    Ecosystem, ProjectProfile, RunMode,
};
use crate::runner::{exec_tool_probe, setting_key_for_tool};
use macexplorer_plugin_sdk::{host, ProcessExecResult};
use std::collections::BTreeMap;

const TOOL_CACHE_STORAGE_KEY: &str = "dev_launcher_tool_cache_v1";

pub fn clear_tool_cache() {
    let _ = host::storage_delete(TOOL_CACHE_STORAGE_KEY);
}

fn load_tool_cache() -> BTreeMap<String, DependencyItem> {
    host::storage_get(TOOL_CACHE_STORAGE_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_tool_cache(cache: &BTreeMap<String, DependencyItem>) {
    if let Ok(raw) = serde_json::to_string(cache) {
        let _ = host::storage_set(TOOL_CACHE_STORAGE_KEY, &raw);
    }
}

fn cached_probe<F>(cache_key: &str, force_refresh: bool, probe_fn: F) -> DependencyItem
where
    F: FnOnce() -> DependencyItem,
{
    if !force_refresh {
        let cache = load_tool_cache();
        if let Some(hit) = cache.get(cache_key) {
            if hit.status == DependencyStatus::Ok {
                return hit.clone();
            }
        }
    }
    let fresh = probe_fn();
    if fresh.status == DependencyStatus::Ok {
        let mut cache = load_tool_cache();
        cache.insert(cache_key.to_string(), fresh.clone());
        save_tool_cache(&cache);
    }
    fresh
}

/// Performs two-layer dependency verification in a single pass.
/// Layer 1 tool probes are cached once verified `Ok` unless `force_refresh` is true,
/// preventing repeated subprocess spawns on normal UI interactions.
pub fn check_dependencies(
    profile: &ProjectProfile,
    mode: RunMode,
    selected_target: &str,
    build_config: &str,
) -> Vec<DependencyItem> {
    check_dependencies_with_cache(profile, mode, selected_target, build_config, false, false)
}

/// Combined Layer 1 + Layer 2 inspection for UI display (runs Layer 1 only ONCE).
pub fn inspect_project_dependencies(
    profile: &ProjectProfile,
    selected_target: &str,
    build_config: &str,
    force_refresh: bool,
) -> Vec<DependencyItem> {
    check_dependencies_with_cache(
        profile,
        RunMode::DirectRun,
        selected_target,
        build_config,
        force_refresh,
        true,
    )
}

pub fn check_dependencies_with_cache(
    profile: &ProjectProfile,
    mode: RunMode,
    selected_target: &str,
    build_config: &str,
    force_refresh: bool,
    ui_inspection: bool,
) -> Vec<DependencyItem> {
    let work_dir = profile.resolve_work_dir(selected_target);
    let cwd = Some(work_dir.as_str());
    let mut items = Vec::new();

    match profile.ecosystem {
        Ecosystem::DotNet => {
            items.push(cached_probe("dotnet", force_refresh, || probe_dotnet_sdk(cwd)));
            if mode == RunMode::DirectRun || ui_inspection {
                items.push(check_dotnet_build_artifacts(&work_dir, build_config));
            }
        }
        Ecosystem::JavaScript => {
            let pm = profile.package_manager.as_deref().unwrap_or("npm");
            let setting = setting_key_for_tool(pm);
            items.push(cached_probe(&format!("js-{pm}"), force_refresh, || {
                probe_js_pm(pm, setting.as_deref(), cwd)
            }));
            if matches!(mode, RunMode::DirectRun | RunMode::BuildOnly | RunMode::Test) || ui_inspection {
                items.push(check_node_modules(&work_dir, &profile.root, pm));
            }
        }
        Ecosystem::Rust => {
            items.push(cached_probe("cargo", force_refresh, || {
                probe_simple_tool(
                    "cargo",
                    "Cargo 构建器",
                    Some("cargoPath"),
                    &["--version"],
                    cwd,
                    "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
                    true,
                )
            }));
            items.push(cached_probe("rustc", force_refresh, || {
                probe_simple_tool(
                    "rustc",
                    "Rust 编译器",
                    setting_key_for_tool("rustc").as_deref(),
                    &["--version"],
                    cwd,
                    "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
                    true,
                )
            }));
        }
        Ecosystem::Go => {
            items.push(cached_probe("go", force_refresh, || {
                probe_simple_tool(
                    "go",
                    "Go 工具链",
                    Some("goPath"),
                    &["version"],
                    cwd,
                    default_install_hint("go").unwrap_or("go"),
                    true,
                )
            }));
        }
        Ecosystem::Java => {
            let pm = profile.package_manager.as_deref().unwrap_or("mvn");
            let install = default_install_hint(pm).unwrap_or(pm);
            items.push(cached_probe(pm, force_refresh, || {
                probe_simple_tool(
                    pm,
                    if pm == "gradle" {
                        "Gradle 构建工具"
                    } else {
                        "Maven 构建工具"
                    },
                    setting_key_for_tool(pm).as_deref(),
                    &["--version"],
                    cwd,
                    install,
                    true,
                )
            }));
            items.push(cached_probe("java", force_refresh, || {
                probe_simple_tool(
                    "java",
                    "JDK 运行时 (java)",
                    Some("javaPath"),
                    &["-version"],
                    cwd,
                    default_install_hint("java").unwrap_or("openjdk"),
                    true,
                )
            }));
            items.push(cached_probe("javac", force_refresh, || {
                probe_simple_tool(
                    "javac",
                    "JDK 编译器 (javac)",
                    setting_key_for_tool("javac").as_deref(),
                    &["-version"],
                    cwd,
                    default_install_hint("javac").unwrap_or("openjdk"),
                    true,
                )
            }));
        }
        Ecosystem::Python => {
            let pm = profile.package_manager.as_deref().unwrap_or("uv");
            let mut primary = cached_probe(&format!("py-{pm}"), force_refresh, || {
                if pm == "poetry" {
                    probe_simple_tool(
                        "poetry",
                        "Poetry 环境管理器",
                        setting_key_for_tool("poetry").as_deref(),
                        &["--version"],
                        cwd,
                        default_install_hint("poetry").unwrap_or("poetry"),
                        true,
                    )
                } else {
                    probe_simple_tool(
                        "uv",
                        "uv Python 项目管理器",
                        Some("uvPath"),
                        &["--version"],
                        cwd,
                        default_install_hint("uv").unwrap_or("uv"),
                        true,
                    )
                }
            });
            if primary.status == DependencyStatus::Missing {
                primary.detail = format!(
                    "未检测到 `{pm}`（受插件沙盒安全策略限制，无法直接调用系统 python3 解释器）。请安装 `{pm}` 或点击右侧「终端启动」手动运行。"
                );
            }
            items.push(primary);
            if selected_target == "uvicorn" {
                items.push(cached_probe("uvicorn", force_refresh, || {
                    probe_simple_tool(
                        "uvicorn",
                        "Uvicorn ASGI 服务器",
                        setting_key_for_tool("uvicorn").as_deref(),
                        &["--version"],
                        cwd,
                        "uv tool install uvicorn",
                        true,
                    )
                }));
            }
            if mode == RunMode::DirectRun || ui_inspection {
                let venv_exists = host::fs_stat(&join_path(&work_dir, ".venv"))
                    .map(|s| s.exists && s.is_directory)
                    .unwrap_or(false);
                items.push(DependencyItem {
                    id: "python-venv".into(),
                    name: "虚拟环境 (.venv)".into(),
                    required_tool: pm.into(),
                    setting_key: None,
                    status: if venv_exists {
                        DependencyStatus::Ok
                    } else {
                        DependencyStatus::Warning
                    },
                    detail: if venv_exists {
                        "已检测到项目 .venv 虚拟环境".into()
                    } else {
                        format!("未检测到 .venv，建议先执行「安装依赖」({pm} sync / install)")
                    },
                    install_hint: Some(if pm == "poetry" {
                        "poetry install".into()
                    } else {
                        "uv sync".into()
                    }),
                    blocking: false,
                });
            }
        }
        Ecosystem::Swift => {
            items.push(cached_probe("swift", force_refresh, || {
                probe_simple_tool(
                    "swift",
                    "Swift 工具链",
                    setting_key_for_tool("swift").as_deref(),
                    &["--version"],
                    cwd,
                    default_install_hint("swift").unwrap_or("swift"),
                    true,
                )
            }));
        }
        Ecosystem::Flutter => {
            items.push(cached_probe("flutter", force_refresh, || {
                probe_simple_tool(
                    "flutter",
                    "Flutter SDK",
                    Some("flutterPath"),
                    &["--version"],
                    cwd,
                    default_install_hint("flutter").unwrap_or("flutter"),
                    true,
                )
            }));
            if mode == RunMode::DirectRun || ui_inspection {
                items.push(check_dart_tool_config(&work_dir, "flutter pub get"));
            }
        }
        Ecosystem::Dart => {
            items.push(cached_probe("dart", force_refresh, || {
                probe_simple_tool(
                    "dart",
                    "Dart SDK",
                    setting_key_for_tool("dart").as_deref(),
                    &["--version"],
                    cwd,
                    default_install_hint("dart").unwrap_or("dart"),
                    true,
                )
            }));
            if mode == RunMode::DirectRun || ui_inspection {
                items.push(check_dart_tool_config(&work_dir, "dart pub get"));
            }
        }
        Ecosystem::Cpp => {
            let pm = profile.package_manager.as_deref().unwrap_or("cmake");
            if pm == "cmake" {
                items.push(cached_probe("cmake", force_refresh, || {
                    probe_simple_tool(
                        "cmake",
                        "CMake 构建系统",
                        Some("cmakePath"),
                        &["--version"],
                        cwd,
                        default_install_hint("cmake").unwrap_or("cmake"),
                        true,
                    )
                }));
                let ninja = cached_probe("ninja", force_refresh, || {
                    probe_simple_tool(
                        "ninja",
                        "Ninja 构建器",
                        setting_key_for_tool("ninja").as_deref(),
                        &["--version"],
                        cwd,
                        default_install_hint("ninja").unwrap_or("ninja"),
                        false,
                    )
                });
                if ninja.status == DependencyStatus::Ok {
                    items.push(ninja);
                } else {
                    items.push(cached_probe("make", force_refresh, || {
                        probe_simple_tool(
                            "make",
                            "Make 构建后端",
                            setting_key_for_tool("make").as_deref(),
                            &["--version"],
                            cwd,
                            default_install_hint("make").unwrap_or("make"),
                            true,
                        )
                    }));
                }
                if selected_target == "ctest" || mode == RunMode::Test {
                    items.push(cached_probe("ctest", force_refresh, || {
                        probe_simple_tool(
                            "ctest",
                            "CTest 测试工具",
                            setting_key_for_tool("ctest").as_deref(),
                            &["--version"],
                            cwd,
                            default_install_hint("ctest").unwrap_or("cmake"),
                            true,
                        )
                    }));
                }
            } else {
                items.push(cached_probe("make", force_refresh, || {
                    probe_simple_tool(
                        "make",
                        "Make 工具链",
                        setting_key_for_tool("make").as_deref(),
                        &["--version"],
                        cwd,
                        default_install_hint("make").unwrap_or("make"),
                        true,
                    )
                }));
            }
        }
        Ecosystem::Docker => {
            let cli = cached_probe("docker-cli", force_refresh, || {
                probe_simple_tool(
                    "docker",
                    "Docker CLI",
                    Some("dockerPath"),
                    &["--version"],
                    cwd,
                    default_install_hint("docker").unwrap_or("docker"),
                    true,
                )
            });
            let cli_ok = cli.status == DependencyStatus::Ok;
            items.push(cli);
            if cli_ok && (!ui_inspection || force_refresh) {
                items.push(probe_docker_daemon(cwd));
            }
        }
        Ecosystem::Unknown => {
            items.push(DependencyItem {
                id: "unknown-project".into(),
                name: "项目类型识别".into(),
                required_tool: String::new(),
                setting_key: None,
                status: DependencyStatus::Missing,
                detail: "当前目录未发现主流项目配置文件（如为包含多个项目的父文件夹，请点击上方「扫描内部子项目」）。".into(),
                install_hint: None,
                blocking: true,
            });
        }
    }
    items
}

pub fn first_blocking_missing(items: &[DependencyItem]) -> Option<&DependencyItem> {
    items
        .iter()
        .find(|i| i.blocking && i.status == DependencyStatus::Missing)
}

fn format_resolved_suffix(res: &ProcessExecResult, setting_key: Option<&str>) -> String {
    let path = res.resolved_path.clone().or_else(|| {
        setting_key
            .and_then(|k| host::setting_get(k).ok().flatten())
            .filter(|s| !s.trim().is_empty())
    });
    match path {
        Some(p) => format!(" ({p})"),
        None => String::new(),
    }
}

fn probe_dotnet_sdk(cwd: Option<&str>) -> DependencyItem {
    match exec_tool_probe("dotnet", Some("dotnetPath"), &["--list-sdks"], cwd, 5) {
        Ok(res) if !res.not_found && res.exit_code == 0 => {
            let versions: Vec<&str> = res
                .stdout
                .lines()
                .filter_map(|l| l.split_whitespace().next())
                .filter(|v| !v.is_empty())
                .collect();
            let suffix = format_resolved_suffix(&res, Some("dotnetPath"));
            if versions.is_empty() {
                DependencyItem {
                    id: "dotnet".into(),
                    name: ".NET SDK".into(),
                    required_tool: "dotnet".into(),
                    setting_key: Some("dotnetPath".into()),
                    status: DependencyStatus::Missing,
                    detail: format!("已找到 dotnet{suffix}，但本机未安装任何 .NET SDK（仅安装了 Runtime）"),
                    install_hint: default_install_hint("dotnet").map(|s| s.to_string()),
                    blocking: true,
                }
            } else {
                DependencyItem {
                    id: "dotnet".into(),
                    name: ".NET SDK".into(),
                    required_tool: "dotnet".into(),
                    setting_key: Some("dotnetPath".into()),
                    status: DependencyStatus::Ok,
                    detail: format!("SDK: {}{suffix}", versions.join(", ")),
                    install_hint: None,
                    blocking: true,
                }
            }
        }
        Ok(res) if res.not_found => DependencyItem {
            id: "dotnet".into(),
            name: ".NET SDK".into(),
            required_tool: "dotnet".into(),
            setting_key: Some("dotnetPath".into()),
            status: DependencyStatus::Missing,
            detail: if is_windows_host() {
                "未找到 dotnet 命令（已自动探测 PATH 与 %ProgramFiles%\\dotnet）。请点击「配置工具路径」指定 dotnet.exe 完整路径。".into()
            } else {
                "未找到 dotnet 命令（已自动探测 ~/.dotnet/dotnet 与 /usr/local/share/dotnet/dotnet）。请点击「配置工具路径」指定完整路径。".into()
            },
            install_hint: default_install_hint("dotnet").map(|s| s.to_string()),
            blocking: true,
        },
        Ok(res) => DependencyItem {
            id: "dotnet".into(),
            name: ".NET SDK".into(),
            required_tool: "dotnet".into(),
            setting_key: Some("dotnetPath".into()),
            status: DependencyStatus::Missing,
            detail: first_non_empty_line(&res.stderr)
                .unwrap_or_else(|| format!("dotnet 检测异常（退出码 {}）", res.exit_code)),
            install_hint: default_install_hint("dotnet").map(|s| s.to_string()),
            blocking: true,
        },
        Err(err) => DependencyItem {
            id: "dotnet".into(),
            name: ".NET SDK".into(),
            required_tool: "dotnet".into(),
            setting_key: Some("dotnetPath".into()),
            status: DependencyStatus::Missing,
            detail: err,
            install_hint: default_install_hint("dotnet").map(|s| s.to_string()),
            blocking: true,
        },
    }
}

fn check_dotnet_build_artifacts(work_dir: &str, build_config: &str) -> DependencyItem {
    let cfg = if build_config.eq_ignore_ascii_case("Release") {
        "Release"
    } else {
        "Debug"
    };
    let assets_exists = host::fs_stat(&join_path(work_dir, "obj/project.assets.json"))
        .map(|s| s.exists)
        .unwrap_or(false);
    let bin_cfg_exists = host::fs_stat(&join_path(work_dir, &format!("bin/{cfg}")))
        .map(|s| s.exists && s.is_directory)
        .unwrap_or(false);

    if assets_exists && bin_cfg_exists {
        DependencyItem {
            id: "dotnet-artifacts".into(),
            name: format!("{cfg} 编译产物 (bin/{cfg})"),
            required_tool: "dotnet".into(),
            setting_key: None,
            status: DependencyStatus::Ok,
            detail: format!("检测到 {cfg} 历史编译产物，可直接跳过编译启动 (--no-build)"),
            install_hint: None,
            blocking: false,
        }
    } else {
        DependencyItem {
            id: "dotnet-artifacts".into(),
            name: format!("{cfg} 编译产物 (bin/{cfg})"),
            required_tool: "dotnet".into(),
            setting_key: None,
            status: DependencyStatus::Missing,
            detail: format!(
                "尚未生成 {cfg} 模式的编译产物 (bin/{cfg} 或 obj/project.assets.json)，无法直接 --no-build 启动，请先点击「重新编译并启动」。"
            ),
            install_hint: Some(format!("dotnet build -c {cfg}")),
            blocking: true,
        }
    }
}

fn probe_js_pm(pm: &str, setting_key: Option<&str>, cwd: Option<&str>) -> DependencyItem {
    let install = default_install_hint(pm).unwrap_or(pm);
    let mut item = probe_simple_tool(
        pm,
        &format!("{pm} 包管理器"),
        setting_key,
        &["--version"],
        cwd,
        install,
        true,
    );
    if item.status == DependencyStatus::Missing
        && item.detail.to_ascii_lowercase().contains("env: node")
    {
        item.detail = "已找到包管理器脚本，但底层缺少 Node.js 运行时 (node 不在 PATH 中)。".into();
        item.install_hint = default_install_hint("npm").map(|s| s.to_string());
    }
    item
}

fn check_node_modules(work_dir: &str, root: &str, pm: &str) -> DependencyItem {
    let exists = host::fs_stat(&join_path(work_dir, "node_modules"))
        .map(|s| s.exists && s.is_directory)
        .unwrap_or(false)
        || (!paths_equal(work_dir, root)
            && host::fs_stat(&join_path(root, "node_modules"))
                .map(|s| s.exists && s.is_directory)
                .unwrap_or(false));
    if exists {
        DependencyItem {
            id: "node-modules".into(),
            name: "项目依赖 (node_modules)".into(),
            required_tool: pm.into(),
            setting_key: None,
            status: DependencyStatus::Ok,
            detail: "已检测到 node_modules 目录".into(),
            install_hint: None,
            blocking: false,
        }
    } else {
        DependencyItem {
            id: "node-modules".into(),
            name: "项目依赖 (node_modules)".into(),
            required_tool: pm.into(),
            setting_key: None,
            status: DependencyStatus::Missing,
            detail: format!("缺少 node_modules 依赖目录，请先点击「安装依赖」({pm} install)。"),
            install_hint: Some(format!("{pm} install")),
            blocking: true,
        }
    }
}

fn check_dart_tool_config(work_dir: &str, install_cmd: &str) -> DependencyItem {
    let exists = host::fs_stat(&join_path(work_dir, ".dart_tool/package_config.json"))
        .map(|s| s.exists)
        .unwrap_or(false);
    if exists {
        DependencyItem {
            id: "dart-packages".into(),
            name: "Pub 依赖 (.dart_tool)".into(),
            required_tool: install_cmd.split_whitespace().next().unwrap_or("dart").into(),
            setting_key: None,
            status: DependencyStatus::Ok,
            detail: "Pub 依赖已拉取".into(),
            install_hint: None,
            blocking: false,
        }
    } else {
        DependencyItem {
            id: "dart-packages".into(),
            name: "Pub 依赖 (.dart_tool)".into(),
            required_tool: install_cmd.split_whitespace().next().unwrap_or("dart").into(),
            setting_key: None,
            status: DependencyStatus::Missing,
            detail: format!("未找到 .dart_tool/package_config.json，请先执行 `{install_cmd}`。"),
            install_hint: Some(install_cmd.into()),
            blocking: true,
        }
    }
}

fn probe_docker_daemon(cwd: Option<&str>) -> DependencyItem {
    match exec_tool_probe(
        "docker",
        Some("dockerPath"),
        &["info", "--format", "{{.ServerVersion}}"],
        cwd,
        5,
    ) {
        Ok(res) if !res.not_found && res.exit_code == 0 => {
            let ver = first_non_empty_line(&res.stdout).unwrap_or_else(|| "运行中".into());
            DependencyItem {
                id: "docker-daemon".into(),
                name: "Docker Daemon 服务".into(),
                required_tool: "docker".into(),
                setting_key: Some("dockerPath".into()),
                status: DependencyStatus::Ok,
                detail: format!("Engine {ver} 运行中"),
                install_hint: None,
                blocking: true,
            }
        }
        Ok(res) => DependencyItem {
            id: "docker-daemon".into(),
            name: "Docker Daemon 服务".into(),
            required_tool: "docker".into(),
            setting_key: Some("dockerPath".into()),
            status: DependencyStatus::Missing,
            detail: first_non_empty_line(&res.stderr)
                .map(|s| format!("Docker Desktop / Daemon 未启动：{s}"))
                .unwrap_or_else(|| "Docker Desktop / Daemon 未启动，请先打开 Docker Desktop。".into()),
            install_hint: Some(docker_start_hint().into()),
            blocking: true,
        },
        Err(err) => DependencyItem {
            id: "docker-daemon".into(),
            name: "Docker Daemon 服务".into(),
            required_tool: "docker".into(),
            setting_key: Some("dockerPath".into()),
            status: DependencyStatus::Missing,
            detail: err,
            install_hint: Some(docker_start_hint().into()),
            blocking: true,
        },
    }
}

fn probe_simple_tool(
    executable: &str,
    name: &str,
    setting_key: Option<&str>,
    version_args: &[&str],
    cwd: Option<&str>,
    install_hint: &str,
    blocking: bool,
) -> DependencyItem {
    match exec_tool_probe(executable, setting_key, version_args, cwd, 5) {
        Ok(res) if !res.not_found && res.exit_code == 0 => {
            let ver = first_non_empty_line(&res.stdout)
                .or_else(|| first_non_empty_line(&res.stderr))
                .unwrap_or_else(|| "可用".into());
            let suffix = format_resolved_suffix(&res, setting_key);
            DependencyItem {
                id: format!("tool-{executable}"),
                name: name.into(),
                required_tool: executable.into(),
                setting_key: setting_key.map(|s| s.to_string()),
                status: DependencyStatus::Ok,
                detail: format!("{ver}{suffix}"),
                install_hint: None,
                blocking,
            }
        }
        Ok(res) if res.not_found => DependencyItem {
            id: format!("tool-{executable}"),
            name: name.into(),
            required_tool: executable.into(),
            setting_key: setting_key.map(|s| s.to_string()),
            status: DependencyStatus::Missing,
            detail: format!("未找到 `{executable}` 命令，请先安装或在插件设置中指定完整路径。"),
            install_hint: Some(install_hint.into()),
            blocking,
        },
        Ok(res) => {
            let combined = format!("{}\n{}", res.stderr, res.stdout);
            let msg = first_non_empty_line(&combined)
                .unwrap_or_else(|| format!("`{executable}` 不可用（退出码 {}）", res.exit_code));
            DependencyItem {
                id: format!("tool-{executable}"),
                name: name.into(),
                required_tool: executable.into(),
                setting_key: setting_key.map(|s| s.to_string()),
                status: DependencyStatus::Missing,
                detail: msg,
                install_hint: Some(install_hint.into()),
                blocking,
            }
        }
        Err(err) => DependencyItem {
            id: format!("tool-{executable}"),
            name: name.into(),
            required_tool: executable.into(),
            setting_key: setting_key.map(|s| s.to_string()),
            status: DependencyStatus::Missing,
            detail: err,
            install_hint: Some(install_hint.into()),
            blocking,
        },
    }
}

/// Converts raw execution failure / timeout / notFound into a clear, actionable Chinese diagnostic.
pub fn diagnose_failure(
    profile: &ProjectProfile,
    mode: RunMode,
    res: &ProcessExecResult,
    timeout_seconds: i32,
) -> DiagnosticHint {
    let combined = format!("{}\n{}", res.stderr, res.stdout);
    let lower = combined.to_ascii_lowercase();

    if res.not_found {
        return DiagnosticHint {
            title: format!("缺少底层工具 `{}`", res.executable),
            summary: format!("未找到可执行文件 `{}`", res.executable),
            reason: format!(
                "系统 PATH 与常见安装目录中均未检测到 `{}`。若通过 Homebrew、~/.dotnet 或 nvm 安装，请在插件设置中填写其完整路径。",
                res.executable
            ),
            fix_command: default_install_hint(&res.executable).map(|s| s.to_string()),
            suggest_settings: true,
            suggest_rebuild: false,
            suggest_install_deps: false,
            suggest_terminal: false,
        };
    }

    if res.timed_out {
        return DiagnosticHint {
            title: format!("运行达到超时上限 ({timeout_seconds} 秒)"),
            summary: "进程因超时由沙盒自动结束".into(),
            reason: "该应用可能是常驻桌面程序或 Web 开发服务器，到达单次运行超时后被自动终止。可在配置中调大超时，或点击「终端启动」无时间限制运行并查看实时日志。".into(),
            fix_command: None,
            suggest_settings: true,
            suggest_rebuild: false,
            suggest_install_deps: false,
            suggest_terminal: true,
        };
    }

    if lower.contains("netsdk1045") || lower.contains("does not support targeting") {
        return DiagnosticHint {
            title: ".NET SDK 版本过低 (NETSDK1045)".into(),
            summary: "当前安装的 .NET SDK 不支持项目目标框架".into(),
            reason: extract_key_error_line(&combined)
                .unwrap_or_else(|| "项目目标框架版本高于本机当前 dotnet SDK 版本。".into()),
            fix_command: default_install_hint("dotnet").map(|s| s.to_string()),
            suggest_settings: true,
            suggest_rebuild: false,
            suggest_install_deps: false,
            suggest_terminal: false,
        };
    }

    if lower.contains("workload") && lower.contains("dotnet") {
        return DiagnosticHint {
            title: "缺少 .NET Workload 工作负载".into(),
            summary: "项目所需的 .NET 工作负载未安装".into(),
            reason: extract_key_error_line(&combined)
                .unwrap_or_else(|| "请先安装该项目依赖的 .NET Workload（如 maui / wasm-tools）。".into()),
            fix_command: Some("dotnet workload restore".into()),
            suggest_settings: false,
            suggest_rebuild: false,
            suggest_install_deps: true,
            suggest_terminal: true,
        };
    }

    if lower.contains("nu1101") || lower.contains("nu1301") || lower.contains("project.assets.json") {
        return DiagnosticHint {
            title: "缺少 NuGet 还原依赖".into(),
            summary: "项目尚未还原 NuGet 包或还原失败".into(),
            reason: extract_key_error_line(&combined)
                .unwrap_or_else(|| "请先执行依赖还原或点击「重新编译并启动」。".into()),
            fix_command: Some("dotnet restore".into()),
            suggest_settings: false,
            suggest_rebuild: true,
            suggest_install_deps: true,
            suggest_terminal: false,
        };
    }

    if profile.ecosystem == Ecosystem::DotNet
        && (lower.contains("runcommand")
            || lower.contains("output type is not an executable")
            || lower.contains("outputtype is 'library'")
            || lower.contains("ensure you have a runnable project type"))
    {
        return DiagnosticHint {
            title: "所选项目不是可执行程序".into(),
            summary: "该项目为类库（Class Library），无法直接运行".into(),
            reason: "请在左侧「启动目标」中切换到带有入口点的可执行项目（OutputType=Exe / WinExe）。".into(),
            fix_command: None,
            suggest_settings: false,
            suggest_rebuild: false,
            suggest_install_deps: false,
            suggest_terminal: false,
        };
    }

    if mode == RunMode::DirectRun
        && profile.ecosystem == Ecosystem::DotNet
        && (lower.contains("no-build") || lower.contains("could not find") || lower.contains("unable to run your project"))
    {
        return DiagnosticHint {
            title: "尚未编译，无法直接启动".into(),
            summary: "缺少可运行的编译输出".into(),
            reason: "直接启动会跳过编译步骤 (`--no-build`)。请点击「重新编译并启动」完成首次构建。".into(),
            fix_command: Some("dotnet build".into()),
            suggest_settings: false,
            suggest_rebuild: true,
            suggest_install_deps: false,
            suggest_terminal: false,
        };
    }

    if lower.contains("env: node: no such file") || lower.contains("node: command not found") {
        return DiagnosticHint {
            title: "缺少底层 Node.js 运行时".into(),
            summary: "包管理器找不到 node 可执行文件".into(),
            reason: "请安装 Node.js 或在插件设置中指定正确路径。".into(),
            fix_command: default_install_hint("npm").map(|s| s.to_string()),
            suggest_settings: true,
            suggest_rebuild: false,
            suggest_install_deps: false,
            suggest_terminal: false,
        };
    }

    if lower.contains("cannot find module")
        || lower.contains("err_module_not_found")
        || lower.contains("missing script:")
    {
        let is_missing_script = lower.contains("missing script:");
        let pm = profile.package_manager.as_deref().unwrap_or("npm");
        return DiagnosticHint {
            title: if is_missing_script {
                "package.json 中没有该启动脚本".into()
            } else {
                "缺少前端依赖包".into()
            },
            summary: extract_key_error_line(&combined).unwrap_or_else(|| "前端依赖或脚本配置缺失".into()),
            reason: if is_missing_script {
                "请在左侧「启动目标」中切换项目实际存在的 script（如 start / serve）。".into()
            } else {
                format!("检测到模块缺失，请先点击「安装依赖」执行 `{pm} install`。")
            },
            fix_command: if is_missing_script {
                None
            } else {
                Some(format!("{pm} install"))
            },
            suggest_settings: false,
            suggest_rebuild: false,
            suggest_install_deps: !is_missing_script,
            suggest_terminal: false,
        };
    }

    if lower.contains("java_home") || lower.contains("unable to locate a java runtime") {
        return DiagnosticHint {
            title: "未配置 JDK / JAVA_HOME".into(),
            summary: "缺少可用的 Java 开发工具包".into(),
            reason: extract_key_error_line(&combined)
                .unwrap_or_else(|| "系统未检测到有效的 JDK，请安装 OpenJDK 并配置 JAVA_HOME。".into()),
            fix_command: default_install_hint("java").map(|s| s.to_string()),
            suggest_settings: true,
            suggest_rebuild: false,
            suggest_install_deps: false,
            suggest_terminal: false,
        };
    }

    if lower.contains("cannot connect to the docker daemon") || lower.contains("is the docker daemon running") {
        return DiagnosticHint {
            title: "Docker 服务未启动".into(),
            summary: "无法连接到 Docker Daemon".into(),
            reason: "Docker CLI 已安装，但后台服务尚未启动。请先打开 Docker Desktop 后重试。".into(),
            fix_command: Some(docker_start_hint().into()),
            suggest_settings: false,
            suggest_rebuild: false,
            suggest_install_deps: false,
            suggest_terminal: false,
        };
    }

    if lower.contains("eaddrinuse") || lower.contains("address already in use") {
        return DiagnosticHint {
            title: "端口已被占用 (EADDRINUSE)".into(),
            summary: "目标服务监听端口冲突".into(),
            reason: extract_key_error_line(&combined)
                .unwrap_or_else(|| "另一个进程正在占用该端口，请关闭旧实例或在附加参数中更换端口。".into()),
            fix_command: None,
            suggest_settings: false,
            suggest_rebuild: false,
            suggest_install_deps: false,
            suggest_terminal: true,
        };
    }

    let detail = extract_key_error_line(&combined)
        .unwrap_or_else(|| format!("命令执行失败，退出码 {}", res.exit_code));
    DiagnosticHint {
        title: format!("{}失败（退出码 {}）", mode.label(), res.exit_code),
        summary: detail.clone(),
        reason: detail,
        fix_command: None,
        suggest_settings: false,
        suggest_rebuild: mode == RunMode::DirectRun,
        suggest_install_deps: false,
        suggest_terminal: true,
    }
}

fn docker_start_hint() -> &'static str {
    if is_windows_host() {
        "Start-Process 'Docker Desktop'"
    } else {
        "open -a Docker"
    }
}

pub fn default_install_hint(executable: &str) -> Option<&'static str> {
    if is_windows_host() {
        return match executable {
            "dotnet" => Some("winget install Microsoft.DotNet.SDK.10"),
            "cargo" | "rustc" => Some("winget install Rustlang.Rustup"),
            "go" => Some("winget install GoLang.Go"),
            "npm" | "npx" => Some("winget install OpenJS.NodeJS.LTS"),
            "pnpm" => Some("winget install pnpm.pnpm"),
            "yarn" => Some("npm install -g yarn"),
            "mvn" => Some("winget install Apache.Maven"),
            "gradle" => Some("winget install Gradle.Gradle"),
            "java" | "javac" => Some("winget install EclipseAdoptium.Temurin.21.JDK"),
            "uv" => Some("winget install astral-sh.uv"),
            "poetry" => Some("winget install Python.Poetry"),
            "pytest" => Some("uv tool install pytest"),
            "uvicorn" => Some("uv tool install uvicorn"),
            "swift" => Some("winget install Swift.Toolchain"),
            "flutter" => Some("winget install Google.Flutter"),
            "dart" => Some("winget install Google.DartSDK"),
            "cmake" | "ctest" => Some("winget install Kitware.CMake"),
            "ninja" => Some("winget install Ninja-build.Ninja"),
            "make" => Some("winget install GnuWin32.Make"),
            "docker" => Some("winget install Docker.DockerDesktop"),
            _ => None,
        };
    }
    match executable {
        "dotnet" => Some("brew install --cask dotnet-sdk"),
        "cargo" | "rustc" => Some("curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"),
        "go" => Some("brew install go"),
        "npm" | "npx" => Some("brew install node"),
        "pnpm" => Some("brew install pnpm"),
        "yarn" => Some("brew install yarn"),
        "mvn" => Some("brew install maven"),
        "gradle" => Some("brew install gradle"),
        "java" | "javac" => Some("brew install openjdk"),
        "uv" => Some("brew install uv"),
        "poetry" => Some("brew install poetry"),
        "pytest" => Some("uv tool install pytest"),
        "uvicorn" => Some("uv tool install uvicorn"),
        "swift" | "make" => Some("xcode-select --install"),
        "flutter" => Some("brew install --cask flutter"),
        "dart" => Some("brew install dart-sdk"),
        "cmake" | "ctest" => Some("brew install cmake"),
        "ninja" => Some("brew install ninja"),
        "docker" => Some("brew install --cask docker"),
        _ => None,
    }
}

fn first_non_empty_line(text: &str) -> Option<String> {
    text.lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .map(|l| l.to_string())
}

fn extract_key_error_line(text: &str) -> Option<String> {
    let preferred = text.lines().map(|l| l.trim()).find(|l| {
        let lower = l.to_ascii_lowercase();
        !l.is_empty()
            && (lower.contains("error")
                || lower.contains("fatal")
                || lower.contains("failed")
                || lower.contains("exception")
                || lower.contains("missing"))
    });
    preferred
        .map(|s| s.to_string())
        .or_else(|| first_non_empty_line(text))
}
