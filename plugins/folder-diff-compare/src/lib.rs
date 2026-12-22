use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

export_plugin!(handle);

const MAX_PREVIEW_LINES: usize = 300;
const MAX_DIFF_CHARS: usize = 48_000;
const MAX_TABLE_ITEMS: usize = 500;
const CACHE_FILE: &str = "folder_diff_cache.json";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSummary {
    pub identical: Vec<String>,
    pub modified: Vec<String>,
    pub left_only: Vec<String>,
    pub right_only: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiffEntry {
    path: String,
    status: String,
    status_label: String,
    left_size: u64,
    right_size: u64,
    left_hash: String,
    right_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FolderScanCache {
    left_name: String,
    right_name: String,
    left_count: usize,
    right_count: usize,
    summary: DiffSummary,
    entries: Vec<DiffEntry>,
    report_md: String,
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

pub fn diff_maps(left: &BTreeMap<String, String>, right: &BTreeMap<String, String>) -> DiffSummary {
    let mut keys = BTreeSet::new();
    keys.extend(left.keys().cloned());
    keys.extend(right.keys().cloned());
    let mut out = DiffSummary::default();
    for k in keys {
        match (left.get(&k), right.get(&k)) {
            (Some(a), Some(b)) if a == b => out.identical.push(k),
            (Some(_), Some(_)) => out.modified.push(k),
            (Some(_), None) => out.left_only.push(k),
            (None, Some(_)) => out.right_only.push(k),
            (None, None) => {}
        }
    }
    out
}

pub fn build_unified_diff(
    left_label: &str,
    right_label: &str,
    left_text: &str,
    right_text: &str,
    max_diff_lines: usize,
) -> (String, usize) {
    let ll: Vec<&str> = left_text.lines().collect();
    let rl: Vec<&str> = right_text.lines().collect();
    let max_len = ll.len().max(rl.len());
    let mut diff_count = 0usize;
    let mut body = String::new();
    let mut emitted = 0usize;

    let mut i = 0usize;
    while i < max_len {
        let a = ll.get(i).copied();
        let b = rl.get(i).copied();
        if a != b {
            diff_count += 1;
            if emitted < max_diff_lines {
                if let Some(la) = a {
                    body.push('-');
                    body.push_str(la);
                    body.push('\n');
                }
                if let Some(rb) = b {
                    body.push('+');
                    body.push_str(rb);
                    body.push('\n');
                }
                emitted += 1;
            }
        } else if emitted < max_diff_lines {
            if let Some(same_line) = a {
                body.push(' ');
                body.push_str(same_line);
                body.push('\n');
            }
            emitted += 1;
        }
        i += 1;
    }

    if diff_count == 0 {
        return (String::new(), 0);
    }

    let mut out = format!(
        "--- a/{left_label}\n+++ b/{right_label}\n@@ -1,{} +1,{} @@\n{body}",
        ll.len(),
        rl.len()
    );
    if out.len() > MAX_DIFF_CHARS {
        let mut cut = MAX_DIFF_CHARS;
        while cut > 0 && !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("\n...（差异内容较长，预览已截断；导出报告可查看详情）\n");
    }
    (out, diff_count)
}

fn cache_path(work_dir: &str) -> String {
    format!("{}/{}", work_dir.trim_end_matches('/'), CACHE_FILE)
}

fn save_cache(work_dir: &str, cache: &FolderScanCache) {
    if let Ok(raw) = serde_json::to_string(cache) {
        let _ = fs::write(cache_path(work_dir), raw);
    }
}

fn load_cache(work_dir: &str) -> Option<FolderScanCache> {
    let raw = fs::read_to_string(cache_path(work_dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn scan_file_meta(dir: &str, rel_prefix: &str, map: &mut BTreeMap<String, (String, u64)>) -> Result<(), String> {
    let mut entries = host::fs_list(dir)?;
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for e in entries {
        if e.name == ".DS_Store" {
            continue;
        }
        let vp = format!("{}/{}", dir.trim_end_matches('/'), e.name);
        let rel = if rel_prefix.is_empty() {
            e.name
        } else {
            format!("{rel_prefix}/{}", e.name)
        };
        if e.is_directory {
            scan_file_meta(&vp, &rel, map)?;
        } else {
            let hex = host::hash_file("sha256", &vp)?;
            map.insert(rel, (hex, e.size));
        }
    }
    Ok(())
}

fn build_folder_cache(left: &PluginFile, right: &PluginFile) -> Result<FolderScanCache, String> {
    let ln = left.display_name();
    let rn = right.display_name();

    report_progress(&PluginProgress {
        message: format!("正在扫描左侧目录「{ln}」…"),
        percent: Some(30.0),
        show_in_task_panel: true,
        task_title: Some("目录差异对比".into()),
    });
    let mut left_meta = BTreeMap::new();
    scan_file_meta(left.effective_path(), "", &mut left_meta)?;

    report_progress(&PluginProgress {
        message: format!("正在扫描右侧目录「{rn}」…"),
        percent: Some(70.0),
        show_in_task_panel: true,
        task_title: Some("目录差异对比".into()),
    });
    let mut right_meta = BTreeMap::new();
    scan_file_meta(right.effective_path(), "", &mut right_meta)?;

    let left_hashes: BTreeMap<String, String> =
        left_meta.iter().map(|(k, (h, _))| (k.clone(), h.clone())).collect();
    let right_hashes: BTreeMap<String, String> =
        right_meta.iter().map(|(k, (h, _))| (k.clone(), h.clone())).collect();
    let summary = diff_maps(&left_hashes, &right_hashes);

    let mut all_keys = BTreeSet::new();
    all_keys.extend(left_meta.keys().cloned());
    all_keys.extend(right_meta.keys().cloned());

    let mut entries = Vec::with_capacity(all_keys.len());
    for k in all_keys {
        match (left_meta.get(&k), right_meta.get(&k)) {
            (Some((lh, ls)), Some((rh, rs))) if lh == rh => entries.push(DiffEntry {
                path: k,
                status: "identical".into(),
                status_label: "一致".into(),
                left_size: *ls,
                right_size: *rs,
                left_hash: lh.clone(),
                right_hash: rh.clone(),
            }),
            (Some((lh, ls)), Some((rh, rs))) => entries.push(DiffEntry {
                path: k,
                status: "modified".into(),
                status_label: "修改".into(),
                left_size: *ls,
                right_size: *rs,
                left_hash: lh.clone(),
                right_hash: rh.clone(),
            }),
            (Some((lh, ls)), None) => entries.push(DiffEntry {
                path: k,
                status: "left_only".into(),
                status_label: "仅左".into(),
                left_size: *ls,
                right_size: 0,
                left_hash: lh.clone(),
                right_hash: String::new(),
            }),
            (None, Some((rh, rs))) => entries.push(DiffEntry {
                path: k,
                status: "right_only".into(),
                status_label: "仅右".into(),
                left_size: 0,
                right_size: *rs,
                left_hash: String::new(),
                right_hash: rh.clone(),
            }),
            (None, None) => {}
        }
    }

    let report_md = build_folder_report_md(&ln, &rn, left_meta.len(), right_meta.len(), &summary);
    Ok(FolderScanCache {
        left_name: ln,
        right_name: rn,
        left_count: left_meta.len(),
        right_count: right_meta.len(),
        summary,
        entries,
        report_md,
    })
}

fn build_folder_report_md(
    ln: &str,
    rn: &str,
    left_count: usize,
    right_count: usize,
    summary: &DiffSummary,
) -> String {
    let mut md = format!(
        "# 目录找不同报告\n\n- 左侧目录：`{ln}`（{left_count} 个文件）\n- 右侧目录：`{rn}`（{right_count} 个文件）\n\n## 统计汇总\n\n| 状态 | 文件数 |\n| :--- | ---: |\n| 内容修改 | {} |\n| 仅左侧存在 | {} |\n| 仅右侧存在 | {} |\n| 完全一致 | {} |\n",
        summary.modified.len(),
        summary.left_only.len(),
        summary.right_only.len(),
        summary.identical.len(),
    );
    let append_list = |buf: &mut String, title: &str, list: &[String]| {
        if list.is_empty() {
            return;
        }
        buf.push_str(&format!("\n## {title}（{}）\n\n", list.len()));
        for p in list {
            buf.push_str(&format!("- `{p}`\n"));
        }
    };
    append_list(&mut md, "内容修改", &summary.modified);
    append_list(&mut md, &format!("仅左侧「{ln}」存在"), &summary.left_only);
    append_list(&mut md, &format!("仅右侧「{rn}」存在"), &summary.right_only);
    append_list(&mut md, "完全一致", &summary.identical);
    md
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

fn filter_entries(entries: &[DiffEntry], filter: &str, query: &str) -> Vec<Value> {
    let q = query.trim().to_ascii_lowercase();
    entries
        .iter()
        .filter(|e| filter == "all" || e.status == filter)
        .filter(|e| q.is_empty() || e.path.to_ascii_lowercase().contains(&q))
        .take(MAX_TABLE_ITEMS)
        .map(|e| {
            let size_text = match e.status.as_str() {
                "left_only" => format!("左 {}", format_bytes(e.left_size)),
                "right_only" => format!("右 {}", format_bytes(e.right_size)),
                "modified" => format!("{} → {}", format_bytes(e.left_size), format_bytes(e.right_size)),
                _ => format_bytes(e.left_size),
            };
            json!({
                "id": e.path,
                "status": e.status_label,
                "path": e.path,
                "size": size_text,
            })
        })
        .collect()
}

fn load_item_diff_preview(inv: &PluginInvocation, entry: &DiffEntry) -> (String, String, String) {
    let left_root = inv.files[0].effective_path().trim_end_matches('/');
    let right_root = inv.files[1].effective_path().trim_end_matches('/');
    let lp = format!("{left_root}/{}", entry.path);
    let rp = format!("{right_root}/{}", entry.path);

    match entry.status.as_str() {
        "identical" => (
            format!("完全一致 · SHA-256: {}", &entry.left_hash[..entry.left_hash.len().min(16)]),
            "success".into(),
            String::new(),
        ),
        "left_only" => {
            let preview = fs::read_to_string(&lp)
                .map(|txt| {
                    let (u, _) = build_unified_diff(&entry.path, "(缺失)", &txt, "", MAX_PREVIEW_LINES);
                    u
                })
                .unwrap_or_default();
            (
                format!("仅左侧存在 · {}", format_bytes(entry.left_size)),
                "warning".into(),
                preview,
            )
        }
        "right_only" => {
            let preview = fs::read_to_string(&rp)
                .map(|txt| {
                    let (u, _) = build_unified_diff("(缺失)", &entry.path, "", &txt, MAX_PREVIEW_LINES);
                    u
                })
                .unwrap_or_default();
            (
                format!("仅右侧存在 · {}", format_bytes(entry.right_size)),
                "accent".into(),
                preview,
            )
        }
        _ => match (fs::read_to_string(&lp), fs::read_to_string(&rp)) {
            (Ok(lt), Ok(rt)) => {
                let (u, count) = build_unified_diff(&entry.path, &entry.path, &lt, &rt, MAX_PREVIEW_LINES);
                (
                    format!("文本修改 · {count} 行差异"),
                    "danger".into(),
                    u,
                )
            }
            _ => (
                format!(
                    "二进制差异 · 左 {} ({}) / 右 {} ({})",
                    format_bytes(entry.left_size),
                    &entry.left_hash[..entry.left_hash.len().min(10)],
                    format_bytes(entry.right_size),
                    &entry.right_hash[..entry.right_hash.len().min(10)],
                ),
                "danger".into(),
                String::new(),
            ),
        },
    }
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    if inv.files.len() != 2 {
        return Err("请正好选中 2 个文件或 2 个文件夹进行对比。".into());
    }
    let left = &inv.files[0];
    let right = &inv.files[1];
    if left.is_directory != right.is_directory {
        return Err("请选择同类型对象：两个文件，或两个文件夹。".into());
    }

    if !left.is_directory {
        Ok(PluginPreparation::with_surface_v2(build_file_diff_surface(inv, left, right)?))
    } else {
        Ok(PluginPreparation::with_surface_v2(build_folder_diff_surface(inv, left, right)?))
    }
}

fn build_file_diff_surface(
    _inv: &PluginInvocation,
    left: &PluginFile,
    right: &PluginFile,
) -> Result<PluginSurfaceV2Schema, String> {
    let ln = left.display_name();
    let rn = right.display_name();
    let ls = host::fs_stat(left.effective_path())?;
    let rs = host::fs_stat(right.effective_path())?;
    let lh = host::hash_file("sha256", left.effective_path())?;
    let rh = host::hash_file("sha256", right.effective_path())?;
    let same = lh == rh;

    let (diff_text, diff_lines) = if !same {
        match (fs::read_to_string(left.effective_path()), fs::read_to_string(right.effective_path())) {
            (Ok(lt), Ok(rt)) => build_unified_diff(&ln, &rn, &lt, &rt, MAX_PREVIEW_LINES),
            _ => (String::new(), 0),
        }
    } else {
        (String::new(), 0)
    };

    let mut report = format!(
        "# 文件差异对比\n\n- 左侧：`{ln}`（{}，SHA-256: `{lh}`）\n- 右侧：`{rn}`（{}，SHA-256: `{rh}`）\n- 结论：**{}**\n",
        format_bytes(ls.size),
        format_bytes(rs.size),
        if same { "内容完全一致" } else { "内容存在差异" }
    );
    if diff_lines > 0 {
        report.push_str(&format!("\n## 行级差异预览（{diff_lines} 处）\n\n```diff\n{diff_text}\n```\n"));
    }

    let mut dm = BTreeMap::new();
    dm.insert("compareKind".into(), json!("file"));
    dm.insert("activeTab".into(), json!("diff"));
    dm.insert("diffMode".into(), json!("side"));
    dm.insert("diffText".into(), json!(diff_text));
    dm.insert("reportMd".into(), json!(report));
    dm.insert("isSame".into(), json!(same));
    dm.insert("isBusy".into(), json!(false));
    dm.insert(
        "statusText".into(),
        json!(if same {
            "SHA-256 完全一致 · D1/D2 切换视图".to_string()
        } else if diff_lines > 0 {
            format!("发现 {diff_lines} 行差异 · D1/D2 切换页签")
        } else {
            "二进制内容不同（SHA-256 不一致）".to_string()
        }),
    );

    let header = ui_v2::pane_header(vec![ui_v2::flex_row(
        10.0,
        vec![
            ui_v2::badge(
                if same { "完全一致" } else { "存在差异" },
                if same { "success" } else { "danger" },
            ),
            ui_v2::badge(&format!("左 {}", format_bytes(ls.size)), "neutral"),
            ui_v2::badge(&format!("右 {}", format_bytes(rs.size)), "neutral"),
            ui_v2::spacer(0.0, 0.0).grow(1.0),
            ui_v2::segmented(
                vec![
                    json!({ "value": "side", "label": "并排对比" }),
                    json!({ "value": "unified", "label": "统一视图" }),
                ],
                "diffMode",
            )
            .shrink(0.0),
        ],
    )])
    .padding("14,8");

    let hash_card = ui_v2::card(
        "12,10",
        vec![ui_v2::flex_col(
            4.0,
            vec![
                ui_v2::text_variant(&format!("左侧 SHA-256：{lh}"), "mono").selectable(true),
                ui_v2::text_variant(&format!("右侧 SHA-256：{rh}"), "mono").selectable(true),
            ],
        )],
    )
    .margin("14,10,14,0");

    let diff_tab = ui_v2::flex_col(
        8.0,
        vec![ui_v2::diff_viewer(
            "diffText",
            PluginUiV2Binding::equals("diffMode", json!("unified")),
            if same {
                "两个文件 SHA-256 完全一致，无差异内容"
            } else {
                "二进制文件无法展示文本行差异，请切换「对比报告」查看 SHA-256"
            },
        )
        .grow(1.0)],
    )
    .padding("12")
    .tab("diff", "差异视图")
    .tab_icon("compare");

    let report_tab = ui_v2::scroll(vec![ui_v2::markdown("reportMd").padding("14")])
        .tab("report", "对比报告")
        .tab_icon("document");

    let footer = ui_v2::pane_footer(vec![ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::button("复制报告", "secondary", "copy_report").shrink(0.0),
            ui_v2::spacer(0.0, 0.0).grow(1.0),
            ui_v2::button("导出 Markdown 报告", "primary", "export_report")
                .bind("label", PluginUiV2Binding::expr("isBusy ? '正在导出…' : '导出 Markdown 报告'"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在写出对比报告…")),
                    ],
                )
                .shrink(0.0),
        ],
    )])
    .padding("14,10");

    Ok(PluginSurfaceV2Schema::new("folder-diff-v2", "文件找不同")
        .subtitle(format!("{ln}  ↔  {rn}"))
        .icon("compare")
        .presentation("dialog")
        .size(1060, 720)
        .min_size(740, 500)
        .resizable(true)
        .show_title_bar_divider(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&["compareKind", "activeTab", "diffMode", "isBusy"])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("activeTab", json!("diff"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("activeTab", json!("report"))]),
        ])
        .root(ui_v2::grid(
            None,
            Some("Auto,Auto,*,Auto"),
            vec![
                header.row(0),
                hash_card.row(1),
                ui_v2::tabs("activeTab", vec![diff_tab, report_tab]).row(2).margin("12,8,12,0"),
                footer.row(3),
            ],
        )))
}

fn build_folder_diff_surface(
    inv: &PluginInvocation,
    left: &PluginFile,
    right: &PluginFile,
) -> Result<PluginSurfaceV2Schema, String> {
    let cache = build_folder_cache(left, right)?;
    save_cache(&inv.work_directory, &cache);

    let initial_filter = if cache.summary.modified.is_empty()
        && cache.summary.left_only.is_empty()
        && cache.summary.right_only.is_empty()
    {
        "all"
    } else if !cache.summary.modified.is_empty() {
        "modified"
    } else {
        "all"
    };

    let filtered = filter_entries(&cache.entries, initial_filter, "");
    let first_entry = cache
        .entries
        .iter()
        .find(|e| initial_filter == "all" || e.status == initial_filter)
        .or_else(|| cache.entries.first());

    let (sel_id, sel_meta, sel_tone, sel_diff) = match first_entry {
        Some(e) => {
            let (meta, tone, diff) = load_item_diff_preview(inv, e);
            (e.path.clone(), meta, tone, diff)
        }
        None => (String::new(), "目录为空".into(), "neutral".into(), String::new()),
    };

    let mut dm = BTreeMap::new();
    dm.insert("compareKind".into(), json!("folder"));
    dm.insert("filterMode".into(), json!(initial_filter));
    dm.insert("searchQuery".into(), json!(""));
    dm.insert("activeTab".into(), json!("diff"));
    dm.insert("diffMode".into(), json!("side"));
    dm.insert("items".into(), json!(filtered));
    dm.insert("selectedId".into(), json!(sel_id));
    dm.insert("selectedTitle".into(), json!(if sel_id.is_empty() { "未选择文件" } else { &sel_id }));
    dm.insert("selectedMeta".into(), json!(sel_meta));
    dm.insert("selectedTone".into(), json!(sel_tone));
    dm.insert("diffText".into(), json!(sel_diff));
    dm.insert("reportMd".into(), json!(cache.report_md));
    dm.insert("isBusy".into(), json!(false));
    dm.insert(
        "statusText".into(),
        json!(format!(
            "修改 {} · 仅左 {} · 仅右 {} · 一致 {}",
            cache.summary.modified.len(),
            cache.summary.left_only.len(),
            cache.summary.right_only.len(),
            cache.summary.identical.len()
        )),
    );

    let left_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,Auto,Auto,*"),
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                6.0,
                vec![
                    ui_v2::badge(&format!("改 {}", cache.summary.modified.len()), "danger"),
                    ui_v2::badge(&format!("左 {}", cache.summary.left_only.len()), "warning"),
                    ui_v2::badge(&format!("右 {}", cache.summary.right_only.len()), "accent"),
                    ui_v2::badge(&format!("同 {}", cache.summary.identical.len()), "success"),
                ],
            )])
            .row(0)
            .padding("10,8"),
            ui_v2::segmented_stretch(
                vec![
                    json!({ "value": "all", "label": "全部" }),
                    json!({ "value": "modified", "label": "修改" }),
                    json!({ "value": "left_only", "label": "仅左" }),
                    json!({ "value": "right_only", "label": "仅右" }),
                    json!({ "value": "identical", "label": "一致" }),
                ],
                "filterMode",
            )
            .row(1)
            .margin("10,8,10,0")
            .on("change", "filter_items"),
            ui_v2::search_input("按相对路径筛选…", "searchQuery")
                .row(2)
                .margin("10,8,10,8")
                .on("change", "filter_items"),
            ui_v2::table(
                "items",
                "selectedId",
                vec![
                    table_column("status", "状态", "58", true, "center"),
                    table_column("path", "相对路径", "*", true, "left"),
                    table_column("size", "大小", "96", false, "right"),
                ],
            )
            .id("diff_files_table")
            .row(3)
            .on("select", "select_item"),
        ],
    )]);

    let diff_tab = ui_v2::grid(
        None,
        Some("Auto,*"),
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("", "section")
                        .grow(1.0)
                        .bind("text", PluginUiV2Binding::path("selectedTitle")),
                    ui_v2::badge("", "neutral")
                        .bind("text", PluginUiV2Binding::path("selectedMeta"))
                        .bind("tone", PluginUiV2Binding::path("selectedTone")),
                    ui_v2::segmented(
                        vec![
                            json!({ "value": "side", "label": "并排" }),
                            json!({ "value": "unified", "label": "统一" }),
                        ],
                        "diffMode",
                    )
                    .shrink(0.0),
                ],
            )])
            .row(0)
            .padding("12,8"),
            ui_v2::diff_viewer(
                "diffText",
                PluginUiV2Binding::equals("diffMode", json!("unified")),
                "选择左侧「修改 / 仅左 / 仅右」中的文本文件以查看差异",
            )
            .row(1),
        ],
    )
    .tab("diff", "差异详情")
    .tab_icon("compare");

    let report_tab = ui_v2::scroll(vec![ui_v2::markdown("reportMd").padding("14")])
        .tab("report", "汇总报告")
        .tab_icon("document");

    let right_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::tabs("activeTab", vec![diff_tab, report_tab]).row(0),
            ui_v2::pane_footer(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::button("复制报告", "secondary", "copy_report").shrink(0.0),
                    ui_v2::button("重新扫描", "ghost", "rescan").shrink(0.0),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::button("导出 Markdown 报告", "primary", "export_report")
                        .bind("label", PluginUiV2Binding::expr("isBusy ? '正在导出…' : '导出 Markdown 报告'"))
                        .enabled(PluginUiV2Binding::path("isBusy").not())
                        .local_on(
                            "click",
                            vec![
                                PluginLocalAction::set("isBusy", json!(true)),
                                PluginLocalAction::set("statusText", json!("正在导出完整对比报告…")),
                            ],
                        )
                        .shrink(0.0),
                ],
            )])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    Ok(PluginSurfaceV2Schema::new("folder-diff-v2", "目录找不同")
        .subtitle(format!("{}  ↔  {}", cache.left_name, cache.right_name))
        .icon("compare")
        .presentation("dialog")
        .size(1120, 740)
        .min_size(800, 520)
        .resizable(true)
        .show_title_bar_divider(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&["compareKind", "filterMode", "searchQuery", "activeTab", "diffMode", "selectedId", "isBusy"])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("activeTab", json!("diff"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("activeTab", json!("report"))]),
        ])
        .root(ui_v2::workspace_split(&["384", "*"], &[300.0, 380.0], vec![left_pane, right_pane])))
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
    match req.action_id.as_str() {
        "filter_items" => {
            let cache = match load_cache(&inv.work_directory) {
                Some(c) => c,
                None if inv.files.len() == 2 && inv.files[0].is_directory => {
                    let c = build_folder_cache(&inv.files[0], &inv.files[1])?;
                    save_cache(&inv.work_directory, &c);
                    c
                }
                None => return Ok(PluginSurfaceV2Update::default()),
            };
            let filter = req.data_str("filterMode").unwrap_or("all");
            let query = req.data_str("searchQuery").unwrap_or("");
            let items = filter_entries(&cache.entries, filter, query);
            let total_matches = cache
                .entries
                .iter()
                .filter(|e| filter == "all" || e.status == filter)
                .filter(|e| query.trim().is_empty() || e.path.to_ascii_lowercase().contains(&query.trim().to_ascii_lowercase()))
                .count();
            let note = if total_matches > MAX_TABLE_ITEMS {
                format!("显示前 {MAX_TABLE_ITEMS} / {total_matches} 项（完整结果请导出报告）")
            } else {
                format!("筛选出 {total_matches} 项")
            };
            Ok(SurfaceV2Patch::new()
                .set("items", json!(items))
                .set("statusText", json!(note))
                .build())
        }
        "select_item" => {
            let item_id = req
                .payload_str("itemId")
                .or_else(|| req.data_str("selectedId"))
                .unwrap_or("")
                .to_string();
            let cache = load_cache(&inv.work_directory).ok_or("扫描缓存已失效，请点击重新扫描")?;
            let Some(entry) = cache.entries.iter().find(|e| e.path == item_id) else {
                return Ok(PluginSurfaceV2Update::default());
            };
            let (meta, tone, diff) = load_item_diff_preview(inv, entry);
            Ok(SurfaceV2Patch::new()
                .set("selectedId", json!(entry.path))
                .set("selectedTitle", json!(entry.path))
                .set("selectedMeta", json!(meta))
                .set("selectedTone", json!(tone))
                .set("diffText", json!(diff))
                .set("activeTab", json!("diff"))
                .build())
        }
        "rescan" => {
            if inv.files.len() == 2 && inv.files[0].is_directory {
                let cache = build_folder_cache(&inv.files[0], &inv.files[1])?;
                save_cache(&inv.work_directory, &cache);
                let filter = req.data_str("filterMode").unwrap_or("all");
                let query = req.data_str("searchQuery").unwrap_or("");
                let items = filter_entries(&cache.entries, filter, query);
                Ok(SurfaceV2Patch::new()
                    .set("items", json!(items))
                    .set("reportMd", json!(cache.report_md))
                    .set(
                        "statusText",
                        json!(format!(
                            "已重新扫描：修改 {} · 仅左 {} · 仅右 {} · 一致 {}",
                            cache.summary.modified.len(),
                            cache.summary.left_only.len(),
                            cache.summary.right_only.len(),
                            cache.summary.identical.len()
                        )),
                    )
                    .toast("已刷新目录哈希对比", "success")
                    .build())
            } else {
                Ok(PluginSurfaceV2Update::default())
            }
        }
        "copy_report" => {
            let report = if let Some(c) = load_cache(&inv.work_directory) {
                c.report_md
            } else {
                execute(inv)?.clipboard_text.unwrap_or_default()
            };
            let _ = host::clipboard_write_text(&report);
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(report))
                .set("statusText", json!("已复制 Markdown 对比报告到剪贴板"))
                .toast("报告已复制", "success")
                .build())
        }
        "export_report" => {
            let res = execute(inv)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("statusText", json!("已导出 Markdown 对比报告"))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn compare_two_files(left: &PluginFile, right: &PluginFile, work_dir: &str) -> Result<PluginResult, String> {
    let ln = left.display_name();
    let rn = right.display_name();
    let ls = host::fs_stat(left.effective_path())?;
    let rs = host::fs_stat(right.effective_path())?;
    let lh = host::hash_file("sha256", left.effective_path())?;
    let rh = host::hash_file("sha256", right.effective_path())?;
    let same = lh == rh;

    let mut report = format!(
        "# 文件差异对比\n\n- 左侧：`{ln}`（{} 字节，SHA-256: `{lh}`）\n- 右侧：`{rn}`（{} 字节，SHA-256: `{rh}`）\n- 结论：**{}**\n",
        ls.size,
        rs.size,
        if same { "内容完全一致" } else { "内容存在差异" }
    );

    let mut line_diff_note = String::new();
    if !same {
        if let (Ok(lt), Ok(rt)) = (fs::read_to_string(left.effective_path()), fs::read_to_string(right.effective_path())) {
            let (unified, count) = build_unified_diff(&ln, &rn, &lt, &rt, 200);
            line_diff_note = format!("文本行数：左 {} / 右 {}，差异行 {} 处", lt.lines().count(), rt.lines().count(), count);
            report.push_str(&format!("\n## 文本行差异（{count} 处）\n\n```diff\n{unified}\n```\n"));
        }
    }

    let mut items = vec![
        PluginResultItem { label: "对比结论".into(), value: if same { "完全一致（SHA-256 相同）".into() } else { "内容不同".into() }, copyable: true },
        PluginResultItem { label: format!("左侧：{ln}"), value: format!("{} 字节 | {}", ls.size, lh), copyable: true },
        PluginResultItem { label: format!("右侧：{rn}"), value: format!("{} 字节 | {}", rs.size, rh), copyable: true },
    ];
    if !line_diff_note.is_empty() {
        items.push(PluginResultItem { label: "行级统计".into(), value: line_diff_note, copyable: true });
    }

    let out_name = format!("{ln}_vs_{rn}_diff.md");
    let out_path = format!("{}/diff_report.md", work_dir.trim_end_matches('/'));
    fs::write(&out_path, &report).map_err(|e| e.to_string())?;

    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path,
            suggested_name: out_name,
            source_path: Some(left.path.clone()),
            subdirectory: None,
        }],
        clipboard_text: Some(report.clone()),
        notification: Some(if same { "两个文件内容完全一致".into() } else { "对比完成：两个文件内容存在差异".into() }),
        result_view: Some(PluginResultViewSchema {
            title: "文件找不同结果".into(),
            summary: Some("已生成 Markdown 对比报告并复制到剪贴板。".into()),
            items,
            copy_all_text: Some(report),
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    if inv.files.len() != 2 {
        return Err("请正好选中 2 个文件或 2 个文件夹进行对比。".into());
    }
    let left = &inv.files[0];
    let right = &inv.files[1];
    if left.is_directory != right.is_directory {
        return Err("请选择同类型对象：两个文件，或两个文件夹。".into());
    }
    if !left.is_directory {
        return compare_two_files(left, right, &inv.work_directory);
    }

    let cache = match load_cache(&inv.work_directory) {
        Some(c) => c,
        None => build_folder_cache(left, right)?,
    };
    let ln = &cache.left_name;
    let rn = &cache.right_name;
    let summary = &cache.summary;
    let md = cache.report_md.clone();

    let out_name = format!("{ln}_vs_{rn}_diff.md");
    let out_path = format!("{}/folder_diff_report.md", inv.work_directory.trim_end_matches('/'));
    fs::write(&out_path, &md).map_err(|e| e.to_string())?;

    let items = vec![
        PluginResultItem { label: "完全一致".into(), value: format!("{} 个文件", summary.identical.len()), copyable: false },
        PluginResultItem { label: "内容修改".into(), value: if summary.modified.is_empty() { "无".into() } else { summary.modified.join(", ") }, copyable: true },
        PluginResultItem { label: format!("仅 {ln} 存在"), value: if summary.left_only.is_empty() { "无".into() } else { summary.left_only.join(", ") }, copyable: true },
        PluginResultItem { label: format!("仅 {rn} 存在"), value: if summary.right_only.is_empty() { "无".into() } else { summary.right_only.join(", ") }, copyable: true },
        PluginResultItem { label: "完整报告".into(), value: out_name.clone(), copyable: true },
    ];

    let is_equal = summary.modified.is_empty() && summary.left_only.is_empty() && summary.right_only.is_empty();
    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path,
            suggested_name: out_name,
            source_path: Some(left.path.clone()),
            subdirectory: None,
        }],
        clipboard_text: Some(md.clone()),
        notification: Some(if is_equal {
            format!("两个目录完全一致（共 {} 个文件）", summary.identical.len())
        } else {
            format!("发现差异：修改 {} / 仅左 {} / 仅右 {}", summary.modified.len(), summary.left_only.len(), summary.right_only.len())
        }),
        result_view: Some(PluginResultViewSchema {
            title: format!("目录找不同：{ln} vs {rn}"),
            summary: Some("已生成完整 Markdown 对比报告并复制到剪贴板。".into()),
            items,
            copy_all_text: Some(md),
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_maps_classifies_all_four_buckets() {
        let mut a = BTreeMap::new();
        a.insert("same.txt".into(), "111".into());
        a.insert("mod.txt".into(), "aaa".into());
        a.insert("left.txt".into(), "lll".into());

        let mut b = BTreeMap::new();
        b.insert("same.txt".into(), "111".into());
        b.insert("mod.txt".into(), "bbb".into());
        b.insert("right.txt".into(), "rrr".into());

        let d = diff_maps(&a, &b);
        assert_eq!(d.identical, vec!["same.txt"]);
        assert_eq!(d.modified, vec!["mod.txt"]);
        assert_eq!(d.left_only, vec!["left.txt"]);
        assert_eq!(d.right_only, vec!["right.txt"]);
    }

    #[test]
    fn unified_diff_and_folder_surface_v2_validate_cleanly() {
        let (u, cnt) = build_unified_diff("a.txt", "b.txt", "line1\nold\nline3\n", "line1\nnew\nline3\n", 50);
        assert_eq!(cnt, 1);
        assert!(u.contains("-old"));
        assert!(u.contains("+new"));

        let tmp = std::env::temp_dir().join("mep_folder_diff_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "compare".into(),
            files: vec![
                PluginFile { path: "/in/0".into(), source: "local".into(), is_directory: true, virtual_path: Some("/in/0".into()), file_name: Some("dirA".into()) },
                PluginFile { path: "/in/1".into(), source: "local".into(), is_directory: true, virtual_path: Some("/in/1".into()), file_name: Some("dirB".into()) },
            ],
            work_directory: tmp.to_string_lossy().to_string(),
            parameters: None,
            culture: "zh-CN".into(),
        };

        mock_host::with_mock(
            |op, req| match op {
                "fs.list" => match req["path"].as_str().unwrap_or("") {
                    "/in/0" => Ok(json!({ "entries": [
                        { "name": "same.txt", "isDirectory": false, "size": 5 },
                        { "name": "mod.txt", "isDirectory": false, "size": 10 },
                        { "name": "only_a.txt", "isDirectory": false, "size": 3 }
                    ]})),
                    "/in/1" => Ok(json!({ "entries": [
                        { "name": "same.txt", "isDirectory": false, "size": 5 },
                        { "name": "mod.txt", "isDirectory": false, "size": 12 },
                        { "name": "only_b.txt", "isDirectory": false, "size": 4 }
                    ]})),
                    _ => Ok(json!({ "entries": [] })),
                },
                "hash.file" => match req["path"].as_str().unwrap_or("") {
                    "/in/0/same.txt" | "/in/1/same.txt" => Ok(json!({ "hex": "aaa" })),
                    "/in/0/mod.txt" => Ok(json!({ "hex": "bbb" })),
                    "/in/1/mod.txt" => Ok(json!({ "hex": "ccc" })),
                    "/in/0/only_a.txt" => Ok(json!({ "hex": "ddd" })),
                    "/in/1/only_b.txt" => Ok(json!({ "hex": "eee" })),
                    _ => Ok(json!({ "hex": "000" })),
                },
                "clipboard.writeText" => Ok(json!({ "ok": true })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
                let issues = validate_surface_v2(&s);
                assert!(issues.is_empty(), "issues: {issues:?}");

                let ev = PluginSurfaceV2EventRequest {
                    surface_version: 2,
                    invocation: inv.clone(),
                    surface_id: "folder-diff-v2".into(),
                    action_id: "filter_items".into(),
                    node_id: None,
                    event_type: None,
                    payload: None,
                    data_model: Some(BTreeMap::from([
                        ("filterMode".into(), json!("left_only")),
                        ("searchQuery".into(), json!("")),
                    ])),
                    form_values: None,
                };
                let upd = handle_surface_event(&ev).unwrap();
                let items = upd.patch_data.unwrap()["items"].as_array().unwrap().clone();
                assert_eq!(items.len(), 1);
                assert_eq!(items[0]["id"], "only_a.txt");

                let copy_ev = PluginSurfaceV2EventRequest { action_id: "copy_report".into(), ..ev };
                let copy_upd = handle_surface_event(&copy_ev).unwrap();
                assert_eq!(copy_upd.host_actions.unwrap()[0].action_type, "copy_text");
            },
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn file_diff_surface_v2_validates_cleanly() {
        let tmp = std::env::temp_dir().join("mep_file_diff_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let f1 = tmp.join("a.txt");
        let f2 = tmp.join("b.txt");
        fs::write(&f1, "hello\nworld\n").unwrap();
        fs::write(&f2, "hello\nmac explorer\n").unwrap();

        let inv = PluginInvocation {
            invocation_id: "2".into(),
            command_id: "compare".into(),
            files: vec![
                PluginFile { path: f1.to_string_lossy().into(), source: "local".into(), is_directory: false, virtual_path: Some(f1.to_string_lossy().into()), file_name: Some("a.txt".into()) },
                PluginFile { path: f2.to_string_lossy().into(), source: "local".into(), is_directory: false, virtual_path: Some(f2.to_string_lossy().into()), file_name: Some("b.txt".into()) },
            ],
            work_directory: tmp.to_string_lossy().to_string(),
            parameters: None,
            culture: "zh-CN".into(),
        };

        mock_host::with_mock(
            |op, req| match op {
                "fs.stat" => Ok(json!({ "exists": true, "isDirectory": false, "size": 12 })),
                "hash.file" => {
                    let p = req["path"].as_str().unwrap_or("");
                    Ok(json!({ "hex": if p.ends_with("a.txt") { "111" } else { "222" } }))
                }
                _ => Err(format!("unexpected {op}")),
            },
            || {
                let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
                let issues = validate_surface_v2(&s);
                assert!(issues.is_empty(), "issues: {issues:?}");
                assert_eq!(s.data_model.unwrap()["isSame"], json!(false));
            },
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
