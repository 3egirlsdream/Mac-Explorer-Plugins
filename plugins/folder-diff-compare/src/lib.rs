use macexplorer_plugin_sdk::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

export_plugin!(handle);

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let inv: PluginInvocation =
        serde_json::from_slice(req_bytes).map_err(|e| format!("无效调用请求：{e}"))?;
    match action {
        "prepare" => serde_json::to_vec(&PluginPreparation::default()).map_err(|e| e.to_string()),
        "execute" => serde_json::to_vec(&execute(&inv)?).map_err(|e| e.to_string()),
        _ => Err(format!("不支持的动作：{action}")),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DiffSummary {
    pub identical: Vec<String>,
    pub modified: Vec<String>,
    pub left_only: Vec<String>,
    pub right_only: Vec<String>,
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

fn scan_hashes(dir: &str, rel_prefix: &str, map: &mut BTreeMap<String, String>) -> Result<(), String> {
    let mut entries = host::fs_list(dir)?;
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for e in entries {
        if e.name == ".DS_Store" {
            continue;
        }
        let vp = format!("{}/{}", dir.trim_end_matches('/'), e.name);
        let rel = if rel_prefix.is_empty() { e.name } else { format!("{rel_prefix}/{}", e.name) };
        if e.is_directory {
            scan_hashes(&vp, &rel, map)?;
        } else {
            let hex = host::hash_file("sha256", &vp)?;
            map.insert(rel, hex);
        }
    }
    Ok(())
}

fn compare_two_files(left: &PluginFile, right: &PluginFile) -> Result<PluginResult, String> {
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
            let ll: Vec<&str> = lt.lines().collect();
            let rl: Vec<&str> = rt.lines().collect();
            let max_len = ll.len().max(rl.len());
            let mut diffs = Vec::new();
            for i in 0..max_len {
                let a = ll.get(i).copied();
                let b = rl.get(i).copied();
                if a != b {
                    diffs.push(format!("第 {} 行：\n  - 左：{}\n  + 右：{}", i + 1, a.unwrap_or("<无>"), b.unwrap_or("<无>")));
                }
            }
            line_diff_note = format!("文本行数：左 {} / 右 {}，差异行 {} 处", ll.len(), rl.len(), diffs.len());
            report.push_str(&format!("\n## 文本行差异（{} 处）\n\n```diff\n{}\n```\n", diffs.len(), diffs.iter().take(50).cloned().collect::<Vec<_>>().join("\n")));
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
    let out_path = "/work/diff_report.md";
    fs::write(out_path, &report).map_err(|e| e.to_string())?;

    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path.into(),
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
        return compare_two_files(left, right);
    }

    let ln = left.display_name();
    let rn = right.display_name();
    report_progress(&PluginProgress {
        message: format!("正在扫描左侧目录「{ln}」…"),
        percent: Some(25.0),
        show_in_task_panel: true,
        task_title: Some("目录差异对比".into()),
    });
    let mut left_map = BTreeMap::new();
    scan_hashes(left.effective_path(), "", &mut left_map)?;

    report_progress(&PluginProgress {
        message: format!("正在扫描右侧目录「{rn}」…"),
        percent: Some(65.0),
        show_in_task_panel: true,
        task_title: Some("目录差异对比".into()),
    });
    let mut right_map = BTreeMap::new();
    scan_hashes(right.effective_path(), "", &mut right_map)?;

    let summary = diff_maps(&left_map, &right_map);
    let mut md = format!(
        "# 目录找不同报告\n\n- 左侧目录：`{ln}`（{} 个文件）\n- 右侧目录：`{rn}`（{} 个文件）\n\n## 统计\n\n- ✅ 完全一致：{} 个\n- ✏️ 内容修改：{} 个\n- ⬅️ 仅左侧存在：{} 个\n- ➡️ 仅右侧存在：{} 个\n",
        left_map.len(),
        right_map.len(),
        summary.identical.len(),
        summary.modified.len(),
        summary.left_only.len(),
        summary.right_only.len(),
    );

    let append_list = |buf: &mut String, title: &str, list: &[String]| {
        if list.is_empty() { return; }
        buf.push_str(&format!("\n## {title}（{}）\n\n", list.len()));
        for p in list {
            buf.push_str(&format!("- `{p}`\n"));
        }
    };
    append_list(&mut md, "内容修改", &summary.modified);
    append_list(&mut md, &format!("仅左侧「{ln}」存在"), &summary.left_only);
    append_list(&mut md, &format!("仅右侧「{rn}」存在"), &summary.right_only);
    append_list(&mut md, "完全一致", &summary.identical);

    let out_name = format!("{ln}_vs_{rn}_diff.md");
    let out_path = "/work/folder_diff_report.md";
    fs::write(out_path, &md).map_err(|e| e.to_string())?;

    let mut items = vec![
        PluginResultItem { label: "完全一致".into(), value: format!("{} 个文件", summary.identical.len()), copyable: false },
        PluginResultItem { label: "内容修改".into(), value: if summary.modified.is_empty() { "无".into() } else { summary.modified.join(", ") }, copyable: true },
        PluginResultItem { label: format!("仅 {ln} 存在"), value: if summary.left_only.is_empty() { "无".into() } else { summary.left_only.join(", ") }, copyable: true },
        PluginResultItem { label: format!("仅 {rn} 存在"), value: if summary.right_only.is_empty() { "无".into() } else { summary.right_only.join(", ") }, copyable: true },
    ];
    items.push(PluginResultItem { label: "完整报告".into(), value: out_name.clone(), copyable: true });

    let is_equal = summary.modified.is_empty() && summary.left_only.is_empty() && summary.right_only.is_empty();
    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path.into(),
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
}
