use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};

export_plugin!(handle);

const DEFAULT_IGNORES: &str = "node_modules,target,bin,obj,dist,build,out,coverage,test-results,playwright-report,__pycache__,vendor,tmp,temp,logs";
const PRESET_WEB: &str = "node_modules,dist,build,out,.next,.nuxt,coverage,playwright-report,test-results,public";
const PRESET_RUST: &str = "target,dist,vendor,tmp,logs";
const PRESET_DOTNET: &str = "bin,obj,packages,TestResults,artifacts,publish,node_modules";
const PRESET_PYTHON: &str = "__pycache__,.venv,venv,dist,build,.pytest_cache,.mypy_cache,eggs";
const MAX_SCAN_DEPTH: usize = 20;
const MAX_CANDIDATE_FILES: usize = 10_000;
const MAX_LIST_ITEMS: usize = 300;
const MAX_PREVIEW_BYTES: usize = 20_000;
const CACHE_FILE: &str = "repo_pack_scan.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CandidateMeta {
    rel_path: String,
    vpath: String,
    size: u64,
    est_tokens: usize,
    selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScanCache {
    root_name: String,
    skipped: usize,
    hit_file_limit: bool,
    candidates: Vec<CandidateMeta>,
}

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "prepare" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| format!("无效调用请求：{e}"))?;
            serde_json::to_vec(&prepare(&inv)?).map_err(|e| e.to_string())
        }
        "surface_event" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| format!("无效事件请求：{e}"))?;
            serde_json::to_vec(&handle_surface_event_safe(&req)).map_err(|e| e.to_string())
        }
        "execute" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| format!("无效调用请求：{e}"))?;
            serde_json::to_vec(&execute(&inv)?).map_err(|e| e.to_string())
        }
        _ => Err(format!("不支持的动作：{action}")),
    }
}

pub fn ignore_preset_dirs(preset: &str) -> &'static str {
    match preset {
        "web" => PRESET_WEB,
        "rust" => PRESET_RUST,
        "dotnet" => PRESET_DOTNET,
        "python" => PRESET_PYTHON,
        _ => DEFAULT_IGNORES,
    }
}

pub fn lang_from_ext(rel_path: &str) -> &'static str {
    let ext = rel_path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "py" => "python",
        "cs" => "csharp",
        "go" => "go",
        "java" => "java",
        "kt" => "kotlin",
        "swift" => "swift",
        "c" | "h" => "c",
        "cpp" | "cc" | "hpp" | "mm" => "cpp",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "xml" | "axaml" | "csproj" | "html" => "xml",
        "css" | "scss" => "css",
        "sh" | "bash" | "zsh" => "bash",
        "sql" => "sql",
        "md" => "markdown",
        _ => "",
    }
}

pub fn is_likely_binary_ext(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "pnpm-lock.yaml"
            | "package-lock.json"
            | "yarn.lock"
            | "cargo.lock"
            | "composer.lock"
            | "poetry.lock"
            | "bun.lockb"
            | "bun.lock"
            | ".ds_store"
    ) || lower.ends_with(".min.js")
        || lower.ends_with(".min.css")
        || lower.ends_with(".js.map")
        || lower.ends_with(".css.map")
    {
        return true;
    }
    let ext = lower.rsplit('.').next().unwrap_or("");
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "icns" | "bmp" | "tif" | "tiff" | "heic"
            | "pdf" | "zip" | "tar" | "gz" | "7z" | "rar" | "mexplug" | "mevault"
            | "wasm" | "exe" | "dll" | "so" | "dylib" | "a" | "o" | "class" | "pyc"
            | "mp4" | "mov" | "mkv" | "mp3" | "wav" | "m4a" | "flac"
            | "ttf" | "otf" | "woff" | "woff2" | "sqlite" | "sqlite3" | "db" | "lock"
    )
}

pub fn is_probably_text(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(4096)];
    if sample.contains(&0) {
        return false;
    }
    std::str::from_utf8(bytes).is_ok()
}

pub fn estimate_tokens(text: &str) -> usize {
    let (ascii, non_ascii) = count_chars(text);
    (ascii / 4) + (non_ascii * 2 / 3) + 1
}

fn count_chars(text: &str) -> (usize, usize) {
    let mut ascii = 0usize;
    let mut non_ascii = 0usize;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii += 1;
        } else {
            non_ascii += 1;
        }
    }
    (ascii, non_ascii)
}

pub fn build_tree_text(root_name: &str, rel_paths: &[String]) -> String {
    let mut out = format!("{root_name}/\n");
    for p in rel_paths {
        out.push_str("├── ");
        out.push_str(p);
        out.push('\n');
    }
    out
}

pub fn render_pack(root_name: &str, files: &[(String, String)], format: &str, include_tree: bool) -> String {
    let mut out = String::new();
    let rels: Vec<String> = files.iter().map(|(r, _)| r.clone()).collect();
    if format == "xml" {
        out.push_str(&format!("<repository name=\"{root_name}\" files=\"{}\">\n", files.len()));
        if include_tree {
            out.push_str("<directory_tree>\n");
            out.push_str(&build_tree_text(root_name, &rels));
            out.push_str("</directory_tree>\n");
        }
        for (rel, content) in files {
            out.push_str(&format!("<file path=\"{rel}\">\n{content}\n</file>\n"));
        }
        out.push_str("</repository>\n");
    } else {
        out.push_str(&format!("# {root_name} 源码汇总\n\n"));
        if include_tree {
            out.push_str("## 目录结构\n\n```text\n");
            out.push_str(&build_tree_text(root_name, &rels));
            out.push_str("```\n\n");
        }
        out.push_str("## 源码内容\n\n");
        for (rel, content) in files {
            let lang = lang_from_ext(rel);
            out.push_str(&format!("### `{rel}`\n\n```{lang}\n{content}\n```\n\n"));
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct GitIgnoreRule {
    negated: bool,
    dir_only: bool,
    anchored: bool,
    pattern: String,
}

pub fn parse_gitignore(content: &str) -> Vec<GitIgnoreRule> {
    let mut rules = Vec::new();
    for raw in content.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let negated = if let Some(rest) = line.strip_prefix('!') {
            line = rest;
            true
        } else {
            false
        };
        let dir_only = if let Some(rest) = line.strip_suffix('/') {
            line = rest;
            true
        } else {
            false
        };
        let anchored = if let Some(rest) = line.strip_prefix('/') {
            line = rest;
            true
        } else {
            line.contains('/')
        };
        if line.is_empty() {
            continue;
        }
        rules.push(GitIgnoreRule {
            negated,
            dir_only,
            anchored,
            pattern: line.to_string(),
        });
    }
    rules
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn is_gitignored(rules: &[GitIgnoreRule], rel_path: &str, name: &str, is_dir: bool) -> bool {
    let mut ignored = false;
    for rule in rules {
        if rule.dir_only && !is_dir && !rel_path.contains('/') {
            continue;
        }
        let matched = if rule.anchored {
            glob_match(&rule.pattern, rel_path)
                || rel_path
                    .strip_prefix(&rule.pattern)
                    .map(|rest| rest.starts_with('/'))
                    .unwrap_or(false)
        } else {
            glob_match(&rule.pattern, name)
                || rel_path.split('/').any(|seg| glob_match(&rule.pattern, seg))
        };
        if matched {
            ignored = !rule.negated;
        }
    }
    ignored
}

struct ScanConfig<'a> {
    ignores: &'a BTreeSet<String>,
    gitignore_rules: &'a [GitIgnoreRule],
    skip_hidden_dirs: bool,
    max_file_bytes: u64,
}

fn scan_candidates(
    virtual_dir: &str,
    rel_prefix: &str,
    depth: usize,
    cfg: &ScanConfig<'_>,
    candidates: &mut Vec<CandidateMeta>,
    skipped: &mut usize,
    hit_file_limit: &mut bool,
) {
    if depth > MAX_SCAN_DEPTH || candidates.len() >= MAX_CANDIDATE_FILES {
        if candidates.len() >= MAX_CANDIDATE_FILES {
            *hit_file_limit = true;
        }
        return;
    }
    let mut entries = match host::fs_list(virtual_dir) {
        Ok(list) => list,
        Err(_) => {
            *skipped += 1;
            return;
        }
    };
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for entry in entries {
        if candidates.len() >= MAX_CANDIDATE_FILES {
            *hit_file_limit = true;
            break;
        }
        if entry.name == ".DS_Store" || cfg.ignores.contains(&entry.name) {
            *skipped += 1;
            continue;
        }
        if entry.is_directory && cfg.skip_hidden_dirs && entry.name.starts_with('.') {
            *skipped += 1;
            continue;
        }
        let child_vpath = format!("{}/{}", virtual_dir.trim_end_matches('/'), entry.name);
        let child_rel = if rel_prefix.is_empty() {
            entry.name.clone()
        } else {
            format!("{rel_prefix}/{}", entry.name)
        };
        if !cfg.gitignore_rules.is_empty()
            && is_gitignored(cfg.gitignore_rules, &child_rel, &entry.name, entry.is_directory)
        {
            *skipped += 1;
            continue;
        }
        if entry.is_directory {
            scan_candidates(&child_vpath, &child_rel, depth + 1, cfg, candidates, skipped, hit_file_limit);
        } else {
            if entry.size == 0 || entry.size > cfg.max_file_bytes || is_likely_binary_ext(&entry.name) {
                *skipped += 1;
                continue;
            }
            candidates.push(CandidateMeta {
                rel_path: child_rel,
                vpath: child_vpath,
                size: entry.size,
                est_tokens: (entry.size as usize / 4).max(1),
                selected: true,
            });
        }
    }
}

fn cache_path(work_dir: &str) -> String {
    format!("{}/{}", work_dir.trim_end_matches('/'), CACHE_FILE)
}

fn save_cache(work_dir: &str, cache: &ScanCache) {
    if let Ok(raw) = serde_json::to_string(cache) {
        let _ = fs::write(cache_path(work_dir), raw);
    }
}

fn load_cache(work_dir: &str) -> Option<ScanCache> {
    let raw = fs::read_to_string(cache_path(work_dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn run_scan(
    folder: &PluginFile,
    ignore_raw: &str,
    max_file_kb: i64,
    use_gitignore: bool,
    skip_hidden_dirs: bool,
) -> ScanCache {
    let root_name = folder.display_name();
    let root_vpath = folder.effective_path();
    let ignores: BTreeSet<String> = ignore_raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let gitignore_rules = if use_gitignore {
        let gi_path = format!("{}/.gitignore", root_vpath.trim_end_matches('/'));
        fs::read_to_string(&gi_path)
            .map(|c| parse_gitignore(&c))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let cfg = ScanConfig {
        ignores: &ignores,
        gitignore_rules: &gitignore_rules,
        skip_hidden_dirs,
        max_file_bytes: (max_file_kb.clamp(16, 4096) as u64) * 1024,
    };
    let mut candidates = Vec::new();
    let mut skipped = 0usize;
    let mut hit_file_limit = false;
    scan_candidates(root_vpath, "", 0, &cfg, &mut candidates, &mut skipped, &mut hit_file_limit);
    ScanCache {
        root_name,
        skipped,
        hit_file_limit,
        candidates,
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn build_file_list_items(candidates: &[CandidateMeta], query: &str) -> Vec<Value> {
    let q = query.trim().to_ascii_lowercase();
    candidates
        .iter()
        .filter(|c| q.is_empty() || c.rel_path.to_ascii_lowercase().contains(&q))
        .take(MAX_LIST_ITEMS)
        .map(|c| {
            let file_name = c.rel_path.rsplit('/').next().unwrap_or(&c.rel_path);
            let parent = c.rel_path.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
            json!({
                "id": c.rel_path,
                "title": file_name,
                "detail": parent,
                "badge": format!("~{}t", c.est_tokens),
                "badgeTone": "neutral",
                "checked": c.selected,
                "tooltip": format!("{} ({})", c.rel_path, format_bytes(c.size)),
            })
        })
        .collect()
}

fn build_preview_state(cache: &ScanCache, format: &str, include_tree: bool, max_total_mb: i64) -> BTreeMap<String, Value> {
    let selected: Vec<&CandidateMeta> = cache.candidates.iter().filter(|c| c.selected).collect();
    let rels: Vec<String> = selected.iter().map(|c| c.rel_path.clone()).collect();
    let tree_text = build_tree_text(&cache.root_name, &rels);
    let total_bytes: u64 = selected.iter().map(|c| c.size).sum();
    let est_tokens: usize = selected.iter().map(|c| c.est_tokens).sum();
    let budget_bytes = (max_total_mb.clamp(1, 50) as u64) * 1024 * 1024;
    let budget_pct = ((total_bytes as f64 / budget_bytes.max(1) as f64) * 100.0).clamp(0.0, 100.0);

    let mut sample_files = Vec::new();
    let mut preview_bytes = 0usize;
    for c in selected.iter().take(12) {
        if preview_bytes >= MAX_PREVIEW_BYTES {
            break;
        }
        if let Ok(content) = fs::read_to_string(&c.vpath) {
            let mut clipped = content;
            if clipped.len() > 2400 {
                let mut cut = 2400;
                while cut > 0 && !clipped.is_char_boundary(cut) {
                    cut -= 1;
                }
                clipped.truncate(cut);
                clipped.push_str("\n... (预览截断)");
            }
            preview_bytes += clipped.len();
            sample_files.push((c.rel_path.clone(), clipped));
        }
    }
    let mut preview_text = if sample_files.is_empty() {
        "（当前未选中可读文本文件，或仅在沙盒执行阶段可读）".to_string()
    } else {
        render_pack(&cache.root_name, &sample_files, format, include_tree)
    };
    if selected.len() > sample_files.len() {
        preview_text.push_str(&format!("\n> 预览仅展示前 {} 个文件，导出与复制将包含全部 {} 个勾选文件。\n", sample_files.len(), selected.len()));
    }

    let mut out = BTreeMap::new();
    out.insert("treePreview".into(), json!(tree_text));
    out.insert("contentPreview".into(), json!(preview_text));
    out.insert("selectedCount".into(), json!(selected.len()));
    out.insert("totalCandidates".into(), json!(cache.candidates.len()));
    out.insert("skippedCount".into(), json!(cache.skipped));
    out.insert("estTokensText".into(), json!(format!("≈ {est_tokens} tokens")));
    out.insert("totalSizeText".into(), json!(format_bytes(total_bytes)));
    out.insert("budgetPct".into(), json!(budget_pct));
    out.insert(
        "statusText".into(),
        json!(format!(
            "已选 {}/{} 文件 · {} · ≈ {} tokens · 跳过 {}",
            selected.len(),
            cache.candidates.len(),
            format_bytes(total_bytes),
            est_tokens,
            cache.skipped
        )),
    );
    out
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let folder = inv.files.first().ok_or("未选择项目文件夹")?;
    let cache = run_scan(folder, DEFAULT_IGNORES, 256, true, true);
    save_cache(&inv.work_directory, &cache);

    let mut dm = build_preview_state(&cache, "markdown", true, 10);
    dm.insert("fileItems".into(), json!(build_file_list_items(&cache.candidates, "")));
    dm.insert("selectedFileId".into(), json!(""));
    dm.insert("searchQuery".into(), json!(""));
    dm.insert("ignorePreset".into(), json!("default"));
    dm.insert("ignoreDirs".into(), json!(DEFAULT_IGNORES));
    dm.insert("outputFormat".into(), json!("markdown"));
    dm.insert("maxFileKb".into(), json!(256));
    dm.insert("maxTotalMb".into(), json!(10));
    dm.insert("useGitignore".into(), json!(true));
    dm.insert("skipHiddenDirs".into(), json!(true));
    dm.insert("includeTree".into(), json!(true));
    dm.insert("copyClipboard".into(), json!(true));
    dm.insert("activeTab".into(), json!("preview"));
    dm.insert("isBusy".into(), json!(false));

    let preset_row = ui_v2::segmented_stretch(
        vec![
            json!({ "value": "default", "label": "通用" }),
            json!({ "value": "web", "label": "前端" }),
            json!({ "value": "rust", "label": "Rust" }),
            json!({ "value": "dotnet", "label": ".NET" }),
            json!({ "value": "python", "label": "Python" }),
        ],
        "ignorePreset",
    )
    .on("change", "apply_preset");

    let settings_expander = ui_v2::expander(
        "打包参数与忽略规则",
        false,
        vec![ui_v2::flex_col(
            8.0,
            vec![
                ui_v2::segmented_stretch(
                    vec![
                        json!({ "value": "markdown", "label": "Markdown (.md)" }),
                        json!({ "value": "xml", "label": "XML (.txt)" }),
                    ],
                    "outputFormat",
                )
                .on("change", "refresh_preview"),
                ui_v2::flex_row(
                    8.0,
                    vec![
                        ui_v2::text_variant("单文件上限", "muted").grow(1.0),
                        ui_v2::number_input(16.0, 4096.0, 16.0, "maxFileKb").suffix("KB").width(116.0),
                    ],
                ),
                ui_v2::flex_row(
                    8.0,
                    vec![
                        ui_v2::text_variant("总输出上限", "muted").grow(1.0),
                        ui_v2::number_input(1.0, 50.0, 1.0, "maxTotalMb").suffix("MB").width(116.0),
                    ],
                ),
                ui_v2::text_input("忽略目录（逗号分隔）", "ignoreDirs"),
                ui_v2::toggle("遵循根目录 .gitignore", "useGitignore").on("change", "rescan"),
                ui_v2::toggle("跳过隐藏目录（.git 等）", "skipHiddenDirs").on("change", "rescan"),
                ui_v2::toggle("顶部包含目录树", "includeTree").on("change", "refresh_preview"),
                ui_v2::toggle("导出后自动复制（2 MB 内）", "copyClipboard"),
                ui_v2::button("按当前规则重新扫描", "secondary", "rescan").align_h("stretch"),
            ],
        )],
    );

    let left_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,Auto,Auto,*,Auto"),
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_col(
                8.0,
                vec![
                    preset_row,
                    ui_v2::search_input("搜索文件清单…", "searchQuery").on("change", "filter_files"),
                    ui_v2::flex_row(
                        6.0,
                        vec![
                            ui_v2::badge("", "accent")
                                .bind("text", PluginUiV2Binding::expr("concat('已选 ', string(selectedCount), ' / ', string(totalCandidates))")),
                            ui_v2::spacer(0.0, 0.0).grow(1.0),
                            ui_v2::button("全选", "ghost", "check_all"),
                            ui_v2::button("全不选", "ghost", "uncheck_all"),
                        ],
                    ),
                ],
            )])
            .row(0)
            .padding("10,8"),
            settings_expander.row(1).margin("10,8,10,4"),
            ui_v2::divider(false).row(2),
            ui_v2::list("fileItems", "selectedFileId", "没有匹配的源码文件")
                .id("repo_files_list")
                .row(3)
                .variant("files")
                .prop("spacing", json!(1))
                .prop("padding", json!("6,2"))
                .checkable(true)
                .on("check", "toggle_file"),
            ui_v2::pane_footer(vec![ui_v2::flex_row(
                6.0,
                vec![
                    ui_v2::text_variant("体积预算", "caption"),
                    ui_v2::progress_bar(Some("budgetPct"), false).grow(1.0),
                    ui_v2::badge("", "neutral").bind("text", PluginUiV2Binding::path("totalSizeText")),
                ],
            )])
            .row(4)
            .padding("10,8"),
        ],
    )]);

    let stats_bar = ui_v2::pane_header(vec![ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::badge("", "accent").bind("text", PluginUiV2Binding::path("estTokensText")),
            ui_v2::badge("", "neutral").bind("text", PluginUiV2Binding::path("totalSizeText")),
            ui_v2::badge("", "warning")
                .bind("text", PluginUiV2Binding::expr("concat('跳过 ', string(skippedCount))")),
            ui_v2::spacer(0.0, 0.0).grow(1.0),
            ui_v2::segmented(
                vec![
                    json!({ "value": "markdown", "label": "Markdown" }),
                    json!({ "value": "xml", "label": "XML" }),
                ],
                "outputFormat",
            )
            .on("change", "refresh_preview")
            .shrink(0.0),
        ],
    )])
    .padding("12,8");

    let preview_tab = ui_v2::flex_col(
        0.0,
        vec![
            ui_v2::scroll(vec![ui_v2::markdown("contentPreview").padding("14")])
                .grow(1.0)
                .visible(PluginUiV2Binding::equals("outputFormat", json!("markdown"))),
            ui_v2::code_block("contentPreview", "xml")
                .grow(1.0)
                .visible(PluginUiV2Binding::equals("outputFormat", json!("xml"))),
        ],
    )
    .tab("preview", "实时预览")
    .tab_icon("document");

    let tree_tab = ui_v2::code_block("treePreview", "text")
        .tab("tree", "目录树")
        .tab_icon("code");

    let right_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,*,Auto"),
        vec![
            stats_bar.row(0),
            ui_v2::tabs("activeTab", vec![preview_tab, tree_tab]).row(1),
            ui_v2::pane_footer(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::button("复制全部 (2 MB 内)", "secondary", "copy_pack").shrink(0.0),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::button("生成打包文件", "primary", "export_pack")
                        .bind("label", PluginUiV2Binding::expr("isBusy ? '正在打包…' : '生成打包文件'"))
                        .enabled(PluginUiV2Binding::all(vec![
                            PluginUiV2Binding::path("isBusy").not(),
                            PluginUiV2Binding::gt("selectedCount", 0.0),
                        ]))
                        .local_on(
                            "click",
                            vec![
                                PluginLocalAction::set("isBusy", json!(true)),
                                PluginLocalAction::set("statusText", json!("正在流式写出源码汇总文件…")),
                            ],
                        )
                        .shrink(0.0),
                ],
            )])
            .row(2)
            .padding("12,10"),
        ],
    )]);

    let schema = PluginSurfaceV2Schema::new("repo-pack-v2", "AI 源码打包器")
        .subtitle(format!("项目：{} · 勾选文件并估算 Token", cache.root_name))
        .icon("code")
        .presentation("dialog")
        .size(1140, 740)
        .min_size(820, 540)
        .resizable(true)
        .show_title_bar_divider(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "searchQuery",
            "ignorePreset",
            "ignoreDirs",
            "outputFormat",
            "maxFileKb",
            "maxTotalMb",
            "useGitignore",
            "skipHiddenDirs",
            "includeTree",
            "copyClipboard",
            "activeTab",
            "isBusy",
        ])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("activeTab", json!("preview"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("activeTab", json!("tree"))]),
        ])
        .root(ui_v2::workspace_split(&["364", "*"], &[300.0, 420.0], vec![left_pane, right_pane]));

    Ok(PluginPreparation::with_surface_v2(schema))
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("statusText", json!(format!("操作失败：{err}")))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    let inv = &req.invocation;
    let folder = inv.files.first().ok_or("未选择项目文件夹")?;
    let format = req.data_str("outputFormat").unwrap_or("markdown");
    let include_tree = req.data_bool("includeTree").unwrap_or(true);
    let max_total_mb = req.data_i64("maxTotalMb").unwrap_or(10);
    let max_file_kb = req.data_i64("maxFileKb").unwrap_or(256);
    let use_gitignore = req.data_bool("useGitignore").unwrap_or(true);
    let skip_hidden = req.data_bool("skipHiddenDirs").unwrap_or(true);
    let query = req.data_str("searchQuery").unwrap_or("");

    match req.action_id.as_str() {
        "apply_preset" => {
            let preset = req.data_str("ignorePreset").unwrap_or("default");
            let dirs = ignore_preset_dirs(preset);
            let cache = run_scan(folder, dirs, max_file_kb, use_gitignore, skip_hidden);
            save_cache(&inv.work_directory, &cache);
            let dm = build_preview_state(&cache, format, include_tree, max_total_mb);
            Ok(SurfaceV2Patch::new()
                .set("ignoreDirs", json!(dirs))
                .set("fileItems", json!(build_file_list_items(&cache.candidates, query)))
                .merge_map(dm)
                .build())
        }
        "rescan" => {
            let dirs = req.data_str("ignoreDirs").unwrap_or(DEFAULT_IGNORES);
            let cache = run_scan(folder, dirs, max_file_kb, use_gitignore, skip_hidden);
            save_cache(&inv.work_directory, &cache);
            let dm = build_preview_state(&cache, format, include_tree, max_total_mb);
            Ok(SurfaceV2Patch::new()
                .set("fileItems", json!(build_file_list_items(&cache.candidates, query)))
                .merge_map(dm)
                .toast("已重新扫描目录", "success")
                .build())
        }
        "filter_files" => {
            let cache = load_cache(&inv.work_directory)
                .unwrap_or_else(|| run_scan(folder, req.data_str("ignoreDirs").unwrap_or(DEFAULT_IGNORES), max_file_kb, use_gitignore, skip_hidden));
            Ok(SurfaceV2Patch::new()
                .set("fileItems", json!(build_file_list_items(&cache.candidates, query)))
                .build())
        }
        "toggle_file" => {
            let mut cache = load_cache(&inv.work_directory).ok_or("扫描缓存已失效，请重新扫描")?;
            let id = req.payload_str("itemId").unwrap_or("");
            let checked = req.payload_bool("checked").unwrap_or(true);
            if let Some(item) = cache.candidates.iter_mut().find(|c| c.rel_path == id) {
                item.selected = checked;
            }
            save_cache(&inv.work_directory, &cache);
            let dm = build_preview_state(&cache, format, include_tree, max_total_mb);
            Ok(SurfaceV2Patch::new()
                .set("fileItems", json!(build_file_list_items(&cache.candidates, query)))
                .merge_map(dm)
                .build())
        }
        "check_all" | "uncheck_all" => {
            let target_state = req.action_id == "check_all";
            let mut cache = load_cache(&inv.work_directory).ok_or("扫描缓存已失效，请重新扫描")?;
            let q = query.trim().to_ascii_lowercase();
            for item in &mut cache.candidates {
                if q.is_empty() || item.rel_path.to_ascii_lowercase().contains(&q) {
                    item.selected = target_state;
                }
            }
            save_cache(&inv.work_directory, &cache);
            let dm = build_preview_state(&cache, format, include_tree, max_total_mb);
            Ok(SurfaceV2Patch::new()
                .set("fileItems", json!(build_file_list_items(&cache.candidates, query)))
                .merge_map(dm)
                .build())
        }
        "refresh_preview" => {
            let cache = load_cache(&inv.work_directory).ok_or("扫描缓存已失效，请重新扫描")?;
            let dm = build_preview_state(&cache, format, include_tree, max_total_mb);
            Ok(SurfaceV2Patch::new().merge_map(dm).build())
        }
        "copy_pack" => {
            let cache = load_cache(&inv.work_directory).ok_or("扫描缓存已失效，请重新扫描")?;
            let (out_path, _, _, _, _, _, bytes) = write_pack_stream(
                &inv.work_directory,
                &cache,
                format,
                include_tree,
                max_total_mb as usize * 1024 * 1024,
            )?;
            if bytes > 2 * 1024 * 1024 {
                return Err("打包结果超过 2 MB 剪贴板安全上限，请直接点击「生成打包文件」".into());
            }
            let text = fs::read_to_string(&out_path).map_err(|e| e.to_string())?;
            let _ = host::clipboard_write_text(&text);
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(text))
                .set("statusText", json!("已复制全部勾选源码到剪贴板"))
                .toast("已复制到剪贴板", "success")
                .build())
        }
        "export_pack" => {
            let cache = load_cache(&inv.work_directory).ok_or("扫描缓存已失效，请重新扫描")?;
            let copy_clipboard = req.data_bool("copyClipboard").unwrap_or(true);
            let res = finalize_pack_result(folder, &inv.work_directory, &cache, format, include_tree, max_total_mb as usize, copy_clipboard)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn write_and_count(
    writer: &mut BufWriter<File>,
    s: &str,
    written_bytes: &mut usize,
    ascii_chars: &mut usize,
    non_ascii_chars: &mut usize,
) -> Result<(), String> {
    writer.write_all(s.as_bytes()).map_err(|e| format!("写出打包文件失败：{e}"))?;
    *written_bytes += s.len();
    let (a, na) = count_chars(s);
    *ascii_chars += a;
    *non_ascii_chars += na;
    Ok(())
}

fn write_pack_stream(
    work_dir: &str,
    cache: &ScanCache,
    format: &str,
    include_tree: bool,
    max_total_bytes: usize,
) -> Result<(String, String, usize, usize, usize, usize, usize), String> {
    let mut accepted: Vec<&CandidateMeta> = Vec::new();
    let mut budget_used = 0usize;
    let mut truncated_by_budget = 0usize;
    for cand in cache.candidates.iter().filter(|c| c.selected) {
        match fs::read(&cand.vpath) {
            Ok(bytes) if is_probably_text(&bytes) => {
                let est = bytes.len() + cand.rel_path.len() + 64;
                if !accepted.is_empty() && budget_used + est > max_total_bytes {
                    truncated_by_budget += 1;
                    continue;
                }
                budget_used += est;
                accepted.push(cand);
            }
            _ => {}
        }
    }
    if accepted.is_empty() {
        return Err("没有符合条件的可读文本文件被纳入。".into());
    }

    let ext = if format == "xml" { "txt" } else { "md" };
    let suggested = format!("{}_ai_pack.{ext}", cache.root_name);
    let out_path = format!("{}/{}", work_dir.trim_end_matches('/'), suggested);
    let file = File::create(&out_path).map_err(|e| format!("创建输出文件失败：{e}"))?;
    let mut writer = BufWriter::with_capacity(64 * 1024, file);

    let mut written_bytes = 0usize;
    let mut ascii_chars = 0usize;
    let mut non_ascii_chars = 0usize;
    let mut total_lines = 0usize;
    let rels: Vec<String> = accepted.iter().map(|c| c.rel_path.clone()).collect();

    if format == "xml" {
        let header = format!("<repository name=\"{}\" files=\"{}\">\n", cache.root_name, accepted.len());
        write_and_count(&mut writer, &header, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
        if include_tree {
            write_and_count(&mut writer, "<directory_tree>\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
            let tree = build_tree_text(&cache.root_name, &rels);
            write_and_count(&mut writer, &tree, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
            write_and_count(&mut writer, "</directory_tree>\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
        }
        for cand in &accepted {
            if let Ok(content) = fs::read_to_string(&cand.vpath) {
                total_lines += content.lines().count();
                let open = format!("<file path=\"{}\">\n", cand.rel_path);
                write_and_count(&mut writer, &open, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
                write_and_count(&mut writer, &content, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
                write_and_count(&mut writer, "\n</file>\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
            }
        }
        write_and_count(&mut writer, "</repository>\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
    } else {
        let header = format!("# {} 源码汇总\n\n", cache.root_name);
        write_and_count(&mut writer, &header, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
        if include_tree {
            write_and_count(&mut writer, "## 目录结构\n\n```text\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
            let tree = build_tree_text(&cache.root_name, &rels);
            write_and_count(&mut writer, &tree, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
            write_and_count(&mut writer, "```\n\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
        }
        write_and_count(&mut writer, "## 源码内容\n\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
        for cand in &accepted {
            if let Ok(content) = fs::read_to_string(&cand.vpath) {
                total_lines += content.lines().count();
                let lang = lang_from_ext(&cand.rel_path);
                let open = format!("### `{}`\n\n```{lang}\n", cand.rel_path);
                write_and_count(&mut writer, &open, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
                write_and_count(&mut writer, &content, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
                write_and_count(&mut writer, "\n```\n\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
            }
        }
    }

    writer.flush().map_err(|e| format!("写入缓存刷新失败：{e}"))?;
    let tokens = (ascii_chars / 4) + (non_ascii_chars * 2 / 3) + 1;
    Ok((out_path, suggested, accepted.len(), truncated_by_budget, total_lines, tokens, written_bytes))
}

fn finalize_pack_result(
    folder: &PluginFile,
    work_dir: &str,
    cache: &ScanCache,
    format: &str,
    include_tree: bool,
    max_total_mb: usize,
    copy_clipboard: bool,
) -> Result<PluginResult, String> {
    report_progress(&PluginProgress {
        message: "正在流式写出源码汇总文件…".into(),
        percent: Some(70.0),
        show_in_task_panel: true,
        task_title: Some("AI 源码打包".into()),
    });
    let (out_path, suggested, count, truncated_by_budget, total_lines, tokens, written_bytes) =
        write_pack_stream(work_dir, cache, format, include_tree, max_total_mb * 1024 * 1024)?;
    let clipboard_text = if copy_clipboard && written_bytes <= 2 * 1024 * 1024 {
        fs::read_to_string(&out_path).ok()
    } else {
        None
    };
    let copied = clipboard_text.is_some();

    let mut skip_note = format!("跳过 {} 个忽略/二进制/超大项", cache.skipped);
    if truncated_by_budget > 0 {
        skip_note.push_str(&format!("，另有 {truncated_by_budget} 个文件因达到 {max_total_mb} MB 总上限未纳入"));
    }
    if cache.hit_file_limit {
        skip_note.push_str("（已达单次扫描上限）");
    }

    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: Some(folder.path.clone()),
            subdirectory: None,
        }],
        clipboard_text,
        notification: Some(format!(
            "已打包 {count} 个文件（约 {tokens} Tokens）{}",
            if copied { "并复制到剪贴板" } else { "" }
        )),
        result_view: Some(PluginResultViewSchema {
            title: format!("AI 源码打包完成：{}", cache.root_name),
            summary: Some(if copied {
                "已生成汇总文件并同步复制到系统剪贴板，可直接粘贴给 AI。".into()
            } else {
                "已生成源码汇总文件（体积超过 2 MB 未写入剪贴板，请直接查看输出文件）。".into()
            }),
            items: vec![
                PluginResultItem { label: "输出文件".into(), value: suggested, copyable: true },
                PluginResultItem { label: "纳入文件".into(), value: format!("{count} 个（{skip_note}）"), copyable: false },
                PluginResultItem { label: "代码总行数".into(), value: format!("{total_lines} 行"), copyable: false },
                PluginResultItem { label: "估算 Token 数".into(), value: format!("≈ {tokens} tokens（{written_bytes} 字节）"), copyable: true },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let folder = inv.files.first().ok_or("未选择项目文件夹")?;
    let format = inv.param_str("outputFormat").unwrap_or("markdown");
    let max_kb = inv.param_i64("maxFileKb").unwrap_or(256).clamp(16, 4096);
    let max_total_mb = inv.param_i64("maxTotalMb").unwrap_or(10).clamp(1, 50) as usize;
    let ignore_raw = inv.param_str("ignoreDirs").unwrap_or(DEFAULT_IGNORES);
    let use_gitignore = inv.param_bool("useGitignore").unwrap_or(true);
    let skip_hidden_dirs = inv.param_bool("skipHiddenDirs").unwrap_or(true);
    let include_tree = inv.param_bool("includeTree").unwrap_or(true);
    let copy_clipboard = inv.param_bool("copyClipboard").unwrap_or(true);

    let cache = run_scan(folder, ignore_raw, max_kb, use_gitignore, skip_hidden_dirs);
    if cache.candidates.is_empty() {
        return Err("未在目录中找到符合条件的可读源码文本文件。".into());
    }
    finalize_pack_result(folder, &inv.work_directory, &cache, format, include_tree, max_total_mb, copy_clipboard)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_markdown_and_xml_work() {
        let files = vec![
            ("README.md".into(), "# Hi".into()),
            ("src/main.rs".into(), "fn main() {}".into()),
        ];
        let md = render_pack("demo", &files, "markdown", true);
        assert!(md.contains("```rust"));
        assert!(md.contains("├── src/main.rs"));
        let xml = render_pack("demo", &files, "xml", true);
        assert!(xml.contains("<file path=\"src/main.rs\">"));
        assert!(estimate_tokens(&md) > 5);
        assert!(is_likely_binary_ext("icon.png"));
        assert!(is_likely_binary_ext("pnpm-lock.yaml"));
        assert!(is_likely_binary_ext("bundle.min.js"));
        assert!(!is_likely_binary_ext("main.rs"));
    }

    #[test]
    fn gitignore_rules_match_real_patterns() {
        let rules = parse_gitignore("# comment\n/dist\ntest-results\n.temp/\n*.log\nmcpapp/*\n!mcpapp/apps/\n");
        assert!(is_gitignored(&rules, "dist", "dist", true));
        assert!(is_gitignored(&rules, "test-results", "test-results", true));
        assert!(is_gitignored(&rules, ".temp", ".temp", true));
        assert!(is_gitignored(&rules, "logs/app.log", "app.log", false));
        assert!(is_gitignored(&rules, "mcpapp/build", "build", true));
        assert!(!is_gitignored(&rules, "mcpapp/apps", "apps", true));
        assert!(!is_gitignored(&rules, "src/index.ts", "index.ts", false));
    }

    #[test]
    fn surface_v2_validates_and_toggles_files() {
        let tmp = std::env::temp_dir().join("mep_repo_pack_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let src_file = tmp.join("main.rs");
        fs::write(&src_file, "fn main() { println!(\"hi\"); }\n").unwrap();

        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "pack-for-ai".into(),
            files: vec![PluginFile {
                path: tmp.to_string_lossy().into(),
                source: "local".into(),
                is_directory: true,
                virtual_path: Some(tmp.to_string_lossy().into()),
                file_name: Some("demo_repo".into()),
            }],
            work_directory: tmp.to_string_lossy().into(),
            parameters: None,
            culture: "zh-CN".into(),
        };

        let root_str = tmp.to_string_lossy().to_string();
        mock_host::with_mock(
            move |op, req| match op {
                "fs.list" if req["path"].as_str() == Some(root_str.as_str()) => Ok(json!({
                    "entries": [
                        { "name": "main.rs", "isDirectory": false, "size": 32 },
                        { "name": "notes.md", "isDirectory": false, "size": 120 },
                        { "name": "node_modules", "isDirectory": true, "size": 0 }
                    ]
                })),
                _ => Ok(json!({ "entries": [] })),
            },
            || {
                let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
                let issues = validate_surface_v2(&s);
                assert!(issues.is_empty(), "issues: {issues:?}");

                let ev = PluginSurfaceV2EventRequest {
                    surface_version: 2,
                    invocation: inv.clone(),
                    surface_id: "repo-pack-v2".into(),
                    action_id: "toggle_file".into(),
                    node_id: None,
                    event_type: None,
                    payload: Some(BTreeMap::from([("itemId".into(), json!("notes.md")), ("checked".into(), json!(false))])),
                    data_model: Some(BTreeMap::from([("outputFormat".into(), json!("xml"))])),
                    form_values: None,
                };
                let upd = handle_surface_event(&ev).unwrap();
                assert_eq!(upd.patch_data.unwrap()["selectedCount"], json!(1));
            },
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
