use crate::models::{
    infer_user_home, is_windows_host, join_path, paths_equal, relative_subpath, split_extra_args,
    Ecosystem, ProjectProfile, RunMode, RunOutcome,
};
use crate::preflight::{check_dependencies, diagnose_failure, first_blocking_missing};
use macexplorer_plugin_sdk::{
    call_host, host, log_info, report_progress, ManagedProcessInfo, PluginProgress,
    ProcessExecResult, ProcessSpawnResult,
};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub executable: String,
    pub setting_key: Option<String>,
    pub args: Vec<String>,
    pub cwd: String,
}

impl CommandSpec {
    pub fn display_command(&self) -> String {
        let windows = is_windows_host();
        let mut parts = Vec::with_capacity(self.args.len() + 1);
        parts.push(self.executable.clone());
        for arg in &self.args {
            if arg.is_empty()
                || arg
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '$' | '&' | ';' | '|'))
            {
                if windows {
                    let escaped = arg.replace('"', "\\\"");
                    parts.push(format!("\"{escaped}\""));
                } else {
                    let escaped = arg.replace('\'', "'\\''");
                    parts.push(format!("'{escaped}'"));
                }
            } else {
                parts.push(arg.clone());
            }
        }
        parts.join(" ")
    }
}

pub fn setting_key_for_tool(tool: &str) -> Option<String> {
    let key = match tool {
        "dotnet" => "dotnetPath",
        "cargo" => "cargoPath",
        "rustc" => "rustcPath",
        "go" => "goPath",
        "npm" => "npmPath",
        "pnpm" => "pnpmPath",
        "yarn" => "yarnPath",
        "npx" => "npxPath",
        "mvn" => "mvnPath",
        "gradle" => "gradlePath",
        "java" => "javaPath",
        "javac" => "javacPath",
        "uv" => "uvPath",
        "poetry" => "poetryPath",
        "pytest" => "pytestPath",
        "uvicorn" => "uvicornPath",
        "swift" => "swiftPath",
        "flutter" => "flutterPath",
        "dart" => "dartPath",
        "cmake" => "cmakePath",
        "make" => "makePath",
        "ninja" => "ninjaPath",
        "ctest" => "ctestPath",
        "docker" => "dockerPath",
        _ => return None,
    };
    Some(key.to_string())
}

/// Common macOS installation paths for developer toolchains not present in GUI launchd PATH.
pub fn macos_candidate_paths(executable: &str, home: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let push_home = |vec: &mut Vec<String>, rel: &str| {
        if let Some(h) = home {
            vec.push(format!("{h}/{rel}"));
        }
    };

    match executable {
        "dotnet" => {
            push_home(&mut out, ".dotnet/dotnet");
            out.push("/usr/local/share/dotnet/dotnet".into());
            out.push("/opt/homebrew/bin/dotnet".into());
            out.push("/usr/local/bin/dotnet".into());
        }
        "cargo" | "rustc" => {
            push_home(&mut out, &format!(".cargo/bin/{executable}"));
            out.push(format!("/opt/homebrew/bin/{executable}"));
            out.push(format!("/usr/local/bin/{executable}"));
        }
        "go" => {
            out.push("/opt/homebrew/bin/go".into());
            out.push("/usr/local/go/bin/go".into());
            out.push("/usr/local/bin/go".into());
        }
        "npm" | "pnpm" | "yarn" | "npx" => {
            out.push(format!("/opt/homebrew/bin/{executable}"));
            out.push(format!("/opt/homebrew/opt/node@22/bin/{executable}"));
            out.push(format!("/opt/homebrew/opt/node@20/bin/{executable}"));
            out.push(format!("/usr/local/bin/{executable}"));
            push_home(&mut out, &format!(".volta/bin/{executable}"));
            push_home(&mut out, &format!(".local/share/pnpm/{executable}"));
            push_home(&mut out, &format!(".fnm/current/bin/{executable}"));
        }
        "java" | "javac" => {
            out.push(format!("/opt/homebrew/opt/openjdk/bin/{executable}"));
            out.push(format!("/opt/homebrew/opt/openjdk@21/bin/{executable}"));
            out.push(format!("/opt/homebrew/opt/openjdk@17/bin/{executable}"));
            out.push(format!("/opt/homebrew/bin/{executable}"));
            out.push(format!("/usr/local/bin/{executable}"));
        }
        "mvn" | "gradle" => {
            out.push(format!("/opt/homebrew/bin/{executable}"));
            out.push(format!("/usr/local/bin/{executable}"));
            push_home(&mut out, &format!(".sdkman/candidates/maven/current/bin/{executable}"));
            push_home(&mut out, &format!(".sdkman/candidates/gradle/current/bin/{executable}"));
        }
        "uv" | "poetry" | "pytest" | "uvicorn" => {
            push_home(&mut out, &format!(".local/bin/{executable}"));
            push_home(&mut out, &format!(".cargo/bin/{executable}"));
            out.push(format!("/opt/homebrew/bin/{executable}"));
            out.push(format!("/usr/local/bin/{executable}"));
        }
        "flutter" | "dart" => {
            push_home(&mut out, &format!("development/flutter/bin/{executable}"));
            push_home(&mut out, &format!("flutter/bin/{executable}"));
            out.push(format!("/opt/homebrew/bin/{executable}"));
            out.push(format!("/opt/homebrew/share/flutter/bin/{executable}"));
            out.push(format!("/usr/local/bin/{executable}"));
        }
        "cmake" | "ctest" | "ninja" | "make" => {
            out.push(format!("/opt/homebrew/bin/{executable}"));
            out.push(format!("/usr/local/bin/{executable}"));
            out.push(format!("/Applications/CMake.app/Contents/bin/{executable}"));
        }
        "docker" => {
            out.push("/usr/local/bin/docker".into());
            out.push("/opt/homebrew/bin/docker".into());
            out.push("/Applications/Docker.app/Contents/Resources/bin/docker".into());
            push_home(&mut out, ".docker/bin/docker");
        }
        "swift" => {
            out.push("/usr/bin/swift".into());
            out.push("/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/swift".into());
        }
        _ => {
            out.push(format!("/opt/homebrew/bin/{executable}"));
            out.push(format!("/usr/local/bin/{executable}"));
        }
    }
    out
}

fn call_process_exec_raw(
    executable: &str,
    setting_key: Option<&str>,
    args: &[&str],
    cwd: Option<&str>,
    timeout_seconds: i32,
) -> Result<ProcessExecResult, String> {
    let mut payload = json!({
        "executable": executable,
        "args": args,
        "timeoutSeconds": timeout_seconds.clamp(2, 600),
        "maxOutputBytes": 512 * 1024
    });
    if let Some(dir) = cwd {
        payload["cwd"] = json!(dir);
    }
    if let Some(key) = setting_key {
        payload["executableSettingKey"] = json!(key);
    }
    let raw = call_host("process.exec", &payload)?;
    serde_json::from_value(raw).map_err(|e| format!("Invalid process.exec response: {e}"))
}

/// Executes a whitelisted CLI tool with automatic macOS toolchain path discovery:
/// when the host's minimal GUI PATH cannot find a tool (e.g. `~/.dotnet/dotnet` or
/// `/usr/local/share/dotnet/dotnet`), automatically probes standard macOS locations via
/// `executableSettingKey` and caches the working path in plugin settings.
pub fn exec_tool_probe(
    executable: &str,
    setting_key: Option<&str>,
    args: &[&str],
    cwd: Option<&str>,
    timeout_seconds: i32,
) -> Result<ProcessExecResult, String> {
    let owned_key = setting_key
        .map(|s| s.to_string())
        .or_else(|| setting_key_for_tool(executable));
    let key_ref = owned_key.as_deref();

    let first = call_process_exec_raw(executable, key_ref, args, cwd, timeout_seconds)?;
    if !first.not_found {
        return Ok(first);
    }

    let Some(key) = key_ref else {
        return Ok(first);
    };

    // Only auto-probe if the user hasn't explicitly configured a non-empty custom path
    let existing = host::setting_get(key)
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if existing.is_some() {
        return Ok(first);
    }

    // Only auto-probe Homebrew/macOS locations on non-Windows hosts
    if is_windows_host() {
        return Ok(first);
    }

    let home = infer_user_home(cwd);
    let candidates = macos_candidate_paths(executable, home.as_deref());
    let storage_key = format!("settings:{key}");

    for candidate in candidates {
        if host::storage_set(&storage_key, &candidate).is_err() {
            break;
        }
        match call_process_exec_raw(executable, Some(key), args, cwd, timeout_seconds) {
            Ok(attempt) if !attempt.not_found => {
                log_info(&format!(
                    "[dev-launcher] 自动发现工具路径: {executable} -> {candidate}"
                ));
                return Ok(attempt);
            }
            _ => continue,
        }
    }

    // No candidate worked; leave setting clean
    let _ = host::storage_delete(&storage_key);
    Ok(first)
}

fn exec_spec(spec: &CommandSpec, timeout_seconds: i32) -> Result<ProcessExecResult, String> {
    let arg_refs: Vec<&str> = spec.args.iter().map(|s| s.as_str()).collect();
    exec_tool_probe(
        &spec.executable,
        spec.setting_key.as_deref(),
        &arg_refs,
        Some(&spec.cwd),
        timeout_seconds,
    )
}

fn spawn_spec(
    spec: &CommandSpec,
    label: &str,
    startup_wait_ms: i32,
) -> Result<ProcessSpawnResult, String> {
    let arg_refs: Vec<&str> = spec.args.iter().map(|s| s.as_str()).collect();
    let owned_key = spec
        .setting_key
        .clone()
        .or_else(|| setting_key_for_tool(&spec.executable));
    host::process_spawn(
        &spec.executable,
        &arg_refs,
        Some(&spec.cwd),
        Some(label),
        owned_key.as_deref(),
        Some(startup_wait_ms),
    )
}

pub fn list_managed_jobs(include_exited: bool) -> Vec<ManagedProcessInfo> {
    host::process_list(include_exited).unwrap_or_default()
}

pub fn find_running_job_for_project<'a>(
    jobs: &'a [ManagedProcessInfo],
    project_root: &str,
) -> Option<&'a ManagedProcessInfo> {
    jobs.iter().find(|j| {
        if !j.running {
            return false;
        }
        if paths_equal(&j.cwd, project_root) {
            return true;
        }
        if let Ok(rel) = host::path_relative(project_root, &j.cwd) {
            return rel.is_within_root;
        }
        let rel = relative_subpath(project_root, &j.cwd);
        rel == "." || (!rel.is_empty() && !rel.starts_with('/') && !crate::models::is_windows_like_path(&rel))
    })
}

pub fn stop_managed_job(job_id: &str) -> Result<macexplorer_plugin_sdk::ProcessStopResult, String> {
    host::process_stop(job_id)
}

pub fn read_managed_logs(job_id: &str) -> Option<macexplorer_plugin_sdk::ProcessLogsResult> {
    host::process_read_logs(job_id, 0, Some(128 * 1024)).ok()
}

/// Computes the exact ordered sequence of `(stage_name, CommandSpec)` for any ecosystem & mode.
/// Every step executes directly inside the target's exact `work_dir`.
pub fn plan_execution_steps(
    profile: &ProjectProfile,
    mode: RunMode,
    target_id: &str,
    build_config: &str,
    extra_args: &str,
    clean_before_build: bool,
) -> Vec<(String, CommandSpec)> {
    let extra = split_extra_args(extra_args);
    let target_obj = profile.find_target(target_id);
    let work_dir = profile.resolve_work_dir(target_id);
    let project_file = target_obj.and_then(|t| t.project_file.clone());
    let is_release = build_config.eq_ignore_ascii_case("Release");
    let cfg = if is_release { "Release" } else { "Debug" };

    let make_spec = |exe: &str, args: Vec<String>, cwd: String| CommandSpec {
        executable: exe.to_string(),
        setting_key: setting_key_for_tool(exe),
        args,
        cwd,
    };

    match profile.ecosystem {
        Ecosystem::DotNet => {
            let build_args = |no_inc: bool| {
                let mut a = vec!["build".to_string()];
                if let Some(ref pf) = project_file {
                    a.push(pf.clone());
                }
                a.push("-c".into());
                a.push(cfg.into());
                if no_inc {
                    a.push("--no-incremental".into());
                }
                a
            };

            let run_args = |no_build: bool| {
                let mut a = vec!["run".to_string()];
                if no_build {
                    a.push("--no-build".into());
                }
                a.push("-c".into());
                a.push(cfg.into());
                if let Some(ref pf) = project_file {
                    a.push("--project".into());
                    a.push(pf.clone());
                }
                if !extra.is_empty() {
                    a.push("--".into());
                    a.extend(extra.clone());
                }
                a
            };

            match mode {
                RunMode::DirectRun => vec![(
                    "直接启动 (.NET)".into(),
                    make_spec("dotnet", run_args(true), work_dir),
                )],
                RunMode::RebuildAndRun => vec![
                    (
                        "重新编译 (.NET)".into(),
                        make_spec("dotnet", build_args(clean_before_build), work_dir.clone()),
                    ),
                    (
                        "启动应用 (.NET)".into(),
                        make_spec("dotnet", run_args(true), work_dir),
                    ),
                ],
                RunMode::BuildOnly => vec![(
                    "编译项目 (.NET)".into(),
                    make_spec("dotnet", build_args(clean_before_build), work_dir),
                )],
                RunMode::InstallDeps => {
                    let mut a = vec!["restore".to_string()];
                    if let Some(ref pf) = project_file {
                        a.push(pf.clone());
                    }
                    vec![("还原 NuGet 依赖".into(), make_spec("dotnet", a, work_dir))]
                }
                RunMode::Test => {
                    let mut a = vec!["test".to_string()];
                    if let Some(ref pf) = project_file {
                        a.push(pf.clone());
                    }
                    a.push("-c".into());
                    a.push(cfg.into());
                    vec![("运行 .NET 测试".into(), make_spec("dotnet", a, work_dir))]
                }
            }
        }

        Ecosystem::JavaScript => {
            let pm = profile.package_manager.as_deref().unwrap_or("npm");
            let script = if target_id.is_empty() || target_id == "default" {
                "dev"
            } else {
                target_id
            };

            let run_script_args = |s: &str, with_extra: bool| {
                let mut a = vec!["run".to_string(), s.to_string()];
                if s == "tauri" {
                    if pm == "npm" {
                        a.push("--".into());
                    }
                    a.push("dev".into());
                }
                if with_extra && !extra.is_empty() {
                    if pm == "npm" && s != "tauri" {
                        a.push("--".into());
                    }
                    a.extend(extra.clone());
                }
                a
            };

            match mode {
                RunMode::DirectRun => vec![(
                    format!("启动脚本 ({script})"),
                    make_spec(pm, run_script_args(script, true), work_dir),
                )],
                RunMode::RebuildAndRun => {
                    let mut steps = Vec::new();
                    let has_nm = host::fs_stat(&join_path(&work_dir, "node_modules"))
                        .map(|s| s.exists && s.is_directory)
                        .unwrap_or(false);
                    if !has_nm || clean_before_build {
                        steps.push((
                            format!("安装依赖 ({pm} install)"),
                            make_spec(pm, vec!["install".into()], work_dir.clone()),
                        ));
                    }
                    if script != "build" {
                        steps.push((
                            format!("构建项目 ({pm} run build)"),
                            make_spec(pm, vec!["run".into(), "build".into()], work_dir.clone()),
                        ));
                    }
                    steps.push((
                        format!("启动脚本 ({script})"),
                        make_spec(pm, run_script_args(script, true), work_dir),
                    ));
                    steps
                }
                RunMode::BuildOnly => vec![(
                    format!("构建项目 ({pm} run build)"),
                    make_spec(pm, vec!["run".into(), "build".into()], work_dir),
                )],
                RunMode::InstallDeps => vec![(
                    format!("安装依赖 ({pm} install)"),
                    make_spec(pm, vec!["install".into()], work_dir),
                )],
                RunMode::Test => vec![(
                    format!("运行测试 ({pm} test)"),
                    make_spec(pm, vec!["test".into()], work_dir),
                )],
            }
        }

        Ecosystem::Rust => {
            let bin_name = target_id.strip_prefix("bin:");

            let build_args = || {
                let mut a = vec!["build".to_string()];
                if is_release {
                    a.push("--release".into());
                }
                if let Some(bin) = bin_name {
                    a.push("--bin".into());
                    a.push(bin.into());
                }
                a
            };

            let run_args = || {
                let mut a = vec!["run".to_string()];
                if is_release {
                    a.push("--release".into());
                }
                if let Some(bin) = bin_name {
                    a.push("--bin".into());
                    a.push(bin.into());
                }
                if !extra.is_empty() {
                    a.push("--".into());
                    a.extend(extra.clone());
                }
                a
            };

            match mode {
                RunMode::DirectRun => {
                    vec![("启动 Rust 应用".into(), make_spec("cargo", run_args(), work_dir))]
                }
                RunMode::RebuildAndRun => {
                    let mut steps = Vec::new();
                    if clean_before_build {
                        steps.push((
                            "清理构建缓存".into(),
                            make_spec("cargo", vec!["clean".into()], work_dir.clone()),
                        ));
                    }
                    steps.push((
                        "编译 Rust 项目".into(),
                        make_spec("cargo", build_args(), work_dir.clone()),
                    ));
                    steps.push((
                        "启动 Rust 应用".into(),
                        make_spec("cargo", run_args(), work_dir),
                    ));
                    steps
                }
                RunMode::BuildOnly => {
                    let mut steps = Vec::new();
                    if clean_before_build {
                        steps.push((
                            "清理构建缓存".into(),
                            make_spec("cargo", vec!["clean".into()], work_dir.clone()),
                        ));
                    }
                    steps.push((
                        "编译 Rust 项目".into(),
                        make_spec("cargo", build_args(), work_dir),
                    ));
                    steps
                }
                RunMode::InstallDeps => vec![(
                    "拉取 Crates 依赖".into(),
                    make_spec("cargo", vec!["fetch".into()], work_dir),
                )],
                RunMode::Test => vec![(
                    "运行 Rust 测试".into(),
                    make_spec("cargo", vec!["test".into()], work_dir),
                )],
            }
        }

        Ecosystem::Go => {
            let pkg = if target_id.is_empty() || target_id == "default" {
                "."
            } else {
                target_id
            };
            let mut run_args = vec!["run".to_string(), pkg.to_string()];
            run_args.extend(extra);

            match mode {
                RunMode::DirectRun => {
                    vec![("启动 Go 应用".into(), make_spec("go", run_args, work_dir))]
                }
                RunMode::RebuildAndRun => vec![
                    (
                        "编译 Go 包".into(),
                        make_spec("go", vec!["build".into(), "./...".into()], work_dir.clone()),
                    ),
                    ("启动 Go 应用".into(), make_spec("go", run_args, work_dir)),
                ],
                RunMode::BuildOnly => vec![(
                    "编译 Go 包".into(),
                    make_spec("go", vec!["build".into(), "./...".into()], work_dir),
                )],
                RunMode::InstallDeps => vec![(
                    "下载 Go 模块依赖".into(),
                    make_spec("go", vec!["mod".into(), "download".into()], work_dir),
                )],
                RunMode::Test => vec![(
                    "运行 Go 测试".into(),
                    make_spec("go", vec!["test".into(), "./...".into()], work_dir),
                )],
            }
        }

        Ecosystem::Java => {
            let pm = profile.package_manager.as_deref().unwrap_or("mvn");
            let goal = if target_id.is_empty() || target_id == "default" {
                if pm == "gradle" {
                    "run"
                } else {
                    "spring-boot:run"
                }
            } else {
                target_id
            };
            let mut run_args = vec![goal.to_string()];
            run_args.extend(extra);

            if pm == "gradle" {
                match mode {
                    RunMode::DirectRun => vec![(
                        format!("启动 Gradle ({goal})"),
                        make_spec("gradle", run_args, work_dir),
                    )],
                    RunMode::RebuildAndRun => {
                        let mut b = Vec::new();
                        if clean_before_build {
                            b.push("clean".into());
                        }
                        b.extend(["build".into(), "-x".into(), "test".into()]);
                        vec![
                            ("编译 Gradle 项目".into(), make_spec("gradle", b, work_dir.clone())),
                            (
                                format!("启动 Gradle ({goal})"),
                                make_spec("gradle", run_args, work_dir),
                            ),
                        ]
                    }
                    RunMode::BuildOnly => vec![(
                        "编译 Gradle 项目".into(),
                        make_spec(
                            "gradle",
                            vec!["build".into(), "-x".into(), "test".into()],
                            work_dir,
                        ),
                    )],
                    RunMode::InstallDeps => vec![(
                        "刷新 Gradle 依赖".into(),
                        make_spec("gradle", vec!["dependencies".into()], work_dir),
                    )],
                    RunMode::Test => vec![(
                        "运行 Gradle 测试".into(),
                        make_spec("gradle", vec!["test".into()], work_dir),
                    )],
                }
            } else {
                match mode {
                    RunMode::DirectRun => vec![(
                        format!("启动 Maven ({goal})"),
                        make_spec("mvn", run_args, work_dir),
                    )],
                    RunMode::RebuildAndRun => {
                        let mut b = Vec::new();
                        if clean_before_build {
                            b.push("clean".into());
                        }
                        b.push("compile".into());
                        vec![
                            ("编译 Maven 项目".into(), make_spec("mvn", b, work_dir.clone())),
                            (
                                format!("启动 Maven ({goal})"),
                                make_spec("mvn", run_args, work_dir),
                            ),
                        ]
                    }
                    RunMode::BuildOnly => vec![(
                        "编译 Maven 项目".into(),
                        make_spec("mvn", vec!["compile".into()], work_dir),
                    )],
                    RunMode::InstallDeps => vec![(
                        "拉取 Maven 依赖".into(),
                        make_spec("mvn", vec!["dependency:resolve".into()], work_dir),
                    )],
                    RunMode::Test => vec![(
                        "运行 Maven 测试".into(),
                        make_spec("mvn", vec!["test".into()], work_dir),
                    )],
                }
            }
        }

        Ecosystem::Python => {
            let pm = profile.package_manager.as_deref().unwrap_or("uv");
            let sync_cmd = || {
                if pm == "poetry" {
                    make_spec("poetry", vec!["install".into()], work_dir.clone())
                } else {
                    make_spec("uv", vec!["sync".into()], work_dir.clone())
                }
            };
            let run_spec = || {
                if target_id == "uvicorn" {
                    let mut a = vec!["main:app".into(), "--reload".into()];
                    a.extend(extra.clone());
                    make_spec("uvicorn", a, work_dir.clone())
                } else if target_id == "django" {
                    let mut a = vec!["run".into(), "manage.py".into(), "runserver".into()];
                    a.extend(extra.clone());
                    make_spec(pm, a, work_dir.clone())
                } else if target_id == "pytest" {
                    let mut a = vec!["run".into(), "pytest".into()];
                    a.extend(extra.clone());
                    make_spec(pm, a, work_dir.clone())
                } else {
                    let entry = if target_id.is_empty() || target_id == "default" {
                        "main.py"
                    } else {
                        target_id
                    };
                    let mut a = vec!["run".into(), entry.into()];
                    a.extend(extra.clone());
                    make_spec(pm, a, work_dir.clone())
                }
            };

            match mode {
                RunMode::DirectRun => vec![("启动 Python 应用".into(), run_spec())],
                RunMode::RebuildAndRun => vec![
                    ("同步 Python 依赖".into(), sync_cmd()),
                    ("启动 Python 应用".into(), run_spec()),
                ],
                RunMode::BuildOnly | RunMode::InstallDeps => {
                    vec![("同步 Python 依赖".into(), sync_cmd())]
                }
                RunMode::Test => vec![(
                    "运行 Pytest".into(),
                    make_spec(pm, vec!["run".into(), "pytest".into()], work_dir),
                )],
            }
        }

        Ecosystem::Swift => {
            let has_target = !target_id.is_empty() && target_id != "default";
            let build_args = || {
                let mut a = vec!["build".to_string()];
                if is_release {
                    a.extend(["-c".into(), "release".into()]);
                }
                a
            };
            let run_args = |skip_build: bool| {
                let mut a = vec!["run".to_string()];
                if skip_build {
                    a.push("--skip-build".into());
                }
                if is_release {
                    a.extend(["-c".into(), "release".into()]);
                }
                if has_target {
                    a.push(target_id.to_string());
                }
                a.extend(extra.clone());
                a
            };

            match mode {
                RunMode::DirectRun => {
                    vec![("启动 Swift 应用".into(), make_spec("swift", run_args(true), work_dir))]
                }
                RunMode::RebuildAndRun => {
                    let mut steps = Vec::new();
                    if clean_before_build {
                        steps.push((
                            "清理 Swift 缓存".into(),
                            make_spec("swift", vec!["package".into(), "clean".into()], work_dir.clone()),
                        ));
                    }
                    steps.push((
                        "编译 Swift 包".into(),
                        make_spec("swift", build_args(), work_dir.clone()),
                    ));
                    steps.push((
                        "启动 Swift 应用".into(),
                        make_spec("swift", run_args(true), work_dir),
                    ));
                    steps
                }
                RunMode::BuildOnly => {
                    vec![("编译 Swift 包".into(), make_spec("swift", build_args(), work_dir))]
                }
                RunMode::InstallDeps => vec![(
                    "解析 Swift 依赖".into(),
                    make_spec("swift", vec!["package".into(), "resolve".into()], work_dir),
                )],
                RunMode::Test => {
                    vec![("运行 Swift 测试".into(), make_spec("swift", vec!["test".into()], work_dir))]
                }
            }
        }

        Ecosystem::Flutter => {
            let run_args = || {
                let mut a = vec!["run".to_string()];
                if !target_id.is_empty() && target_id != "default" {
                    a.extend(["-d".into(), target_id.to_string()]);
                }
                a.extend(extra.clone());
                a
            };
            match mode {
                RunMode::DirectRun => {
                    vec![("启动 Flutter App".into(), make_spec("flutter", run_args(), work_dir))]
                }
                RunMode::RebuildAndRun => {
                    let mut steps = Vec::new();
                    if clean_before_build {
                        steps.push((
                            "清理 Flutter 构建".into(),
                            make_spec("flutter", vec!["clean".into()], work_dir.clone()),
                        ));
                    }
                    steps.push((
                        "拉取 Pub 依赖".into(),
                        make_spec("flutter", vec!["pub".into(), "get".into()], work_dir.clone()),
                    ));
                    steps.push((
                        "启动 Flutter App".into(),
                        make_spec("flutter", run_args(), work_dir),
                    ));
                    steps
                }
                RunMode::BuildOnly => vec![(
                    "构建 Flutter (macOS)".into(),
                    make_spec("flutter", vec!["build".into(), "macos".into()], work_dir),
                )],
                RunMode::InstallDeps => vec![(
                    "拉取 Pub 依赖".into(),
                    make_spec("flutter", vec!["pub".into(), "get".into()], work_dir),
                )],
                RunMode::Test => vec![(
                    "运行 Flutter 测试".into(),
                    make_spec("flutter", vec!["test".into()], work_dir),
                )],
            }
        }

        Ecosystem::Dart => {
            let mut run_args = vec!["run".to_string()];
            run_args.extend(extra);
            match mode {
                RunMode::DirectRun => {
                    vec![("启动 Dart 应用".into(), make_spec("dart", run_args, work_dir))]
                }
                RunMode::RebuildAndRun => vec![
                    (
                        "拉取 Dart 依赖".into(),
                        make_spec("dart", vec!["pub".into(), "get".into()], work_dir.clone()),
                    ),
                    ("启动 Dart 应用".into(), make_spec("dart", run_args, work_dir)),
                ],
                RunMode::BuildOnly => vec![(
                    "静态分析 Dart".into(),
                    make_spec("dart", vec!["analyze".into()], work_dir),
                )],
                RunMode::InstallDeps => vec![(
                    "拉取 Dart 依赖".into(),
                    make_spec("dart", vec!["pub".into(), "get".into()], work_dir),
                )],
                RunMode::Test => vec![(
                    "运行 Dart 测试".into(),
                    make_spec("dart", vec!["test".into()], work_dir),
                )],
            }
        }

        Ecosystem::Cpp => {
            let pm = profile.package_manager.as_deref().unwrap_or("cmake");
            if pm == "cmake" {
                let build_dir_exists = host::fs_stat(&join_path(&work_dir, "build"))
                    .map(|s| s.exists && s.is_directory)
                    .unwrap_or(false);
                let configure_spec = || {
                    make_spec(
                        "cmake",
                        vec![
                            "-B".into(),
                            "build".into(),
                            format!("-DCMAKE_BUILD_TYPE={cfg}"),
                        ],
                        work_dir.clone(),
                    )
                };
                let build_spec = |clean_first: bool| {
                    let mut a = vec!["--build".into(), "build".into()];
                    if clean_first {
                        a.push("--clean-first".into());
                    }
                    a.extend(extra.clone());
                    make_spec("cmake", a, work_dir.clone())
                };
                match mode {
                    RunMode::DirectRun => {
                        if target_id == "ctest" {
                            vec![(
                                "运行 CTest".into(),
                                make_spec(
                                    "ctest",
                                    vec![
                                        "--test-dir".into(),
                                        "build".into(),
                                        "--output-on-failure".into(),
                                    ],
                                    work_dir,
                                ),
                            )]
                        } else {
                            let mut steps = Vec::new();
                            if !build_dir_exists {
                                steps.push(("配置 CMake (build/)".into(), configure_spec()));
                            }
                            steps.push(("构建 CMake 目标".into(), build_spec(false)));
                            steps
                        }
                    }
                    RunMode::RebuildAndRun => vec![
                        ("配置 CMake (build/)".into(), configure_spec()),
                        ("重新编译 CMake".into(), build_spec(clean_before_build)),
                    ],
                    RunMode::BuildOnly => {
                        let mut steps = Vec::new();
                        if !build_dir_exists {
                            steps.push(("配置 CMake (build/)".into(), configure_spec()));
                        }
                        steps.push(("构建 CMake 目标".into(), build_spec(clean_before_build)));
                        steps
                    }
                    RunMode::InstallDeps => vec![("配置 CMake (build/)".into(), configure_spec())],
                    RunMode::Test => vec![(
                        "运行 CTest".into(),
                        make_spec(
                            "ctest",
                            vec![
                                "--test-dir".into(),
                                "build".into(),
                                "--output-on-failure".into(),
                            ],
                            work_dir,
                        ),
                    )],
                }
            } else {
                let mut make_run_args = if target_id == "run" {
                    vec!["run".to_string()]
                } else {
                    Vec::new()
                };
                make_run_args.extend(extra);
                match mode {
                    RunMode::DirectRun => {
                        vec![("执行 Make".into(), make_spec("make", make_run_args, work_dir))]
                    }
                    RunMode::RebuildAndRun => {
                        let mut steps = Vec::new();
                        if clean_before_build {
                            steps.push((
                                "清理 Make 产物".into(),
                                make_spec("make", vec!["clean".into()], work_dir.clone()),
                            ));
                        }
                        steps.push(("编译 Make".into(), make_spec("make", vec![], work_dir.clone())));
                        if target_id == "run" {
                            steps.push((
                                "启动 Make run".into(),
                                make_spec("make", make_run_args, work_dir),
                            ));
                        }
                        steps
                    }
                    RunMode::BuildOnly | RunMode::InstallDeps => {
                        vec![("编译 Make".into(), make_spec("make", vec![], work_dir))]
                    }
                    RunMode::Test => vec![(
                        "运行 Make test".into(),
                        make_spec("make", vec!["test".into()], work_dir),
                    )],
                }
            }
        }

        Ecosystem::Docker => match mode {
            RunMode::DirectRun => match target_id {
                "compose-up-d" => vec![(
                    "后台启动 Compose".into(),
                    make_spec("docker", vec!["compose".into(), "up".into(), "-d".into()], work_dir),
                )],
                "compose-down" => vec![(
                    "停止 Compose 容器".into(),
                    make_spec("docker", vec!["compose".into(), "down".into()], work_dir),
                )],
                "dockerfile" => vec![(
                    "构建 Docker 镜像".into(),
                    make_spec("docker", vec!["build".into(), ".".into()], work_dir),
                )],
                _ => {
                    let mut a = vec!["compose".into(), "up".into()];
                    a.extend(extra);
                    vec![("启动 Docker Compose".into(), make_spec("docker", a, work_dir))]
                }
            },
            RunMode::RebuildAndRun => match target_id {
                "compose-up-d" => vec![(
                    "重建并后台启动 Compose".into(),
                    make_spec(
                        "docker",
                        vec!["compose".into(), "up".into(), "-d".into(), "--build".into()],
                        work_dir,
                    ),
                )],
                "dockerfile" => vec![(
                    "无缓存重建 Docker 镜像".into(),
                    make_spec(
                        "docker",
                        vec!["build".into(), "--no-cache".into(), ".".into()],
                        work_dir,
                    ),
                )],
                _ => {
                    let mut a = vec!["compose".into(), "up".into(), "--build".into()];
                    a.extend(extra);
                    vec![("重建并启动 Compose".into(), make_spec("docker", a, work_dir))]
                }
            },
            RunMode::BuildOnly => {
                if target_id == "dockerfile" {
                    vec![(
                        "构建 Docker 镜像".into(),
                        make_spec("docker", vec!["build".into(), ".".into()], work_dir),
                    )]
                } else {
                    vec![(
                        "构建 Compose 镜像".into(),
                        make_spec("docker", vec!["compose".into(), "build".into()], work_dir),
                    )]
                }
            }
            RunMode::InstallDeps => vec![(
                "拉取 Compose 镜像".into(),
                make_spec("docker", vec!["compose".into(), "pull".into()], work_dir),
            )],
            RunMode::Test => vec![(
                "校验 Compose 配置".into(),
                make_spec("docker", vec!["compose".into(), "config".into()], work_dir),
            )],
        },

        Ecosystem::Unknown => Vec::new(),
    }
}

/// Formats the combined human-readable shell command preview for the planned steps.
pub fn preview_command_line(
    profile: &ProjectProfile,
    mode: RunMode,
    target_id: &str,
    build_config: &str,
    extra_args: &str,
    clean_before_build: bool,
) -> String {
    let steps = plan_execution_steps(
        profile,
        mode,
        target_id,
        build_config,
        extra_args,
        clean_before_build,
    );
    if steps.is_empty() {
        return "未识别到可执行的启动命令".into();
    }
    steps
        .iter()
        .map(|(_, spec)| spec.display_command())
        .collect::<Vec<_>>()
        .join(" && ")
}

/// Runs pre-flight dependency checks and then executes every planned step sequentially.
pub fn execute_project(
    profile: &ProjectProfile,
    mode: RunMode,
    target_id: &str,
    build_config: &str,
    extra_args: &str,
    clean_before_build: bool,
    timeout_seconds: i32,
) -> RunOutcome {
    let work_dir = profile.resolve_work_dir(target_id);
    let cmd_preview = preview_command_line(
        profile,
        mode,
        target_id,
        build_config,
        extra_args,
        clean_before_build,
    );

    report_progress(&PluginProgress {
        message: format!("正在检测 {} 底层依赖…", profile.name),
        percent: Some(15.0),
        show_in_task_panel: false,
        task_title: None,
    });

    let deps = check_dependencies(profile, mode, target_id, build_config);
    if let Some(missing) = first_blocking_missing(&deps) {
        let diag = crate::models::DiagnosticHint {
            title: format!("缺少必要依赖：{}", missing.name),
            summary: missing.detail.clone(),
            reason: missing.detail.clone(),
            fix_command: missing.install_hint.clone(),
            suggest_settings: missing.setting_key.is_some(),
            suggest_rebuild: missing.id == "dotnet-artifacts",
            suggest_install_deps: matches!(missing.id.as_str(), "node-modules" | "dart-packages"),
            suggest_terminal: profile.ecosystem == Ecosystem::Python,
        };
        return RunOutcome {
            ok: false,
            running: false,
            job_id: None,
            pid: None,
            timed_out: false,
            exit_code: -1,
            mode,
            stage: "启动前依赖检测".into(),
            work_dir,
            command_display: cmd_preview,
            stdout: String::new(),
            stderr: missing.detail.clone(),
            summary: format!("依赖缺失：{}", missing.name),
            diagnostic: Some(diag),
        };
    }

    let steps = plan_execution_steps(
        profile,
        mode,
        target_id,
        build_config,
        extra_args,
        clean_before_build,
    );
    if steps.is_empty() {
        return RunOutcome {
            ok: false,
            running: false,
            job_id: None,
            pid: None,
            timed_out: false,
            exit_code: -1,
            mode,
            stage: "生成启动命令".into(),
            work_dir,
            command_display: cmd_preview,
            stdout: String::new(),
            stderr: "当前目录未识别为受支持的开发项目类型。".into(),
            summary: "未识别的项目类型".into(),
            diagnostic: None,
        };
    }

    // If launching/rebuilding a project that already has a managed background job, stop old instance first.
    if matches!(mode, RunMode::DirectRun | RunMode::RebuildAndRun) {
        let jobs = list_managed_jobs(false);
        if let Some(old_job) = find_running_job_for_project(&jobs, &profile.root) {
            let _ = stop_managed_job(&old_job.job_id);
        }
    }

    let mut merged_stdout = String::new();
    let mut merged_stderr = String::new();
    let total = steps.len();
    let use_managed_spawn_for_final = matches!(mode, RunMode::DirectRun | RunMode::RebuildAndRun)
        && !matches!(
            (profile.ecosystem, target_id),
            (Ecosystem::Docker, "compose-up-d" | "compose-down" | "dockerfile")
                | (Ecosystem::Cpp, "cmake-build" | "ctest")
        );

    for (idx, (stage_name, spec)) in steps.iter().enumerate() {
        let is_final_launch = idx + 1 == total && use_managed_spawn_for_final;
        let pct = 25.0 + ((idx as f64) / (total as f64)) * 65.0;
        let cmd_str = spec.display_command();
        log_info(&format!(
            "[dev-launcher] [{cwd}] {stage_name}: {cmd_str}",
            cwd = spec.cwd
        ));
        report_progress(&PluginProgress {
            message: format!("[{}/{}] {}…", idx + 1, total, stage_name),
            percent: Some(pct),
            show_in_task_panel: !is_final_launch,
            task_title: Some(format!("{} · {}", profile.name, mode.label())),
        });

        if is_final_launch {
            let label = format!("{} ({})", profile.name, target_id);
            let mut spawn_res = spawn_spec(spec, &label, 650);

            if let Ok(ref s) = spawn_res {
                if !s.not_found
                    && !s.running
                    && s.exit_code.unwrap_or(-1) != 0
                    && is_dotnet_stale_launch_profile_text(profile, spec, &s.output, &s.stderr)
                {
                    let fallback_spec = with_dotnet_no_launch_profile(spec);
                    log_info(&format!(
                        "[dev-launcher] 检测到 launchSettings.json 路径不存在，改用 --no-launch-profile 后台启动: {}",
                        fallback_spec.display_command()
                    ));
                    merged_stdout.push_str(
                        "[自动重试] launchSettings.json 指向的路径不存在，已改用 --no-launch-profile 直接启动编译产物\n",
                    );
                    spawn_res = spawn_spec(&fallback_spec, &label, 650);
                }
            }

            match spawn_res {
                Ok(s) => {
                    if !s.output.trim().is_empty() {
                        if total > 1 {
                            merged_stdout.push_str(&format!("[{stage_name}]\n"));
                        }
                        merged_stdout.push_str(s.output.trim_end());
                        merged_stdout.push('\n');
                    }
                    if !s.stderr.trim().is_empty() {
                        merged_stderr.push_str(s.stderr.trim_end());
                        merged_stderr.push('\n');
                    }
                    if s.not_found {
                        let fake_exec = ProcessExecResult {
                            not_found: true,
                            executable: s.executable.clone(),
                            resolved_path: s.resolved_path.clone(),
                            exit_code: -1,
                            stdout: s.output.clone(),
                            stderr: s.stderr.clone(),
                            timed_out: false,
                            truncated: false,
                        };
                        let diag = diagnose_failure(profile, mode, &fake_exec, timeout_seconds);
                        return RunOutcome {
                            ok: false,
                            running: false,
                            job_id: None,
                            pid: None,
                            timed_out: false,
                            exit_code: -1,
                            mode,
                            stage: stage_name.clone(),
                            work_dir,
                            command_display: cmd_preview,
                            stdout: merged_stdout,
                            stderr: merged_stderr,
                            summary: diag.title.clone(),
                            diagnostic: Some(diag),
                        };
                    }
                    if s.running {
                        return RunOutcome {
                            ok: true,
                            running: true,
                            job_id: Some(s.job_id.clone()),
                            pid: Some(s.pid),
                            timed_out: false,
                            exit_code: 0,
                            mode,
                            stage: stage_name.clone(),
                            work_dir,
                            command_display: cmd_preview,
                            stdout: merged_stdout,
                            stderr: merged_stderr,
                            summary: format!("运行中 (PID {})", s.pid),
                            diagnostic: None,
                        };
                    }
                    let code = s.exit_code.unwrap_or(0);
                    if code == 0 {
                        return RunOutcome {
                            ok: true,
                            running: false,
                            job_id: Some(s.job_id),
                            pid: Some(s.pid),
                            timed_out: false,
                            exit_code: 0,
                            mode,
                            stage: stage_name.clone(),
                            work_dir,
                            command_display: cmd_preview,
                            stdout: merged_stdout,
                            stderr: merged_stderr,
                            summary: format!("{}成功（退出码 0）", mode.label()),
                            diagnostic: None,
                        };
                    }
                    let fake_exec = ProcessExecResult {
                        not_found: false,
                        executable: s.executable.clone(),
                        resolved_path: s.resolved_path.clone(),
                        exit_code: code,
                        stdout: s.output.clone(),
                        stderr: if s.stderr.is_empty() { s.output.clone() } else { s.stderr.clone() },
                        timed_out: false,
                        truncated: false,
                    };
                    let diag = diagnose_failure(profile, mode, &fake_exec, timeout_seconds);
                    return RunOutcome {
                        ok: false,
                        running: false,
                        job_id: Some(s.job_id),
                        pid: Some(s.pid),
                        timed_out: false,
                        exit_code: code,
                        mode,
                        stage: stage_name.clone(),
                        work_dir,
                        command_display: cmd_preview,
                        stdout: merged_stdout,
                        stderr: merged_stderr,
                        summary: diag.title.clone(),
                        diagnostic: Some(diag),
                    };
                }
                Err(err) if err.contains("不支持的宿主能力调用") || err.contains("unexpected") => {
                    // Older host without `process.spawn`: gracefully fall back to synchronous `process.exec`.
                }
                Err(err) => {
                    return RunOutcome {
                        ok: false,
                        running: false,
                        job_id: None,
                        pid: None,
                        timed_out: false,
                        exit_code: -1,
                        mode,
                        stage: stage_name.clone(),
                        work_dir,
                        command_display: cmd_preview,
                        stdout: merged_stdout,
                        stderr: err.clone(),
                        summary: format!("{stage_name}启动失败"),
                        diagnostic: Some(crate::models::DiagnosticHint {
                            title: format!("{stage_name}启动异常"),
                            summary: err.clone(),
                            reason: err,
                            fix_command: None,
                            suggest_settings: true,
                            suggest_rebuild: false,
                            suggest_install_deps: false,
                            suggest_terminal: true,
                        }),
                    };
                }
            }
        }

        let mut exec_result = exec_spec(spec, timeout_seconds);

        if let Ok(ref res) = exec_result {
            if is_dotnet_stale_launch_profile_error(profile, spec, res) {
                let fallback_spec = with_dotnet_no_launch_profile(spec);
                log_info(&format!(
                    "[dev-launcher] 检测到 launchSettings.json 可执行路径不存在，自动改用 --no-launch-profile 重试: {}",
                    fallback_spec.display_command()
                ));
                merged_stdout.push_str(
                    "[自动重试] launchSettings.json 指向的路径不存在，已改用 --no-launch-profile 直接启动编译产物\n",
                );
                exec_result = exec_spec(&fallback_spec, timeout_seconds);
            }
        }

        match exec_result {
            Ok(res) => {
                if !res.stdout.trim().is_empty() {
                    if total > 1 {
                        merged_stdout.push_str(&format!("[{stage_name}]\n"));
                    }
                    merged_stdout.push_str(res.stdout.trim_end());
                    merged_stdout.push('\n');
                }
                if !res.stderr.trim().is_empty() {
                    if total > 1 {
                        merged_stderr.push_str(&format!("[{stage_name}]\n"));
                    }
                    merged_stderr.push_str(res.stderr.trim_end());
                    merged_stderr.push('\n');
                }

                if res.not_found || res.timed_out || res.exit_code != 0 {
                    let diag = diagnose_failure(profile, mode, &res, timeout_seconds);
                    let summary = diag.title.clone();
                    return RunOutcome {
                        ok: false,
                        running: false,
                        job_id: None,
                        pid: None,
                        timed_out: res.timed_out,
                        exit_code: res.exit_code,
                        mode,
                        stage: stage_name.clone(),
                        work_dir,
                        command_display: cmd_preview,
                        stdout: merged_stdout,
                        stderr: merged_stderr,
                        summary,
                        diagnostic: Some(diag),
                    };
                }
            }
            Err(err) => {
                return RunOutcome {
                    ok: false,
                    running: false,
                    job_id: None,
                    pid: None,
                    timed_out: false,
                    exit_code: -1,
                    mode,
                    stage: stage_name.clone(),
                    work_dir,
                    command_display: cmd_preview,
                    stdout: merged_stdout,
                    stderr: err.clone(),
                    summary: format!("{stage_name}调用失败"),
                    diagnostic: Some(crate::models::DiagnosticHint {
                        title: format!("{stage_name}宿主调用异常"),
                        summary: err.clone(),
                        reason: err,
                        fix_command: None,
                        suggest_settings: true,
                        suggest_rebuild: false,
                        suggest_install_deps: false,
                        suggest_terminal: true,
                    }),
                };
            }
        }
    }

    report_progress(&PluginProgress {
        message: format!("{} 完成", mode.label()),
        percent: Some(100.0),
        show_in_task_panel: false,
        task_title: None,
    });

    RunOutcome {
        ok: true,
        running: false,
        job_id: None,
        pid: None,
        timed_out: false,
        exit_code: 0,
        mode,
        stage: mode.label().into(),
        work_dir,
        command_display: cmd_preview,
        stdout: merged_stdout,
        stderr: merged_stderr,
        summary: format!("{}成功（退出码 0）", mode.label()),
        diagnostic: None,
    }
}

fn is_dotnet_stale_launch_profile_text(
    profile: &ProjectProfile,
    spec: &CommandSpec,
    stdout: &str,
    stderr: &str,
) -> bool {
    if profile.ecosystem != Ecosystem::DotNet
        || spec.executable != "dotnet"
        || spec.args.first().map(|s| s.as_str()) != Some("run")
        || spec.args.iter().any(|a| a == "--no-launch-profile")
    {
        return false;
    }
    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    (combined.contains("trying to start process") && combined.contains("no such file or directory"))
        || combined.contains("launchsettings.json")
}

fn is_dotnet_stale_launch_profile_error(
    profile: &ProjectProfile,
    spec: &CommandSpec,
    res: &ProcessExecResult,
) -> bool {
    if res.not_found || res.timed_out || res.exit_code == 0 {
        return false;
    }
    is_dotnet_stale_launch_profile_text(profile, spec, &res.stdout, &res.stderr)
}

fn with_dotnet_no_launch_profile(spec: &CommandSpec) -> CommandSpec {
    let mut next = spec.clone();
    if let Some(sep_pos) = next.args.iter().position(|a| a == "--") {
        next.args.insert(sep_pos, "--no-launch-profile".into());
    } else {
        next.args.push("--no-launch-profile".into());
    }
    next
}
