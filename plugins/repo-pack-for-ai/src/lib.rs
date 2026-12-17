use macexplorer_plugin_sdk::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};

export_plugin!(handle);

const DEFAULT_IGNORES: &str = "node_modules,target,bin,obj,dist,build,out,coverage,test-results,playwright-report,__pycache__,vendor,tmp,temp,logs";
const MAX_SCAN_DEPTH: usize = 20;
const MAX_CANDIDATE_FILES: usize = 10_000;

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let inv: PluginInvocation =
        serde_json::from_slice(req_bytes).map_err(|e| format!("无效调用请求：{e}"))?;
    match action {
        "prepare" => serde_json::to_vec(&prepare(&inv)?).map_err(|e| e.to_string()),
        "execute" => serde_json::to_vec(&execute(&inv)?).map_err(|e| e.to_string()),
        _ => Err(format!("不支持的动作：{action}")),
    }
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let folder = inv.files.first().map(|f| f.display_name()).unwrap_or_else(|| "项目".into());
    Ok(PluginPreparation {
        form: Some(PluginFormSchema {
            title: format!("打包「{folder}」喂给 AI"),
            subtitle: Some("自动遵循 .gitignore 并跳过隐藏目录、构建产物与二进制文件，流式生成适合 LLM 阅读的源码汇总。".into()),
            submit_label: Some("开始打包".into()),
            fields: vec![
                PluginFormField {
                    id: "outputFormat".into(),
                    field_type: "segmented".into(),
                    label: "输出格式".into(),
                    default: Some(json!("markdown")),
                    options: Some(vec![
                        PluginSelectOption { value: "markdown".into(), label: "Markdown (.md)".into(), description: None },
                        PluginSelectOption { value: "xml".into(), label: "XML 标签 (.txt)".into(), description: None },
                    ]),
                    ..Default::default()
                },
                PluginFormField {
                    id: "maxFileKb".into(),
                    field_type: "number".into(),
                    label: "单文件大小上限".into(),
                    default: Some(json!(256)),
                    min: Some(16.0),
                    max: Some(4096.0),
                    step: Some(16.0),
                    suffix: Some("KB".into()),
                    ..Default::default()
                },
                PluginFormField {
                    id: "maxTotalMb".into(),
                    field_type: "number".into(),
                    label: "总输出体积上限".into(),
                    default: Some(json!(10)),
                    min: Some(1.0),
                    max: Some(50.0),
                    step: Some(1.0),
                    suffix: Some("MB".into()),
                    ..Default::default()
                },
                PluginFormField {
                    id: "ignoreDirs".into(),
                    field_type: "text".into(),
                    label: "忽略目录（逗号分隔）".into(),
                    default: Some(json!(DEFAULT_IGNORES)),
                    ..Default::default()
                },
                PluginFormField {
                    id: "useGitignore".into(),
                    field_type: "toggle".into(),
                    label: "遵循根目录 .gitignore 规则".into(),
                    default: Some(json!(true)),
                    ..Default::default()
                },
                PluginFormField {
                    id: "skipHiddenDirs".into(),
                    field_type: "toggle".into(),
                    label: "跳过隐藏目录（如 .git / .temp / .vscode）".into(),
                    default: Some(json!(true)),
                    ..Default::default()
                },
                PluginFormField {
                    id: "includeTree".into(),
                    field_type: "toggle".into(),
                    label: "在顶部包含目录树结构".into(),
                    default: Some(json!(true)),
                    ..Default::default()
                },
                PluginFormField {
                    id: "copyClipboard".into(),
                    field_type: "toggle".into(),
                    label: "完成后自动复制到剪贴板（2 MB 内）".into(),
                    default: Some(json!(true)),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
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
        if rule.dir_only && !is_dir {
            // Check if any ancestor directory matched the dir_only rule
            if !rel_path.contains('/') {
                continue;
            }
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

struct CandidateFile {
    rel_path: String,
    vpath: String,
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
    candidates: &mut Vec<CandidateFile>,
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
            scan_candidates(
                &child_vpath,
                &child_rel,
                depth + 1,
                cfg,
                candidates,
                skipped,
                hit_file_limit,
            );
        } else {
            if entry.size == 0 || entry.size > cfg.max_file_bytes || is_likely_binary_ext(&entry.name) {
                *skipped += 1;
                continue;
            }
            candidates.push(CandidateFile {
                rel_path: child_rel,
                vpath: child_vpath,
            });
        }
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

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let folder = inv.files.first().ok_or("未选择项目文件夹")?;
    let root_name = folder.display_name();
    let root_vpath = folder.effective_path();
    let format = inv.param_str("outputFormat").unwrap_or("markdown");
    let max_kb = inv.param_i64("maxFileKb").unwrap_or(256).clamp(16, 4096) as u64;
    let max_total_mb = inv.param_i64("maxTotalMb").unwrap_or(10).clamp(1, 50) as usize;
    let max_total_bytes = max_total_mb * 1024 * 1024;
    let ignore_raw = inv.param_str("ignoreDirs").unwrap_or(DEFAULT_IGNORES);
    let use_gitignore = inv.param_bool("useGitignore").unwrap_or(true);
    let skip_hidden_dirs = inv.param_bool("skipHiddenDirs").unwrap_or(true);
    let include_tree = inv.param_bool("includeTree").unwrap_or(true);
    let copy_clipboard = inv.param_bool("copyClipboard").unwrap_or(true);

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

    report_progress(&PluginProgress {
        message: format!("正在扫描「{root_name}」目录…"),
        percent: Some(15.0),
        show_in_task_panel: true,
        task_title: Some("AI 源码打包".into()),
    });

    let cfg = ScanConfig {
        ignores: &ignores,
        gitignore_rules: &gitignore_rules,
        skip_hidden_dirs,
        max_file_bytes: max_kb * 1024,
    };
    let mut candidates = Vec::new();
    let mut skipped = 0usize;
    let mut hit_file_limit = false;
    scan_candidates(root_vpath, "", 0, &cfg, &mut candidates, &mut skipped, &mut hit_file_limit);

    if candidates.is_empty() {
        return Err("未在目录中找到符合条件的可读源码文本文件。".into());
    }

    report_progress(&PluginProgress {
        message: format!("发现 {} 个候选文件，正在流式打包…", candidates.len()),
        percent: Some(45.0),
        show_in_task_panel: true,
        task_title: Some("AI 源码打包".into()),
    });

    // Pass 1: filter valid text files within total byte budget (keep only metadata in RAM)
    let mut accepted: Vec<CandidateFile> = Vec::new();
    let mut budget_used = 0usize;
    let mut truncated_by_budget = 0usize;
    for cand in candidates {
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
            _ => skipped += 1,
        }
    }

    if accepted.is_empty() {
        return Err("未在目录中找到符合条件的可读源码文本文件。".into());
    }

    report_progress(&PluginProgress {
        message: format!("正在写出 {} 个源码文件…", accepted.len()),
        percent: Some(75.0),
        show_in_task_panel: true,
        task_title: Some("AI 源码打包".into()),
    });

    let ext = if format == "xml" { "txt" } else { "md" };
    let suggested = format!("{root_name}_ai_pack.{ext}");
    let out_path = format!("/work/{suggested}");
    let file = File::create(&out_path).map_err(|e| format!("创建输出文件失败：{e}"))?;
    let mut writer = BufWriter::with_capacity(64 * 1024, file);

    let mut written_bytes = 0usize;
    let mut ascii_chars = 0usize;
    let mut non_ascii_chars = 0usize;
    let mut total_lines = 0usize;
    let rels: Vec<String> = accepted.iter().map(|c| c.rel_path.clone()).collect();

    if format == "xml" {
        let header = format!("<repository name=\"{root_name}\" files=\"{}\">\n", accepted.len());
        write_and_count(&mut writer, &header, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
        if include_tree {
            write_and_count(&mut writer, "<directory_tree>\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
            let tree = build_tree_text(&root_name, &rels);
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
        let header = format!("# {root_name} 源码汇总\n\n");
        write_and_count(&mut writer, &header, &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
        if include_tree {
            write_and_count(&mut writer, "## 目录结构\n\n```text\n", &mut written_bytes, &mut ascii_chars, &mut non_ascii_chars)?;
            let tree = build_tree_text(&root_name, &rels);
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
    drop(writer);

    let tokens = (ascii_chars / 4) + (non_ascii_chars * 2 / 3) + 1;
    let clipboard_text = if copy_clipboard && written_bytes <= 2 * 1024 * 1024 {
        fs::read_to_string(&out_path).ok()
    } else {
        None
    };
    let copied = clipboard_text.is_some();

    let mut skip_note = format!("跳过 {} 个忽略/二进制/超大项", skipped);
    if truncated_by_budget > 0 {
        skip_note.push_str(&format!("，另有 {} 个文件因达到 {} MB 总上限未纳入", truncated_by_budget, max_total_mb));
    }
    if hit_file_limit {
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
            "已打包 {} 个文件（约 {} Tokens）{}",
            accepted.len(),
            tokens,
            if copied { "并复制到剪贴板" } else { "" }
        )),
        result_view: Some(PluginResultViewSchema {
            title: format!("AI 源码打包完成：{root_name}"),
            summary: Some(if copied {
                "已生成汇总文件并同步复制到系统剪贴板，可直接粘贴给 AI。".into()
            } else {
                "已生成源码汇总文件（体积超过 2 MB 未写入剪贴板，请直接查看输出文件）。".into()
            }),
            items: vec![
                PluginResultItem { label: "输出文件".into(), value: suggested, copyable: true },
                PluginResultItem { label: "纳入文件".into(), value: format!("{} 个（{skip_note}）", accepted.len()), copyable: false },
                PluginResultItem { label: "代码总行数".into(), value: format!("{total_lines} 行"), copyable: false },
                PluginResultItem { label: "估算 Token 数".into(), value: format!("≈ {tokens} tokens（{} 字节）", written_bytes), copyable: true },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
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
        let rules = parse_gitignore(
            "# comment\n/dist\ntest-results\n.temp/\n*.log\nmcpapp/*\n!mcpapp/apps/\n",
        );
        assert!(is_gitignored(&rules, "dist", "dist", true));
        assert!(is_gitignored(&rules, "test-results", "test-results", true));
        assert!(is_gitignored(&rules, ".temp", ".temp", true));
        assert!(is_gitignored(&rules, "logs/app.log", "app.log", false));
        assert!(is_gitignored(&rules, "mcpapp/build", "build", true));
        assert!(!is_gitignored(&rules, "mcpapp/apps", "apps", true));
        assert!(!is_gitignored(&rules, "src/index.ts", "index.ts", false));
    }
}
