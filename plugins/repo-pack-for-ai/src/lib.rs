use macexplorer_plugin_sdk::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;

export_plugin!(handle);

const DEFAULT_IGNORES: &str = ".git,node_modules,target,bin,obj,dist,build,.venv,__pycache__,.next,.nuxt,.idea,.vscode,vendor";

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
            subtitle: Some("自动跳过版本库、依赖目录与二进制文件，生成适合 LLM 阅读的源码汇总。".into()),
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
                    id: "ignoreDirs".into(),
                    field_type: "text".into(),
                    label: "忽略目录（逗号分隔）".into(),
                    default: Some(json!(DEFAULT_IGNORES)),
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
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "icns" | "bmp" | "tif" | "tiff" | "heic"
            | "pdf" | "zip" | "tar" | "gz" | "7z" | "rar" | "mexplug" | "mevault"
            | "wasm" | "exe" | "dll" | "so" | "dylib" | "a" | "o" | "class" | "pyc"
            | "mp4" | "mov" | "mkv" | "mp3" | "wav" | "m4a" | "flac"
            | "ttf" | "otf" | "woff" | "woff2" | "sqlite" | "db" | "lock"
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
    let mut ascii = 0usize;
    let mut non_ascii = 0usize;
    for ch in text.chars() {
        if ch.is_ascii() { ascii += 1; } else { non_ascii += 1; }
    }
    (ascii / 4) + (non_ascii * 2 / 3) + 1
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

fn scan_dir(
    virtual_dir: &str,
    rel_prefix: &str,
    ignores: &BTreeSet<String>,
    max_bytes: u64,
    collected: &mut Vec<(String, String)>,
    skipped: &mut usize,
) -> Result<(), String> {
    let mut entries = host::fs_list(virtual_dir)?;
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for entry in entries {
        if ignores.contains(&entry.name) || entry.name == ".DS_Store" {
            *skipped += 1;
            continue;
        }
        let child_vpath = format!("{}/{}", virtual_dir.trim_end_matches('/'), entry.name);
        let child_rel = if rel_prefix.is_empty() {
            entry.name.clone()
        } else {
            format!("{rel_prefix}/{}", entry.name)
        };
        if entry.is_directory {
            scan_dir(&child_vpath, &child_rel, ignores, max_bytes, collected, skipped)?;
        } else {
            if entry.size > max_bytes || is_likely_binary_ext(&entry.name) {
                *skipped += 1;
                continue;
            }
            match fs::read(&child_vpath) {
                Ok(bytes) if is_probably_text(&bytes) => {
                    if let Ok(text) = String::from_utf8(bytes) {
                        collected.push((child_rel, text));
                    } else {
                        *skipped += 1;
                    }
                }
                _ => *skipped += 1,
            }
        }
    }
    Ok(())
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let folder = inv.files.first().ok_or("未选择项目文件夹")?;
    let root_name = folder.display_name();
    let format = inv.param_str("outputFormat").unwrap_or("markdown");
    let max_kb = inv.param_i64("maxFileKb").unwrap_or(256).clamp(16, 4096) as u64;
    let ignore_raw = inv.param_str("ignoreDirs").unwrap_or(DEFAULT_IGNORES);
    let include_tree = inv.param_bool("includeTree").unwrap_or(true);
    let copy_clipboard = inv.param_bool("copyClipboard").unwrap_or(true);

    let ignores: BTreeSet<String> = ignore_raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    report_progress(&PluginProgress {
        message: format!("正在扫描「{root_name}」源码…"),
        percent: Some(30.0),
        show_in_task_panel: true,
        task_title: Some("AI 源码打包".into()),
    });

    let mut files = Vec::new();
    let mut skipped = 0usize;
    scan_dir(folder.effective_path(), "", &ignores, max_kb * 1024, &mut files, &mut skipped)?;
    if files.is_empty() {
        return Err("未在目录中找到符合条件的可读源码文本文件。".into());
    }

    let packed = render_pack(&root_name, &files, format, include_tree);
    let tokens = estimate_tokens(&packed);
    let total_lines: usize = files.iter().map(|(_, c)| c.lines().count()).sum();
    let ext = if format == "xml" { "txt" } else { "md" };
    let suggested = format!("{root_name}_ai_pack.{ext}");
    let out_path = format!("/work/{suggested}");
    fs::write(&out_path, &packed).map_err(|e| format!("写出打包文件失败：{e}"))?;

    let copied = copy_clipboard && packed.len() <= 2 * 1024 * 1024;
    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: Some(folder.path.clone()),
            subdirectory: None,
        }],
        clipboard_text: if copied { Some(packed.clone()) } else { None },
        notification: Some(format!(
            "已打包 {} 个文件（约 {} Tokens）{}",
            files.len(),
            tokens,
            if copied { "并复制到剪贴板" } else { "" }
        )),
        result_view: Some(PluginResultViewSchema {
            title: format!("AI 源码打包完成：{root_name}"),
            summary: Some(if copied {
                "已生成汇总文件并同步复制到系统剪贴板，可直接粘贴给 AI。".into()
            } else {
                "已生成源码汇总文件。".into()
            }),
            items: vec![
                PluginResultItem { label: "输出文件".into(), value: suggested, copyable: true },
                PluginResultItem { label: "纳入文件".into(), value: format!("{} 个（跳过 {} 个忽略/二进制/超大项）", files.len(), skipped), copyable: false },
                PluginResultItem { label: "代码总行数".into(), value: format!("{total_lines} 行"), copyable: false },
                PluginResultItem { label: "估算 Token 数".into(), value: format!("≈ {tokens} tokens（{} 字节）", packed.len()), copyable: true },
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
        assert!(!is_likely_binary_ext("main.rs"));
    }
}
