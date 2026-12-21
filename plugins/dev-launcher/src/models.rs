use macexplorer_plugin_sdk::host;
use serde::{Deserialize, Serialize};

pub const PROJECTS_STORAGE_KEY: &str = "dev_launcher_projects_v1";
pub const HISTORY_STORAGE_KEY: &str = "dev_launcher_history_v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ecosystem {
    DotNet,
    JavaScript,
    Rust,
    Go,
    Java,
    Python,
    Swift,
    Flutter,
    Dart,
    Cpp,
    Docker,
    Unknown,
}

impl Ecosystem {
    pub fn id(self) -> &'static str {
        match self {
            Ecosystem::DotNet => "dotnet",
            Ecosystem::JavaScript => "js",
            Ecosystem::Rust => "rust",
            Ecosystem::Go => "go",
            Ecosystem::Java => "java",
            Ecosystem::Python => "python",
            Ecosystem::Swift => "swift",
            Ecosystem::Flutter => "flutter",
            Ecosystem::Dart => "dart",
            Ecosystem::Cpp => "cpp",
            Ecosystem::Docker => "docker",
            Ecosystem::Unknown => "unknown",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "dotnet" | "csharp" | "c#" => Some(Ecosystem::DotNet),
            "js" | "ts" | "javascript" | "node" => Some(Ecosystem::JavaScript),
            "rust" | "cargo" => Some(Ecosystem::Rust),
            "go" | "golang" => Some(Ecosystem::Go),
            "java" | "kotlin" | "jvm" => Some(Ecosystem::Java),
            "python" | "py" => Some(Ecosystem::Python),
            "swift" => Some(Ecosystem::Swift),
            "flutter" => Some(Ecosystem::Flutter),
            "dart" => Some(Ecosystem::Dart),
            "cpp" | "c++" | "c" | "cmake" => Some(Ecosystem::Cpp),
            "docker" | "compose" => Some(Ecosystem::Docker),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Ecosystem::DotNet => "C# / .NET",
            Ecosystem::JavaScript => "JS / TS",
            Ecosystem::Rust => "Rust",
            Ecosystem::Go => "Go",
            Ecosystem::Java => "Java / Kotlin",
            Ecosystem::Python => "Python",
            Ecosystem::Swift => "Swift",
            Ecosystem::Flutter => "Flutter",
            Ecosystem::Dart => "Dart",
            Ecosystem::Cpp => "C / C++",
            Ecosystem::Docker => "Docker",
            Ecosystem::Unknown => "未识别项目",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Ecosystem::DotNet => ".NET",
            Ecosystem::JavaScript => "JS/TS",
            Ecosystem::Rust => "Rust",
            Ecosystem::Go => "Go",
            Ecosystem::Java => "JVM",
            Ecosystem::Python => "Py",
            Ecosystem::Swift => "Swift",
            Ecosystem::Flutter => "Flutter",
            Ecosystem::Dart => "Dart",
            Ecosystem::Cpp => "C/C++",
            Ecosystem::Docker => "Docker",
            Ecosystem::Unknown => "?",
        }
    }

    pub fn filter_group(self) -> &'static str {
        match self {
            Ecosystem::DotNet => "dotnet",
            Ecosystem::JavaScript | Ecosystem::Flutter | Ecosystem::Dart => "frontend",
            Ecosystem::Rust | Ecosystem::Go | Ecosystem::Swift | Ecosystem::Cpp => "systems",
            Ecosystem::Java | Ecosystem::Python | Ecosystem::Docker | Ecosystem::Unknown => "other",
        }
    }

    pub fn primary_tool(self) -> &'static str {
        match self {
            Ecosystem::DotNet => "dotnet",
            Ecosystem::JavaScript => "npm",
            Ecosystem::Rust => "cargo",
            Ecosystem::Go => "go",
            Ecosystem::Java => "mvn",
            Ecosystem::Python => "uv",
            Ecosystem::Swift => "swift",
            Ecosystem::Flutter => "flutter",
            Ecosystem::Dart => "dart",
            Ecosystem::Cpp => "cmake",
            Ecosystem::Docker => "docker",
            Ecosystem::Unknown => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunMode {
    DirectRun,
    RebuildAndRun,
    BuildOnly,
    InstallDeps,
    Test,
}

impl RunMode {
    pub fn label(self) -> &'static str {
        match self {
            RunMode::DirectRun => "直接启动",
            RunMode::RebuildAndRun => "重新编译并启动",
            RunMode::BuildOnly => "仅编译 / 构建",
            RunMode::InstallDeps => "安装 / 还原依赖",
            RunMode::Test => "运行测试",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "direct" | "direct_run" | "quick-launch" => Some(RunMode::DirectRun),
            "rebuild" | "rebuild_run" | "rebuild-launch" => Some(RunMode::RebuildAndRun),
            "build" | "build_only" => Some(RunMode::BuildOnly),
            "install" | "install_deps" => Some(RunMode::InstallDeps),
            "test" | "run_test" => Some(RunMode::Test),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchTarget {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub detail: String,
    /// Exact directory in which the launch/build command should run directly.
    #[serde(default)]
    pub work_dir: String,
    /// Optional project file name inside `work_dir` when multiple project files coexist in the same folder.
    #[serde(default)]
    pub project_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectProfile {
    pub root: String,
    pub name: String,
    pub ecosystem: Ecosystem,
    pub framework_label: String,
    pub package_manager: Option<String>,
    pub detected_ecosystems: Vec<Ecosystem>,
    pub targets: Vec<LaunchTarget>,
    pub marker_files: Vec<String>,
}

impl ProjectProfile {
    pub fn default_target_id(&self) -> String {
        self.targets
            .first()
            .map(|t| t.id.clone())
            .unwrap_or_else(|| "default".to_string())
    }

    pub fn find_target<'a>(&'a self, id: &str) -> Option<&'a LaunchTarget> {
        self.targets
            .iter()
            .find(|t| t.id == id)
            .or_else(|| self.targets.first())
    }

    pub fn resolve_work_dir(&self, target_id: &str) -> String {
        self.find_target(target_id)
            .map(|t| t.work_dir.as_str())
            .filter(|d| !d.is_empty())
            .unwrap_or(&self.root)
            .to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DependencyStatus {
    Ok,
    Warning,
    Missing,
}

impl DependencyStatus {
    pub fn badge_text(self) -> &'static str {
        match self {
            DependencyStatus::Ok => "就绪",
            DependencyStatus::Warning => "注意",
            DependencyStatus::Missing => "缺失",
        }
    }

    pub fn badge_tone(self) -> &'static str {
        match self {
            DependencyStatus::Ok => "success",
            DependencyStatus::Warning => "warning",
            DependencyStatus::Missing => "danger",
        }
    }

    pub fn badge_color(self) -> &'static str {
        match self {
            DependencyStatus::Ok => "#22C55E",
            DependencyStatus::Warning => "#EAB308",
            DependencyStatus::Missing => "#EF4444",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyItem {
    pub id: String,
    pub name: String,
    pub required_tool: String,
    pub setting_key: Option<String>,
    pub status: DependencyStatus,
    pub detail: String,
    pub install_hint: Option<String>,
    pub blocking: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticHint {
    pub title: String,
    pub summary: String,
    pub reason: String,
    pub fix_command: Option<String>,
    pub suggest_settings: bool,
    pub suggest_rebuild: bool,
    pub suggest_install_deps: bool,
    pub suggest_terminal: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunOutcome {
    pub ok: bool,
    pub running: bool,
    pub job_id: Option<String>,
    pub pid: Option<i32>,
    pub timed_out: bool,
    pub exit_code: i32,
    pub mode: RunMode,
    pub stage: String,
    pub work_dir: String,
    pub command_display: String,
    pub stdout: String,
    pub stderr: String,
    pub summary: String,
    pub diagnostic: Option<DiagnosticHint>,
}

impl RunOutcome {
    pub fn combined_output(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("目录：{}\n", self.work_dir));
        out.push_str(&format!("$ {}\n", self.command_display));
        out.push_str(&format!("状态：{}\n", self.summary));
        if let Some(ref diag) = self.diagnostic {
            out.push_str("\n── 诊断建议 ────────────────────────\n");
            out.push_str(&format!("{}: {}\n", diag.title, diag.reason));
            if let Some(ref cmd) = diag.fix_command {
                out.push_str(&format!("建议执行: {cmd}\n"));
            }
        }
        if !self.stdout.trim().is_empty() {
            out.push_str("\n── 标准输出 (stdout) ───────────────\n");
            out.push_str(self.stdout.trim_end());
            out.push('\n');
        }
        if !self.stderr.trim().is_empty() {
            out.push_str("\n── 错误输出 (stderr) ───────────────\n");
            out.push_str(self.stderr.trim_end());
            out.push('\n');
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunHistoryEntry {
    pub id: String,
    pub project_root: String,
    pub project_name: String,
    pub mode_label: String,
    pub target_label: String,
    pub work_dir: String,
    pub command_display: String,
    pub status: String, // "ok" | "error" | "missing" | "timeout"
    pub summary: String,
    pub output_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedProject {
    pub root: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub preferred_ecosystem: Option<String>,
    #[serde(default)]
    pub selected_target: Option<String>,
    #[serde(default = "default_build_config")]
    pub build_config: String,
    #[serde(default)]
    pub extra_args: String,
    #[serde(default)]
    pub clean_before_build: bool,
    #[serde(default)]
    pub timeout_seconds: Option<i32>,
    #[serde(default)]
    pub last_status: Option<String>,
    #[serde(default)]
    pub last_summary: Option<String>,
    #[serde(default)]
    pub last_command: Option<String>,
    #[serde(default)]
    pub last_output: Option<String>,
    #[serde(default)]
    pub last_job_id: Option<String>,
}

fn default_build_config() -> String {
    "Debug".to_string()
}

impl ManagedProject {
    pub fn new(root: String) -> Self {
        Self {
            root: normalize_path(&root),
            pinned: false,
            preferred_ecosystem: None,
            selected_target: None,
            build_config: default_build_config(),
            extra_args: String::new(),
            clean_before_build: false,
            timeout_seconds: None,
            last_status: None,
            last_summary: None,
            last_command: None,
            last_output: None,
            last_job_id: None,
        }
    }
}

pub fn normalize_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed == "/" {
        "/".to_string()
    } else {
        trimmed.trim_end_matches('/').to_string()
    }
}

pub fn folder_name(path: &str) -> String {
    normalize_path(path)
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

pub fn join_path(base: &str, rel: &str) -> String {
    let b = base.trim_end_matches('/');
    let r = rel.trim_start_matches('/').trim_end_matches('/');
    if r.is_empty() || r == "." {
        if b.is_empty() { "/".into() } else { b.to_string() }
    } else if b.is_empty() {
        format!("/{r}")
    } else {
        format!("{b}/{r}")
    }
}

pub fn relative_subpath(root: &str, dir: &str) -> String {
    let r = normalize_path(root);
    let d = normalize_path(dir);
    if d == r {
        return ".".to_string();
    }
    if let Some(rest) = d.strip_prefix(&format!("{r}/")) {
        return rest.to_string();
    }
    d
}

/// Safely infers `/Users/<name>` on macOS from authorized project paths (no shell needed).
pub fn infer_user_home(hint_path: Option<&str>) -> Option<String> {
    if let Some(p) = hint_path.and_then(extract_macos_home) {
        return Some(p);
    }
    if let Ok(dirs) = host::list_authorized_directories() {
        for d in dirs {
            if let Some(h) = extract_macos_home(&d) {
                return Some(h);
            }
        }
    }
    for p in load_managed_projects_raw() {
        if let Some(h) = extract_macos_home(&p.root) {
            return Some(h);
        }
    }
    None
}

fn extract_macos_home(path: &str) -> Option<String> {
    let norm = normalize_path(path);
    let rest = norm.strip_prefix("/Users/")?;
    let user = rest.split('/').next().filter(|s| !s.is_empty())?;
    Some(format!("/Users/{user}"))
}

pub fn load_default_timeout() -> i32 {
    host::setting_get("defaultTimeoutSeconds")
        .ok()
        .flatten()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map(|v| (v as i32).clamp(10, 600))
        .unwrap_or(120)
}

fn load_managed_projects_raw() -> Vec<ManagedProject> {
    host::storage_get(PROJECTS_STORAGE_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn load_managed_projects() -> Vec<ManagedProject> {
    let mut projects = load_managed_projects_raw();

    if let Ok(auth_dirs) = host::list_authorized_directories() {
        let mut changed = false;
        for dir in auth_dirs {
            let norm = normalize_path(&dir);
            if norm.is_empty() || projects.iter().any(|p| p.root == norm) {
                continue;
            }
            if crate::detector::is_likely_dev_project(&norm) {
                projects.push(ManagedProject::new(norm));
                changed = true;
            }
        }
        if changed {
            save_managed_projects(&projects);
        }
    }

    projects
}

pub fn save_managed_projects(projects: &[ManagedProject]) {
    if let Ok(raw) = serde_json::to_string(projects) {
        let _ = host::storage_set(PROJECTS_STORAGE_KEY, &raw);
    }
}

pub fn ensure_project_tracked(root: &str) -> ManagedProject {
    let norm = normalize_path(root);
    let mut projects = load_managed_projects();
    if let Some(existing) = projects.iter().find(|p| p.root == norm) {
        return existing.clone();
    }
    let item = ManagedProject::new(norm);
    projects.push(item.clone());
    save_managed_projects(&projects);
    item
}

pub fn update_managed_project<F>(root: &str, mutator: F)
where
    F: FnOnce(&mut ManagedProject),
{
    let norm = normalize_path(root);
    let mut projects = load_managed_projects();
    if let Some(item) = projects.iter_mut().find(|p| p.root == norm) {
        mutator(item);
    } else {
        let mut item = ManagedProject::new(norm);
        mutator(&mut item);
        projects.push(item);
    }
    save_managed_projects(&projects);
}

pub fn load_run_history() -> Vec<RunHistoryEntry> {
    host::storage_get(HISTORY_STORAGE_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn append_run_history(entry: RunHistoryEntry) {
    let mut history = load_run_history();
    history.insert(0, entry);
    history.truncate(25);
    if let Ok(raw) = serde_json::to_string(&history) {
        let _ = host::storage_set(HISTORY_STORAGE_KEY, &raw);
    }
}

/// Splits user-entered command-line arguments respecting single/double quotes.
pub fn split_extra_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}
