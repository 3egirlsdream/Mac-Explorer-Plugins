//! Markdown checklist export/import and JSON backup/restore helpers.

use crate::date;
use crate::model::{Priority, Subtask, Task, TaskStatus, TodoState};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupBundle {
    format: String,
    schema_version: u32,
    lists: Vec<crate::model::ProjectList>,
    tasks: Vec<Task>,
}

/// Exports tasks as a clean Markdown checklist compatible with Obsidian, Notion, and GitHub.
pub fn export_markdown(state: &TodoState, tasks: &[&Task], heading: &str) -> String {
    let mut out = format!("# {heading}\n\n");
    if tasks.is_empty() {
        out.push_str("_（暂无待办事项）_\n");
        return out;
    }

    for t in tasks {
        let box_mark = if t.status.is_done() { "x" } else { " " };
        let mut line = format!("- [{box_mark}] {}", t.title);
        if t.starred {
            line.push_str(" ★");
        }
        if t.priority != Priority::P4 {
            line.push_str(&format!(" !{}", t.priority as u8));
        }
        let list_name = state.list_name(&t.list_id);
        if list_name != "收集箱" {
            line.push_str(&format!(" #{list_name}"));
        }
        if let Some(d) = t.primary_date() {
            line.push_str(&format!(" 📅 {d}"));
        }
        if let Some(tm) = t.due_time.as_deref().filter(|s| !s.is_empty()) {
            line.push_str(&format!(" {tm}"));
        }
        if !t.recurrence.is_empty() {
            line.push_str(&format!(" ↻ {}", date::recurrence_label(&t.recurrence)));
        }
        for tag in &t.tags {
            line.push_str(&format!(" @{tag}"));
        }
        out.push_str(&line);
        out.push('\n');

        for st in &t.subtasks {
            let sm = if st.done { "x" } else { " " };
            out.push_str(&format!("  - [{sm}] {}\n", st.title));
        }
        if !t.notes.trim().is_empty() {
            for nl in t.notes.lines() {
                out.push_str(&format!("  > {nl}\n"));
            }
        }
    }
    out
}

pub fn export_json(state: &TodoState) -> Result<String, String> {
    let bundle = BackupBundle {
        format: "macexplorer-todo-backup".into(),
        schema_version: crate::model::SCHEMA_VERSION,
        lists: state.lists.clone(),
        tasks: state.tasks.clone(),
    };
    serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string())
}

/// Imports either a JSON backup bundle or a Markdown checklist into `state`.
/// Returns human-readable summary of imported counts.
pub fn import_auto(
    state: &mut TodoState,
    raw: &str,
    default_list_id: &str,
    today_days: i64,
    now_unix: i64,
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请先粘贴 Markdown 清单或 JSON 备份内容".into());
    }
    if trimmed.starts_with('{') {
        let bundle: BackupBundle =
            serde_json::from_str(trimmed).map_err(|e| format!("JSON 解析失败：{e}"))?;
        if bundle.format != "macexplorer-todo-backup" {
            return Err("无法识别的备份格式（缺少 macexplorer-todo-backup 标识）".into());
        }
        state.push_undo("导入 JSON 备份");
        let list_count = bundle.lists.len();
        let task_count = bundle.tasks.len();
        state.lists = bundle.lists;
        state.tasks = bundle.tasks;
        state.prefs.selected_task_id = state.tasks.first().map(|t| t.id.clone()).unwrap_or_default();
        return Ok(format!("已还原 {list_count} 个清单、{task_count} 条待办"));
    }

    let imported = parse_markdown_tasks(state, trimmed, default_list_id, today_days, now_unix);
    if imported == 0 {
        return Err("未检测到 `- [ ] 任务` 或 `- [x] 任务` 清单行".into());
    }
    Ok(format!("已导入 {imported} 条待办"))
}

fn parse_markdown_tasks(
    state: &mut TodoState,
    raw: &str,
    default_list_id: &str,
    today_days: i64,
    now_unix: i64,
) -> usize {
    let mut created: Vec<Task> = Vec::new();
    let mut pending_undo_pushed = false;

    for line in raw.lines() {
        let indent = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        let body = line.trim();

        // Indented note line attached to last task
        if indent >= 2 {
            if let Some(note_line) = body.strip_prefix("> ") {
                if let Some(last) = created.last_mut() {
                    if !last.notes.is_empty() {
                        last.notes.push('\n');
                    }
                    last.notes.push_str(note_line);
                }
                continue;
            }
        }

        // Parse checkbox prefix (`- [ ]`, `* [x]`, `+ [X]`)
        let (done, rest) = if let Some(r) = body.strip_prefix("- [ ] ").or_else(|| body.strip_prefix("* [ ] ")).or_else(|| body.strip_prefix("+ [ ] ")) {
            (false, r)
        } else if let Some(r) = body
            .strip_prefix("- [x] ")
            .or_else(|| body.strip_prefix("- [X] "))
            .or_else(|| body.strip_prefix("* [x] "))
            .or_else(|| body.strip_prefix("* [X] "))
        {
            (true, r)
        } else {
            continue;
        };

        if !pending_undo_pushed {
            state.push_undo("导入 Markdown 清单");
            pending_undo_pushed = true;
        }

        if indent >= 2 {
            if let Some(last) = created.last_mut() {
                let sid = state.next_id("st");
                last.subtasks.push(Subtask {
                    id: sid,
                    title: rest.trim().to_string(),
                    done,
                });
                continue;
            }
        }

        // Strip emoji marker before running our lightweight NLP parser
        let cleaned = rest.replace("📅 ", " ").replace("↻ ", " ");
        let parsed = crate::nlp::parse_quick_add(&cleaned, today_days);
        let list_id = parsed
            .list_name
            .as_deref()
            .map(|name| state.ensure_list_by_name(name))
            .unwrap_or_else(|| default_list_id.to_string());
        let tid = state.next_id("t");
        let order = (state.tasks.len() + created.len()) as i32;
        created.push(Task {
            id: tid,
            title: parsed.title,
            notes: String::new(),
            list_id,
            status: if done { TaskStatus::Done } else { TaskStatus::Todo },
            priority: parsed.priority.unwrap_or(Priority::P4),
            starred: parsed.starred,
            scheduled_date: parsed.scheduled_date,
            due_date: None,
            due_time: parsed.due_time,
            recurrence: parsed.recurrence.unwrap_or_default(),
            estimate_minutes: parsed.estimate_minutes,
            tags: parsed.tags,
            subtasks: Vec::new(),
            attachments: Vec::new(),
            created_at: now_unix,
            completed_at: done.then_some(now_unix),
            order,
            is_sample: false,
        });
    }

    let count = created.len();
    for task in created.into_iter().rev() {
        state.tasks.insert(0, task);
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_round_trip_preserves_structure() {
        let today = date::days_from_civil(2026, 12, 25);
        let now = today * 86_400;
        let mut st = TodoState::default();
        st.seed_starter_data(8);
        let refs: Vec<&Task> = st.tasks.iter().take(2).collect();
        let md = export_markdown(&st, &refs, "测试清单");
        assert!(md.contains("- [ ] 整理 Q4 产品复盘演示稿"));
        assert!(md.contains("  - [x] 汇总核心指标与增长率"));
        assert!(md.contains("  > 重点提炼用户留存曲线"));

        let mut target = TodoState::default();
        target.initialized = true;
        let msg = import_auto(&mut target, &md, "inbox", today, now).unwrap();
        assert_eq!(msg, "已导入 2 条待办");
        assert_eq!(target.tasks.len(), 2);
        let first = target.tasks.iter().find(|t| t.title.contains("Q4")).unwrap();
        assert_eq!(first.priority, Priority::P1);
        assert!(first.starred);
        assert_eq!(first.subtasks.len(), 3);
        assert!(first.notes.contains("重点提炼"));
    }

    #[test]
    fn json_backup_round_trip_works() {
        let mut st = TodoState::default();
        st.seed_starter_data(8);
        let json = export_json(&st).unwrap();
        let mut dest = TodoState::default();
        dest.initialized = true;
        let msg = import_auto(&mut dest, &json, "inbox", 20000, 1).unwrap();
        assert!(msg.contains("3 个清单"));
        assert_eq!(dest.tasks.len(), st.tasks.len());
    }
}
