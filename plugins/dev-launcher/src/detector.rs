use crate::models::{
    folder_name, join_path, normalize_path, relative_subpath, Ecosystem, LaunchTarget,
    ProjectProfile,
};
use crate::runner::exec_tool_probe;
use macexplorer_plugin_sdk::{host, FsEntry};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct ScannedProject {
    pub root: String,
    pub name: String,
    pub framework_label: String,
}

const SKIP_SCAN_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    ".svn",
    ".hg",
    "bin",
    "obj",
    "target",
    "build",
    "dist",
    "out",
    ".venv",
    "venv",
    "__pycache__",
    "Pods",
    "DerivedData",
    ".dart_tool",
    ".idea",
    ".vscode",
    ".gradle",
    "vendor",
    "artifacts",
    "coverage",
    ".next",
    ".nuxt",
];

fn should_skip_dir(name: &str) -> bool {
    name.starts_with('.')
        || SKIP_SCAN_DIRS
            .iter()
            .any(|s| s.eq_ignore_ascii_case(name))
}

/// Fast non-CLI check used when scanning host-authorized directories.
pub fn is_likely_dev_project(dir: &str) -> bool {
    let entries = match host::fs_list(dir) {
        Ok(list) => list,
        Err(_) => return false,
    };
    !detect_ecosystems_from_entries(dir, &entries).is_empty()
}

/// Recursively scans a parent folder (e.g. `~/Projects`) and returns every discovered dev project.
/// When `include_nested` is false, stops descending inside an already-recognized project root
/// (so scanning `~/Projects` won't spam internal library sub-projects).
pub fn scan_dev_projects(
    parent: &str,
    max_depth: usize,
    include_nested: bool,
) -> Vec<ScannedProject> {
    let mut out = Vec::new();
    let norm = normalize_path(parent);
    if norm.is_empty() {
        return out;
    }
    scan_dev_projects_inner(&norm, 0, max_depth, include_nested, &mut out);
    out.sort_by(|a, b| a.root.cmp(&b.root));
    out.dedup_by(|a, b| a.root == b.root);
    out
}

fn scan_dev_projects_inner(
    dir: &str,
    depth: usize,
    max_depth: usize,
    include_nested: bool,
    out: &mut Vec<ScannedProject>,
) {
    if out.len() >= 120 {
        return;
    }
    let Ok(entries) = host::fs_list(dir) else {
        return;
    };
    let detected = detect_ecosystems_from_entries(dir, &entries);
    let is_project = !detected.is_empty();
    if is_project && (depth > 0 || include_nested || is_standalone_project_root(&entries)) {
        let profile = detect_project(dir, None, false);
        out.push(ScannedProject {
            root: dir.to_string(),
            name: profile.name,
            framework_label: profile.framework_label,
        });
        if !include_nested {
            return;
        }
    }
    if depth >= max_depth {
        return;
    }
    for entry in entries {
        if !entry.is_directory || should_skip_dir(&entry.name) {
            continue;
        }
        let child = join_path(dir, &entry.name);
        scan_dev_projects_inner(&child, depth + 1, max_depth, include_nested, out);
    }
}

fn is_standalone_project_root(entries: &[FsEntry]) -> bool {
    !collect_marker_files(entries).is_empty()
}

/// Counts direct/nested child dev projects inside a folder (excluding the folder itself).
pub fn count_child_dev_projects(dir: &str) -> usize {
    let norm = normalize_path(dir);
    scan_dev_projects(&norm, 2, false)
        .into_iter()
        .filter(|p| p.root != norm)
        .count()
}

/// Resolves a right-clicked file or folder into `(project_root, optional_preferred_target)`.
pub fn resolve_project_from_selection(path: &str, is_dir: bool) -> (String, Option<String>) {
    let norm = normalize_path(path);
    if is_dir {
        return (norm, None);
    }
    if let Ok(info) = host::path_info(&norm) {
        if !info.directory.is_empty() && !info.file_name.is_empty() {
            let lower = info.file_name.to_ascii_lowercase();
            let target = if lower.ends_with(".csproj") || lower.ends_with(".fsproj") {
                Some(info.file_name)
            } else {
                None
            };
            return (info.directory, target);
        }
    }
    let Some((parent, file_name)) = norm.rsplit_once(['/', '\\']) else {
        return (norm, None);
    };
    let lower = file_name.to_ascii_lowercase();
    let target = if lower.ends_with(".csproj") || lower.ends_with(".fsproj") {
        Some(file_name.to_string())
    } else {
        None
    };
    let dir = if parent.is_empty() {
        "/"
    } else {
        parent
    };
    let dir = if dir.len() == 2 && dir.as_bytes()[1] == b':' {
        format!("{dir}\\")
    } else {
        dir.to_string()
    };
    (dir, target)
}

/// Detects project ecosystem(s), framework label, package manager, and launchable targets
/// (each carrying its exact `work_dir` where the command should execute).
pub fn detect_project(
    root: &str,
    preferred_ecosystem: Option<&str>,
    probe_cli: bool,
) -> ProjectProfile {
    let norm_root = normalize_path(root);
    let name = folder_name(&norm_root);
    let entries = host::fs_list(&norm_root).unwrap_or_default();
    let marker_files = collect_marker_files(&entries);
    let detected = detect_ecosystems_from_entries(&norm_root, &entries);

    let chosen = preferred_ecosystem
        .and_then(Ecosystem::from_id)
        .filter(|e| detected.contains(e))
        .or_else(|| detected.first().copied())
        .unwrap_or(Ecosystem::Unknown);

    let (framework_label, package_manager, targets) = match chosen {
        Ecosystem::DotNet => detect_dotnet(&norm_root, &entries, probe_cli),
        Ecosystem::JavaScript => detect_javascript(&norm_root, &entries, probe_cli),
        Ecosystem::Rust => detect_rust(&norm_root, &entries, probe_cli),
        Ecosystem::Go => detect_go(&norm_root, &entries, probe_cli),
        Ecosystem::Java => detect_java(&norm_root, &entries),
        Ecosystem::Python => detect_python(&norm_root, &entries),
        Ecosystem::Swift => detect_swift(&norm_root, probe_cli),
        Ecosystem::Flutter => detect_flutter(&norm_root, &entries),
        Ecosystem::Dart => detect_dart(&norm_root, &entries),
        Ecosystem::Cpp => detect_cpp(&norm_root, &entries),
        Ecosystem::Docker => detect_docker(&norm_root, &entries),
        Ecosystem::Unknown => (
            "未识别的开发项目".to_string(),
            None,
            vec![LaunchTarget {
                id: "default".into(),
                label: "默认目标".into(),
                detail: "未找到常见项目配置文件".into(),
                work_dir: norm_root.clone(),
                project_file: None,
            }],
        ),
    };

    ProjectProfile {
        root: norm_root,
        name,
        ecosystem: chosen,
        framework_label,
        package_manager,
        detected_ecosystems: detected,
        targets,
        marker_files,
    }
}

fn has_file(entries: &[FsEntry], name: &str) -> bool {
    entries
        .iter()
        .any(|e| !e.is_directory && e.name.eq_ignore_ascii_case(name))
}

fn has_dir(entries: &[FsEntry], name: &str) -> bool {
    entries
        .iter()
        .any(|e| e.is_directory && e.name.eq_ignore_ascii_case(name))
}

fn has_prefix_file(entries: &[FsEntry], prefix: &str) -> bool {
    let lower = prefix.to_ascii_lowercase();
    entries
        .iter()
        .any(|e| !e.is_directory && e.name.to_ascii_lowercase().starts_with(&lower))
}

fn files_with_ext(entries: &[FsEntry], ext: &str) -> Vec<String> {
    let lower_ext = ext.to_ascii_lowercase();
    let mut out: Vec<String> = entries
        .iter()
        .filter(|e| !e.is_directory && e.name.to_ascii_lowercase().ends_with(&lower_ext))
        .map(|e| e.name.clone())
        .collect();
    out.sort();
    out
}

fn collect_marker_files(entries: &[FsEntry]) -> Vec<String> {
    let interesting = [
        "global.json",
        "directory.build.props",
        "package.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "package-lock.json",
        "cargo.toml",
        "go.mod",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "pyproject.toml",
        "requirements.txt",
        "uv.lock",
        "poetry.lock",
        "package.swift",
        "pubspec.yaml",
        "cmakelists.txt",
        "makefile",
        "docker-compose.yml",
        "docker-compose.yaml",
        "compose.yml",
        "compose.yaml",
        "dockerfile",
    ];
    let mut markers = Vec::new();
    for entry in entries {
        if entry.is_directory {
            continue;
        }
        let lower = entry.name.to_ascii_lowercase();
        if lower.ends_with(".csproj")
            || lower.ends_with(".fsproj")
            || lower.ends_with(".sln")
            || lower.ends_with(".slnx")
            || interesting.contains(&lower.as_str())
        {
            markers.push(entry.name.clone());
        }
    }
    markers.sort();
    markers
}

fn detect_ecosystems_from_entries(root: &str, entries: &[FsEntry]) -> Vec<Ecosystem> {
    let mut out = Vec::new();

    let is_dotnet = !files_with_ext(entries, ".csproj").is_empty()
        || !files_with_ext(entries, ".fsproj").is_empty()
        || !files_with_ext(entries, ".sln").is_empty()
        || !files_with_ext(entries, ".slnx").is_empty()
        || has_file(entries, "global.json");
    if is_dotnet {
        out.push(Ecosystem::DotNet);
    }

    if has_file(entries, "pubspec.yaml") {
        let is_flutter = has_dir(entries, "macos")
            || has_dir(entries, "ios")
            || has_dir(entries, "android")
            || has_dir(entries, "web")
            || host::fs_stat(&join_path(root, "lib/main.dart"))
                .map(|s| s.exists)
                .unwrap_or(false);
        if is_flutter {
            out.push(Ecosystem::Flutter);
        } else {
            out.push(Ecosystem::Dart);
        }
    }

    if has_file(entries, "Cargo.toml")
        || host::fs_stat(&join_path(root, "src-tauri/Cargo.toml"))
            .map(|s| s.exists)
            .unwrap_or(false)
    {
        out.push(Ecosystem::Rust);
    }

    if has_file(entries, "go.mod") {
        out.push(Ecosystem::Go);
    }

    if has_file(entries, "pom.xml")
        || has_file(entries, "build.gradle")
        || has_file(entries, "build.gradle.kts")
    {
        out.push(Ecosystem::Java);
    }

    if has_file(entries, "Package.swift") {
        out.push(Ecosystem::Swift);
    }

    if has_file(entries, "package.json") {
        out.push(Ecosystem::JavaScript);
    }

    if has_file(entries, "pyproject.toml")
        || has_file(entries, "requirements.txt")
        || has_file(entries, "uv.lock")
        || has_file(entries, "poetry.lock")
        || has_file(entries, "manage.py")
    {
        out.push(Ecosystem::Python);
    }

    if has_file(entries, "CMakeLists.txt") || has_file(entries, "Makefile") {
        out.push(Ecosystem::Cpp);
    }

    if has_file(entries, "docker-compose.yml")
        || has_file(entries, "docker-compose.yaml")
        || has_file(entries, "compose.yml")
        || has_file(entries, "compose.yaml")
        || has_file(entries, "Dockerfile")
    {
        out.push(Ecosystem::Docker);
    }

    out
}

fn detect_dotnet(
    root: &str,
    entries: &[FsEntry],
    probe_cli: bool,
) -> (String, Option<String>, Vec<LaunchTarget>) {
    let mut projects = files_with_ext(entries, ".csproj");
    projects.extend(files_with_ext(entries, ".fsproj"));
    let slns = {
        let mut s = files_with_ext(entries, ".sln");
        s.extend(files_with_ext(entries, ".slnx"));
        s
    };

    // Always scan up to 3 levels deep so projects outside the first .sln/.slnx are never missed
    scan_dotnet_projects_shallow(root, "", 3, &mut projects);

    // Also merge projects referenced by all .sln/.slnx files (up to 4) when CLI probing is enabled
    if probe_cli {
        for sln in slns.iter().take(4) {
            if let Ok(res) = exec_tool_probe(
                "dotnet",
                Some("dotnetPath"),
                &["sln", sln, "list"],
                Some(root),
                6,
            ) {
                if !res.not_found && res.exit_code == 0 {
                    for line in res.stdout.lines() {
                        let trimmed = line.trim().replace('\\', "/");
                        let trimmed = trimmed.trim_start_matches("./").to_string();
                        let lower = trimmed.to_ascii_lowercase();
                        if (lower.ends_with(".csproj") || lower.ends_with(".fsproj"))
                            && !projects.iter().any(|p| p.eq_ignore_ascii_case(&trimmed))
                        {
                            projects.push(trimmed);
                        }
                    }
                }
            }
        }
    }

    // Count how many .csproj/.fsproj exist inside each directory to know whether `--project` is needed
    let mut dir_counts: BTreeMap<String, usize> = BTreeMap::new();
    for proj in &projects {
        let proj_dir = match proj.rsplit_once('/') {
            Some((sub, _)) => join_path(root, sub),
            None => root.to_string(),
        };
        *dir_counts.entry(proj_dir).or_insert(0) += 1;
    }

    let mut ranked_targets: Vec<(u8, LaunchTarget)> = projects
        .into_iter()
        .map(|proj| {
            let (work_dir, file_name) = match proj.rsplit_once('/') {
                Some((sub, fname)) => (join_path(root, sub), fname.to_string()),
                None => (root.to_string(), proj.clone()),
            };
            let short = file_name
                .trim_end_matches(".csproj")
                .trim_end_matches(".fsproj")
                .to_string();
            let needs_proj_arg = dir_counts.get(&work_dir).copied().unwrap_or(0) > 1;
            let runnable = is_likely_runnable_dotnet_dir(&work_dir);
            let rel_dir = relative_subpath(root, &work_dir);
            let base_detail = if rel_dir == "." {
                file_name.clone()
            } else {
                format!("{rel_dir}/ · {file_name}")
            };
            let detail = if runnable {
                format!("可启动 · {base_detail}")
            } else {
                base_detail
            };
            let rank = if runnable { 0 } else { 1 };
            (
                rank,
                LaunchTarget {
                    id: proj,
                    label: short,
                    detail,
                    work_dir,
                    project_file: if needs_proj_arg { Some(file_name) } else { None },
                },
            )
        })
        .collect();

    ranked_targets.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.label.cmp(&b.1.label)));
    let mut targets: Vec<LaunchTarget> = ranked_targets.into_iter().map(|(_, t)| t).collect();

    let has_avalonia = has_file(entries, "App.axaml")
        || targets.iter().any(|t| {
            host::fs_stat(&join_path(&t.work_dir, "App.axaml"))
                .map(|s| s.exists)
                .unwrap_or(false)
        });
    let framework = if has_avalonia {
        "Avalonia / .NET".to_string()
    } else if has_file(entries, "Program.cs") && has_file(entries, "appsettings.json") {
        "ASP.NET Core / .NET".to_string()
    } else if !slns.is_empty() {
        ".NET 解决方案".to_string()
    } else {
        "C# / .NET".to_string()
    };

    if targets.is_empty() {
        targets.push(LaunchTarget {
            id: ".".into(),
            label: "当前目录项目".into(),
            detail: "dotnet run".into(),
            work_dir: root.to_string(),
            project_file: None,
        });
    }

    (framework, Some("dotnet".into()), targets)
}

fn is_likely_runnable_dotnet_dir(dir: &str) -> bool {
    let Ok(entries) = host::fs_list(dir) else {
        return false;
    };
    has_file(&entries, "Program.cs")
        || has_file(&entries, "Program.fs")
        || has_file(&entries, "App.axaml")
        || has_file(&entries, "App.xaml")
        || has_file(&entries, "MauiProgram.cs")
        || has_file(&entries, "Startup.cs")
        || has_file(&entries, "appsettings.json")
        || has_file(&entries, "Info.plist")
}

fn scan_dotnet_projects_shallow(root: &str, rel_prefix: &str, depth_left: usize, out: &mut Vec<String>) {
    if depth_left == 0 {
        return;
    }
    let dir = join_path(root, rel_prefix);
    let Ok(entries) = host::fs_list(&dir) else {
        return;
    };
    for e in &entries {
        if !e.is_directory {
            let lower = e.name.to_ascii_lowercase();
            if lower.ends_with(".csproj") || lower.ends_with(".fsproj") {
                let rel = if rel_prefix.is_empty() {
                    e.name.clone()
                } else {
                    format!("{rel_prefix}/{}", e.name)
                };
                if !out.iter().any(|p| p == &rel) {
                    out.push(rel);
                }
            }
        }
    }
    for e in entries {
        if e.is_directory && !should_skip_dir(&e.name) {
            let next = if rel_prefix.is_empty() {
                e.name
            } else {
                format!("{rel_prefix}/{}", e.name)
            };
            scan_dotnet_projects_shallow(root, &next, depth_left - 1, out);
        }
    }
}

fn detect_javascript(
    root: &str,
    entries: &[FsEntry],
    probe_cli: bool,
) -> (String, Option<String>, Vec<LaunchTarget>) {
    let pm = if has_file(entries, "pnpm-lock.yaml") {
        "pnpm"
    } else if has_file(entries, "yarn.lock") {
        "yarn"
    } else {
        "npm"
    };

    let fw_name = if has_dir(entries, "src-tauri") {
        "Tauri"
    } else if has_prefix_file(entries, "next.config.") {
        "Next.js"
    } else if has_prefix_file(entries, "nuxt.config.") {
        "Nuxt"
    } else if has_prefix_file(entries, "vite.config.") {
        "Vite"
    } else if has_file(entries, "nest-cli.json") {
        "NestJS"
    } else if has_file(entries, "angular.json") {
        "Angular"
    } else if has_prefix_file(entries, "svelte.config.") {
        "SvelteKit"
    } else if has_prefix_file(entries, "astro.config.") {
        "Astro"
    } else {
        "Node / Frontend"
    };

    let mut scripts = Vec::new();
    if probe_cli {
        let setting = crate::runner::setting_key_for_tool(pm);
        if let Ok(res) = exec_tool_probe(pm, setting.as_deref(), &["run"], Some(root), 5) {
            if !res.not_found && res.exit_code == 0 {
                scripts = parse_npm_run_scripts(&res.stdout);
            }
        }
    }

    let mut targets = Vec::new();
    if scripts.is_empty() {
        for (name, desc) in [
            ("dev", "开发模式 (dev)"),
            ("start", "启动脚本 (start)"),
            ("preview", "预览构建产物 (preview)"),
        ] {
            targets.push(LaunchTarget {
                id: name.into(),
                label: name.into(),
                detail: desc.into(),
                work_dir: root.to_string(),
                project_file: None,
            });
        }
        if has_dir(entries, "src-tauri") {
            targets.insert(
                0,
                LaunchTarget {
                    id: "tauri".into(),
                    label: "tauri dev".into(),
                    detail: "启动 Tauri 桌面应用".into(),
                    work_dir: root.to_string(),
                    project_file: None,
                },
            );
        }
    } else {
        scripts.sort_by_key(|s| match s.as_str() {
            "dev" => 0,
            "start" => 1,
            "serve" => 2,
            "tauri" => 3,
            "preview" => 4,
            "build" => 5,
            "test" => 6,
            _ => 10,
        });
        for s in scripts {
            targets.push(LaunchTarget {
                id: s.clone(),
                label: s.clone(),
                detail: format!("{pm} run {s}"),
                work_dir: root.to_string(),
                project_file: None,
            });
        }
    }

    (format!("{fw_name} ({pm})"), Some(pm.into()), targets)
}

/// Parses `npm run` / `pnpm run` output into script names.
pub fn parse_npm_run_scripts(output: &str) -> Vec<String> {
    let mut scripts = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("Lifecycle scripts")
            || trimmed.starts_with("available via")
            || trimmed.starts_with("Commands:")
            || trimmed.starts_with("Scripts:")
        {
            continue;
        }
        if line.starts_with("  ") && !line.starts_with("    ") {
            let name = trimmed.split_whitespace().next().unwrap_or("");
            if is_valid_script_name(name) && !scripts.iter().any(|s| s == name) {
                scripts.push(name.to_string());
            }
        }
    }
    scripts
}

fn is_valid_script_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
}

fn detect_rust(
    root: &str,
    entries: &[FsEntry],
    probe_cli: bool,
) -> (String, Option<String>, Vec<LaunchTarget>) {
    let is_tauri = !has_file(entries, "Cargo.toml")
        && host::fs_stat(&join_path(root, "src-tauri/Cargo.toml"))
            .map(|s| s.exists)
            .unwrap_or(false);
    let cargo_cwd = if is_tauri {
        join_path(root, "src-tauri")
    } else {
        root.to_string()
    };

    let mut targets = Vec::new();
    if probe_cli {
        if let Ok(res) = exec_tool_probe(
            "cargo",
            Some("cargoPath"),
            &["metadata", "--no-deps", "--format-version", "1"],
            Some(&cargo_cwd),
            8,
        ) {
            if !res.not_found && res.exit_code == 0 {
                for bin in parse_cargo_bin_targets(&res.stdout) {
                    targets.push(LaunchTarget {
                        id: format!("bin:{bin}"),
                        label: bin.clone(),
                        detail: format!("cargo run --bin {bin}"),
                        work_dir: cargo_cwd.clone(),
                        project_file: None,
                    });
                }
            }
        }
    }

    if targets.is_empty() {
        targets.push(LaunchTarget {
            id: "default".into(),
            label: "默认二进制目标".into(),
            detail: "cargo run".into(),
            work_dir: cargo_cwd,
            project_file: None,
        });
    }

    let fw = if is_tauri {
        "Tauri / Rust (Cargo)".into()
    } else {
        "Rust (Cargo)".into()
    };
    (fw, Some("cargo".into()), targets)
}

pub fn parse_cargo_bin_targets(json_text: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<Value>(json_text) else {
        return Vec::new();
    };
    let mut bins = Vec::new();
    if let Some(pkgs) = val.get("packages").and_then(|v| v.as_array()) {
        for pkg in pkgs {
            if let Some(tgts) = pkg.get("targets").and_then(|v| v.as_array()) {
                for t in tgts {
                    let is_bin = t
                        .get("kind")
                        .and_then(|k| k.as_array())
                        .map(|arr| arr.iter().any(|x| x.as_str() == Some("bin")))
                        .unwrap_or(false);
                    if is_bin {
                        if let Some(name) = t.get("name").and_then(|n| n.as_str()) {
                            if !bins.iter().any(|b| b == name) {
                                bins.push(name.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    bins
}

fn detect_go(
    root: &str,
    entries: &[FsEntry],
    probe_cli: bool,
) -> (String, Option<String>, Vec<LaunchTarget>) {
    let mut targets = Vec::new();
    if has_dir(entries, "cmd") {
        if let Ok(cmd_entries) = host::fs_list(&join_path(root, "cmd")) {
            for e in cmd_entries
                .into_iter()
                .filter(|e| e.is_directory && !e.name.starts_with('.'))
            {
                let pkg = format!("./cmd/{}", e.name);
                targets.push(LaunchTarget {
                    id: pkg.clone(),
                    label: e.name,
                    detail: format!("go run {pkg}"),
                    work_dir: root.to_string(),
                    project_file: None,
                });
            }
        }
    }
    if probe_cli && targets.is_empty() {
        if let Ok(res) = exec_tool_probe(
            "go",
            Some("goPath"),
            &["list", "-f", "{{.Name}}:{{.Dir}}", "./..."],
            Some(root),
            6,
        ) {
            if !res.not_found && res.exit_code == 0 {
                for line in res.stdout.lines() {
                    if let Some(dir) = line.strip_prefix("main:") {
                        let rel_raw = relative_subpath(root, dir.trim());
                        let rel = if rel_raw == "." { "" } else { rel_raw.as_str() };
                        let pkg = if rel.is_empty() {
                            ".".to_string()
                        } else {
                            format!("./{rel}")
                        };
                        if !targets.iter().any(|t| t.id == pkg) {
                            targets.push(LaunchTarget {
                                id: pkg.clone(),
                                label: if rel.is_empty() {
                                    "主包 (.)".into()
                                } else {
                                    rel.into()
                                },
                                detail: format!("go run {pkg}"),
                                work_dir: root.to_string(),
                                project_file: None,
                            });
                        }
                    }
                }
            }
        }
    }
    if targets.is_empty() {
        targets.push(LaunchTarget {
            id: ".".into(),
            label: "当前模块 (.)".into(),
            detail: "go run .".into(),
            work_dir: root.to_string(),
            project_file: None,
        });
    }
    ("Go Module".into(), Some("go".into()), targets)
}

fn detect_java(
    root: &str,
    entries: &[FsEntry],
) -> (String, Option<String>, Vec<LaunchTarget>) {
    let is_gradle = has_file(entries, "build.gradle") || has_file(entries, "build.gradle.kts");
    if is_gradle {
        let targets = vec![
            LaunchTarget {
                id: "bootRun".into(),
                label: "Spring Boot (bootRun)".into(),
                detail: "gradle bootRun".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
            LaunchTarget {
                id: "run".into(),
                label: "Application (run)".into(),
                detail: "gradle run".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
        ];
        ("Java / Kotlin (Gradle)".into(), Some("gradle".into()), targets)
    } else {
        let targets = vec![
            LaunchTarget {
                id: "spring-boot:run".into(),
                label: "Spring Boot (spring-boot:run)".into(),
                detail: "mvn spring-boot:run".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
            LaunchTarget {
                id: "exec:java".into(),
                label: "Java Main (exec:java)".into(),
                detail: "mvn exec:java".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
        ];
        ("Java / Kotlin (Maven)".into(), Some("mvn".into()), targets)
    }
}

fn detect_python(
    root: &str,
    entries: &[FsEntry],
) -> (String, Option<String>, Vec<LaunchTarget>) {
    let pm = if has_file(entries, "poetry.lock") {
        "poetry"
    } else {
        "uv"
    };

    let mut targets = Vec::new();
    if has_file(entries, "manage.py") {
        targets.push(LaunchTarget {
            id: "django".into(),
            label: "Django Dev Server".into(),
            detail: format!("{pm} run manage.py runserver"),
            work_dir: root.to_string(),
            project_file: None,
        });
    }
    if has_file(entries, "main.py") {
        targets.push(LaunchTarget {
            id: "main.py".into(),
            label: "main.py".into(),
            detail: format!("{pm} run main.py"),
            work_dir: root.to_string(),
            project_file: None,
        });
    }
    if has_file(entries, "app.py") {
        targets.push(LaunchTarget {
            id: "app.py".into(),
            label: "app.py".into(),
            detail: format!("{pm} run app.py"),
            work_dir: root.to_string(),
            project_file: None,
        });
    }
    targets.push(LaunchTarget {
        id: "uvicorn".into(),
        label: "FastAPI / ASGI (uvicorn)".into(),
        detail: "uvicorn main:app --reload".into(),
        work_dir: root.to_string(),
        project_file: None,
    });
    targets.push(LaunchTarget {
        id: "pytest".into(),
        label: "Pytest 测试套件".into(),
        detail: format!("{pm} run pytest"),
        work_dir: root.to_string(),
        project_file: None,
    });

    let fw = if has_file(entries, "manage.py") {
        format!("Python / Django ({pm})")
    } else {
        format!("Python ({pm})")
    };
    (fw, Some(pm.into()), targets)
}

fn detect_swift(root: &str, probe_cli: bool) -> (String, Option<String>, Vec<LaunchTarget>) {
    let mut targets = Vec::new();
    if probe_cli {
        if let Ok(res) = exec_tool_probe("swift", None, &["package", "dump-package"], Some(root), 8) {
            if !res.not_found && res.exit_code == 0 {
                if let Ok(val) = serde_json::from_str::<Value>(&res.stdout) {
                    if let Some(arr) = val.get("targets").and_then(|v| v.as_array()) {
                        for t in arr {
                            if t.get("type").and_then(|v| v.as_str()) == Some("executable") {
                                if let Some(name) = t.get("name").and_then(|v| v.as_str()) {
                                    targets.push(LaunchTarget {
                                        id: name.into(),
                                        label: name.into(),
                                        detail: format!("swift run {name}"),
                                        work_dir: root.to_string(),
                                        project_file: None,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if targets.is_empty() {
        targets.push(LaunchTarget {
            id: "default".into(),
            label: "默认 Swift 可执行目标".into(),
            detail: "swift run".into(),
            work_dir: root.to_string(),
            project_file: None,
        });
    }
    ("Swift Package".into(), Some("swift".into()), targets)
}

fn detect_flutter(
    root: &str,
    entries: &[FsEntry],
) -> (String, Option<String>, Vec<LaunchTarget>) {
    let mut targets = Vec::new();
    if has_dir(entries, "macos") {
        targets.push(LaunchTarget {
            id: "macos".into(),
            label: "macOS 桌面端".into(),
            detail: "flutter run -d macos".into(),
            work_dir: root.to_string(),
            project_file: None,
        });
    }
    if has_dir(entries, "web") {
        targets.push(LaunchTarget {
            id: "chrome".into(),
            label: "Chrome Web".into(),
            detail: "flutter run -d chrome".into(),
            work_dir: root.to_string(),
            project_file: None,
        });
    }
    targets.push(LaunchTarget {
        id: "default".into(),
        label: "自动选择设备".into(),
        detail: "flutter run".into(),
        work_dir: root.to_string(),
        project_file: None,
    });
    ("Flutter App".into(), Some("flutter".into()), targets)
}

fn detect_dart(
    root: &str,
    _entries: &[FsEntry],
) -> (String, Option<String>, Vec<LaunchTarget>) {
    (
        "Dart Project".into(),
        Some("dart".into()),
        vec![LaunchTarget {
            id: "default".into(),
            label: "默认入口".into(),
            detail: "dart run".into(),
            work_dir: root.to_string(),
            project_file: None,
        }],
    )
}

fn detect_cpp(
    root: &str,
    entries: &[FsEntry],
) -> (String, Option<String>, Vec<LaunchTarget>) {
    if has_file(entries, "CMakeLists.txt") {
        let targets = vec![
            LaunchTarget {
                id: "cmake-build".into(),
                label: "CMake 构建 (build/)".into(),
                detail: "cmake --build build".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
            LaunchTarget {
                id: "ctest".into(),
                label: "CTest 运行测试".into(),
                detail: "ctest --test-dir build --output-on-failure".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
        ];
        ("C / C++ (CMake)".into(), Some("cmake".into()), targets)
    } else {
        let targets = vec![
            LaunchTarget {
                id: "run".into(),
                label: "make run".into(),
                detail: "make run".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
            LaunchTarget {
                id: "all".into(),
                label: "make (默认构建)".into(),
                detail: "make".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
        ];
        ("C / C++ (Make)".into(), Some("make".into()), targets)
    }
}

fn detect_docker(root: &str, entries: &[FsEntry]) -> (String, Option<String>, Vec<LaunchTarget>) {
    let has_compose = has_file(entries, "docker-compose.yml")
        || has_file(entries, "docker-compose.yaml")
        || has_file(entries, "compose.yml")
        || has_file(entries, "compose.yaml");
    if has_compose {
        let targets = vec![
            LaunchTarget {
                id: "compose-up".into(),
                label: "Compose 前台启动".into(),
                detail: "docker compose up".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
            LaunchTarget {
                id: "compose-up-d".into(),
                label: "Compose 后台启动 (-d)".into(),
                detail: "docker compose up -d".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
            LaunchTarget {
                id: "compose-down".into(),
                label: "停止并清理容器 (down)".into(),
                detail: "docker compose down".into(),
                work_dir: root.to_string(),
                project_file: None,
            },
        ];
        ("Docker Compose".into(), Some("docker".into()), targets)
    } else {
        let targets = vec![LaunchTarget {
            id: "dockerfile".into(),
            label: "Dockerfile 构建镜像".into(),
            detail: "docker build .".into(),
            work_dir: root.to_string(),
            project_file: None,
        }];
        ("Docker (Dockerfile)".into(), Some("docker".into()), targets)
    }
}
