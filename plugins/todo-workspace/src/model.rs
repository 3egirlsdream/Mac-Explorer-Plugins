//! Persistent versioned domain model, storage layer, undo stack, and analytics helpers.

use crate::date;
use macexplorer_plugin_sdk::host;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const STORAGE_KEY: &str = "todo_state_v1";
pub const REV_KEY: &str = "todo_rev_v1";
pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_UNDO_STEPS: usize = 20;
const SOFT_STORAGE_LIMIT_BYTES: usize = 3_800_000;

pub const LIST_COLORS: &[(&str, &str)] = &[
    ("#007AFF", "海蓝"),
    ("#5856D6", "靛紫"),
    ("#34C759", "翠绿"),
    ("#FF9F0A", "琥珀"),
    ("#FF3B30", "绯红"),
    ("#AF52DE", "薰衣草"),
    ("#00C7BE", "青碧"),
    ("#64748B", "岩灰"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    P1 = 1,
    P2 = 2,
    P3 = 3,
    #[default]
    P4 = 4,
}

impl Priority {
    pub fn as_str(self) -> &'static str {
        match self {
            Priority::P1 => "p1",
            Priority::P2 => "p2",
            Priority::P3 => "p3",
            Priority::P4 => "p4",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "p1" | "1" | "high" | "高" => Priority::P1,
            "p2" | "2" | "medium" | "中" => Priority::P2,
            "p3" | "3" | "low" | "低" => Priority::P3,
            _ => Priority::P4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Priority::P1 => "P1",
            Priority::P2 => "P2",
            Priority::P3 => "P3",
            Priority::P4 => "P4",
        }
    }

    pub fn hex(self) -> &'static str {
        match self {
            Priority::P1 => "#FF3B30",
            Priority::P2 => "#FF9F0A",
            Priority::P3 => "#007AFF",
            Priority::P4 => "#8E8E93",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Todo,
    InProgress,
    Waiting,
    Done,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Todo => "todo",
            TaskStatus::InProgress => "in_progress",
            TaskStatus::Waiting => "waiting",
            TaskStatus::Done => "done",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "in_progress" | "doing" => TaskStatus::InProgress,
            "waiting" | "blocked" => TaskStatus::Waiting,
            "done" | "completed" => TaskStatus::Done,
            _ => TaskStatus::Todo,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TaskStatus::Todo => "待办",
            TaskStatus::InProgress => "进行中",
            TaskStatus::Waiting => "等待中",
            TaskStatus::Done => "已完成",
        }
    }

    pub fn is_done(self) -> bool {
        self == TaskStatus::Done
    }

    pub fn next_stage(self) -> TaskStatus {
        match self {
            TaskStatus::Todo => TaskStatus::InProgress,
            TaskStatus::InProgress => TaskStatus::Done,
            TaskStatus::Waiting => TaskStatus::InProgress,
            TaskStatus::Done => TaskStatus::Todo,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subtask {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub path: String,
    pub name: String,
    #[serde(default)]
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectList {
    pub id: String,
    pub name: String,
    pub color: String,
    #[serde(default)]
    pub order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default = "default_inbox")]
    pub list_id: String,
    #[serde(default)]
    pub status: TaskStatus,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub scheduled_date: Option<String>,
    #[serde(default)]
    pub due_date: Option<String>,
    #[serde(default)]
    pub due_time: Option<String>,
    #[serde(default)]
    pub recurrence: String,
    #[serde(default)]
    pub estimate_minutes: Option<u32>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub subtasks: Vec<Subtask>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub completed_at: Option<i64>,
    #[serde(default)]
    pub order: i32,
    #[serde(default)]
    pub is_sample: bool,
}

fn default_inbox() -> String {
    "inbox".into()
}

impl Task {
    /// Effective date used for smart lists / overdue checks (`scheduled_date` preferred, falls back to `due_date`).
    pub fn primary_date(&self) -> Option<&str> {
        self.scheduled_date
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.due_date.as_deref().filter(|s| !s.is_empty()))
    }

    pub fn is_overdue(&self, today_days: i64) -> bool {
        if self.status.is_done() {
            return false;
        }
        let sched_overdue = self
            .scheduled_date
            .as_deref()
            .and_then(date::parse_date)
            .map(|d| d < today_days)
            .unwrap_or(false);
        let due_overdue = self
            .due_date
            .as_deref()
            .and_then(date::parse_date)
            .map(|d| d < today_days)
            .unwrap_or(false);
        sched_overdue || due_overdue
    }

    pub fn is_due_today(&self, today_days: i64) -> bool {
        if self.status.is_done() {
            return false;
        }
        self.scheduled_date
            .as_deref()
            .and_then(date::parse_date)
            .map(|d| d == today_days)
            .unwrap_or(false)
            || self
                .due_date
                .as_deref()
                .and_then(date::parse_date)
                .map(|d| d == today_days)
                .unwrap_or(false)
    }

    pub fn is_today_bucket(&self, today_days: i64) -> bool {
        !self.status.is_done() && (self.is_overdue(today_days) || self.is_due_today(today_days))
    }

    pub fn is_upcoming(&self, today_days: i64) -> bool {
        if self.status.is_done() {
            return false;
        }
        if let Some(d) = self.primary_date().and_then(date::parse_date) {
            d >= today_days
        } else {
            false
        }
    }

    pub fn is_anytime(&self) -> bool {
        !self.status.is_done() && self.primary_date().is_none()
    }

    pub fn completed_day(&self, offset_hours: i32) -> Option<i64> {
        self.completed_at
            .map(|ts| date::local_days_from_unix(ts, offset_hours))
    }

    pub fn subtask_progress(&self) -> (usize, usize) {
        let total = self.subtasks.len();
        let done = self.subtasks.iter().filter(|s| s.done).count();
        (done, total)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoSnapshot {
    pub label: String,
    pub tasks: Vec<Task>,
    pub lists: Vec<ProjectList>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPrefs {
    #[serde(default = "default_active_view")]
    pub active_view: String,
    #[serde(default = "default_layout_mode")]
    pub layout_mode: String,
    #[serde(default = "default_sort_mode")]
    pub sort_mode: String,
    #[serde(default)]
    pub show_completed: bool,
    #[serde(default = "default_true")]
    pub completed_expanded: bool,
    #[serde(default)]
    pub filter_tag: String,
    #[serde(default)]
    pub filter_priority: String,
    #[serde(default)]
    pub selected_task_id: String,
    #[serde(default)]
    pub sample_banner_dismissed: bool,
}

fn default_active_view() -> String {
    "today".into()
}
fn default_layout_mode() -> String {
    "list".into()
}
fn default_sort_mode() -> String {
    "smart".into()
}
fn default_true() -> bool {
    true
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            active_view: default_active_view(),
            layout_mode: default_layout_mode(),
            sort_mode: default_sort_mode(),
            show_completed: false,
            completed_expanded: false,
            filter_tag: String::new(),
            filter_priority: String::new(),
            selected_task_id: String::new(),
            sample_banner_dismissed: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettings {
    pub utc_offset_hours: i32,
    pub daily_goal: u32,
    pub badge_scope: String,
}

impl PluginSettings {
    pub fn load(culture: Option<&str>) -> Self {
        let default_tz = match culture {
            Some(c) if c.to_ascii_lowercase().starts_with("zh") => 8,
            None => 8,
            _ => 0,
        };
        let tz = read_setting_i64("utcOffsetHours")
            .map(|v| v.clamp(-12, 14) as i32)
            .unwrap_or(default_tz);
        let daily_goal = read_setting_i64("dailyGoal")
            .map(|v| v.clamp(1, 50) as u32)
            .unwrap_or(5);
        let badge_scope = host::setting_get("badgeScope")
            .ok()
            .flatten()
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "today_and_overdue".into());
        Self {
            utc_offset_hours: tz,
            daily_goal,
            badge_scope,
        }
    }
}

fn read_setting_i64(key: &str) -> Option<i64> {
    let raw = host::setting_get(key).ok().flatten()?;
    let trimmed = raw.trim().trim_matches('"');
    trimmed
        .parse::<i64>()
        .ok()
        .or_else(|| trimmed.parse::<f64>().ok().map(|f| f.round() as i64))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoState {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub initialized: bool,
    #[serde(default = "default_seq")]
    pub next_seq: u64,
    #[serde(default)]
    pub lists: Vec<ProjectList>,
    #[serde(default)]
    pub tasks: Vec<Task>,
    #[serde(default)]
    pub undo_stack: Vec<UndoSnapshot>,
    #[serde(default)]
    pub prefs: UiPrefs,
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}
fn default_seq() -> u64 {
    100
}

/// Reads the lightweight monotonic revision counter written on every `TodoState::save()`.
pub fn current_rev() -> u64 {
    host::storage_get(REV_KEY)
        .ok()
        .flatten()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

fn bump_rev() -> u64 {
    let next = current_rev().wrapping_add(1);
    let _ = host::storage_set(REV_KEY, &next.to_string());
    next
}

impl Default for TodoState {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            initialized: false,
            next_seq: 100,
            lists: Vec::new(),
            tasks: Vec::new(),
            undo_stack: Vec::new(),
            prefs: UiPrefs::default(),
        }
    }
}

impl TodoState {
    pub fn next_id(&mut self, prefix: &str) -> String {
        self.next_seq += 1;
        format!("{prefix}-{}", self.next_seq)
    }

    pub fn load_or_seed(offset_hours: i32) -> (Self, Option<String>) {
        let mut warning = None;
        let mut state = match host::storage_get(STORAGE_KEY) {
            Ok(Some(raw)) if !raw.trim().is_empty() => match serde_json::from_str::<TodoState>(&raw) {
                Ok(s) => s,
                Err(_) => {
                    warning = Some("检测到旧数据格式异常，已安全加载默认工作区".into());
                    TodoState::default()
                }
            },
            _ => TodoState::default(),
        };

        if !state.initialized {
            state.seed_starter_data(offset_hours);
            let _ = state.save();
        }
        state.migrate();
        (state, warning)
    }

    fn migrate(&mut self) {
        self.schema_version = SCHEMA_VERSION;
        for t in &mut self.tasks {
            if t.list_id.trim().is_empty() {
                t.list_id = "inbox".into();
            }
            if t.list_id != "inbox" && !self.lists.iter().any(|l| l.id == t.list_id) {
                t.list_id = "inbox".into();
            }
            t.recurrence = date::normalize_recurrence(&t.recurrence);
        }
    }

    pub fn seed_starter_data(&mut self, offset_hours: i32) {
        let now = date::now_unix_secs();
        let today = date::local_days_from_unix(now, offset_hours);
        self.initialized = true;
        self.lists = vec![
            ProjectList {
                id: "work".into(),
                name: "工作".into(),
                color: "#007AFF".into(),
                order: 0,
            },
            ProjectList {
                id: "personal".into(),
                name: "个人".into(),
                color: "#34C759".into(),
                order: 1,
            },
            ProjectList {
                id: "learning".into(),
                name: "学习".into(),
                color: "#AF52DE".into(),
                order: 2,
            },
        ];

        self.tasks = vec![
            Task {
                id: "sample-1".into(),
                title: "整理 Q4 产品复盘演示稿".into(),
                notes: "重点提炼用户留存曲线与插件生态亮点，导出 PDF 备份。".into(),
                list_id: "work".into(),
                status: TaskStatus::InProgress,
                priority: Priority::P1,
                starred: true,
                scheduled_date: Some(date::format_date(today - 1)),
                due_date: Some(date::format_date(today)),
                due_time: Some("18:00".into()),
                recurrence: String::new(),
                estimate_minutes: Some(45),
                tags: vec!["复盘".into(), "重点".into()],
                subtasks: vec![
                    Subtask { id: "st-1".into(), title: "汇总核心指标与增长率".into(), done: true },
                    Subtask { id: "st-2".into(), title: "补充代表性用户反馈截图".into(), done: true },
                    Subtask { id: "st-3".into(), title: "校对演讲备注并导出 PDF".into(), done: false },
                ],
                attachments: Vec::new(),
                created_at: now - 86_400 * 2,
                completed_at: None,
                order: 1,
                is_sample: true,
            },
            Task {
                id: "sample-2".into(),
                title: "体验侧边栏待办的速记语法与四视图".into(),
                notes: "试试在顶部输入框输入：明天 14:30 买咖啡 !2 #个人 @生活 ~15m *".into(),
                list_id: "work".into(),
                status: TaskStatus::Todo,
                priority: Priority::P2,
                starred: true,
                scheduled_date: Some(date::format_date(today)),
                due_date: None,
                due_time: Some("14:30".into()),
                recurrence: String::new(),
                estimate_minutes: Some(25),
                tags: vec!["上手".into()],
                subtasks: vec![
                    Subtask { id: "st-4".into(), title: "用回车键添加一条自然语言待办".into(), done: false },
                    Subtask { id: "st-5".into(), title: "切换到「看板」与「统计」视图".into(), done: false },
                ],
                attachments: Vec::new(),
                created_at: now - 3_600,
                completed_at: None,
                order: 2,
                is_sample: true,
            },
            Task {
                id: "sample-3".into(),
                title: "每日 20 分钟深度阅读".into(),
                notes: "完成后会自动生成明天的重复任务。".into(),
                list_id: "learning".into(),
                status: TaskStatus::Todo,
                priority: Priority::P3,
                starred: false,
                scheduled_date: Some(date::format_date(today)),
                due_date: None,
                due_time: Some("21:00".into()),
                recurrence: "daily".into(),
                estimate_minutes: Some(20),
                tags: vec!["习惯".into()],
                subtasks: Vec::new(),
                attachments: Vec::new(),
                created_at: now - 86_400,
                completed_at: None,
                order: 3,
                is_sample: true,
            },
            Task {
                id: "sample-4".into(),
                title: "预约年度体检与牙科洗牙".into(),
                notes: "优先选择周五上午时段。".into(),
                list_id: "personal".into(),
                status: TaskStatus::Waiting,
                priority: Priority::P2,
                starred: false,
                scheduled_date: Some(date::format_date(today + 2)),
                due_date: None,
                due_time: None,
                recurrence: String::new(),
                estimate_minutes: Some(15),
                tags: vec!["健康".into()],
                subtasks: Vec::new(),
                attachments: Vec::new(),
                created_at: now - 86_400,
                completed_at: None,
                order: 4,
                is_sample: true,
            },
            Task {
                id: "sample-5".into(),
                title: "整理常用项目文件夹并拖入待办".into(),
                notes: "在右侧检查器拖入文件夹后，可一键在主窗口打开或进入终端。".into(),
                list_id: "inbox".into(),
                status: TaskStatus::Todo,
                priority: Priority::P4,
                starred: false,
                scheduled_date: None,
                due_date: None,
                due_time: None,
                recurrence: String::new(),
                estimate_minutes: None,
                tags: vec!["技巧".into()],
                subtasks: Vec::new(),
                attachments: Vec::new(),
                created_at: now - 1_800,
                completed_at: None,
                order: 5,
                is_sample: true,
            },
            Task {
                id: "sample-6".into(),
                title: "安装 Mac Explorer 待办清单插件".into(),
                notes: "已完成初始化，统计仪表盘已记录。".into(),
                list_id: "personal".into(),
                status: TaskStatus::Done,
                priority: Priority::P3,
                starred: false,
                scheduled_date: Some(date::format_date(today)),
                due_date: None,
                due_time: None,
                recurrence: String::new(),
                estimate_minutes: Some(5),
                tags: vec!["上手".into()],
                subtasks: Vec::new(),
                attachments: Vec::new(),
                created_at: now - 7_200,
                completed_at: Some(now - 600),
                order: 6,
                is_sample: true,
            },
        ];

        self.prefs.active_view = "today".into();
        self.prefs.selected_task_id = "sample-1".into();
    }

    pub fn save(&mut self) -> Result<(), String> {
        // Trim undo history if serialized payload approaches storage limit
        let mut raw = serde_json::to_string(self).map_err(|e| e.to_string())?;
        while raw.len() > SOFT_STORAGE_LIMIT_BYTES && !self.undo_stack.is_empty() {
            self.undo_stack.remove(0);
            raw = serde_json::to_string(self).map_err(|e| e.to_string())?;
        }
        host::storage_set(STORAGE_KEY, &raw)?;
        let _ = bump_rev();
        Ok(())
    }

    pub fn push_undo(&mut self, label: impl Into<String>) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(UndoSnapshot {
            label: label.into(),
            tasks: self.tasks.clone(),
            lists: self.lists.clone(),
        });
    }

    pub fn pop_undo(&mut self) -> Option<String> {
        let snap = self.undo_stack.pop()?;
        self.tasks = snap.tasks;
        self.lists = snap.lists;
        if !self.prefs.selected_task_id.is_empty()
            && !self.tasks.iter().any(|t| t.id == self.prefs.selected_task_id)
        {
            self.prefs.selected_task_id.clear();
        }
        Some(snap.label)
    }

    pub fn has_samples(&self) -> bool {
        self.tasks.iter().any(|t| t.is_sample)
    }

    pub fn clear_samples(&mut self) -> usize {
        self.push_undo("清空示例待办");
        let before = self.tasks.len();
        self.tasks.retain(|t| !t.is_sample);
        let sample_ids: BTreeSet<String> = self.tasks.iter().map(|t| t.id.clone()).collect();
        if !self.prefs.selected_task_id.is_empty()
            && !sample_ids.contains(&self.prefs.selected_task_id)
        {
            self.prefs.selected_task_id.clear();
        }
        self.prefs.sample_banner_dismissed = true;
        before - self.tasks.len()
    }

    pub fn ensure_list_by_name(&mut self, name: &str) -> String {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed == "收集箱" || trimmed.eq_ignore_ascii_case("inbox") {
            return "inbox".into();
        }
        if let Some(existing) = self
            .lists
            .iter()
            .find(|l| l.name.eq_ignore_ascii_case(trimmed))
        {
            return existing.id.clone();
        }
        let color = LIST_COLORS[self.lists.len() % LIST_COLORS.len()].0.to_string();
        let id = self.next_id("list");
        let order = self.lists.len() as i32;
        self.lists.push(ProjectList {
            id: id.clone(),
            name: trimmed.to_string(),
            color,
            order,
        });
        id
    }

    pub fn list_name(&self, list_id: &str) -> &str {
        if list_id == "inbox" || list_id.is_empty() {
            return "收集箱";
        }
        self.lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| l.name.as_str())
            .unwrap_or("收集箱")
    }

    pub fn list_color(&self, list_id: &str) -> &str {
        if list_id == "inbox" || list_id.is_empty() {
            return "#8E8E93";
        }
        self.lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| l.color.as_str())
            .unwrap_or("#8E8E93")
    }

    /// Toggles task completion. When completing a recurring task, automatically spawns the next occurrence!
    pub fn toggle_task_done(
        &mut self,
        task_id: &str,
        today_days: i64,
        now_unix: i64,
    ) -> Option<(bool, Option<String>)> {
        let idx = self.tasks.iter().position(|t| t.id == task_id)?;
        let was_done = self.tasks[idx].status.is_done();
        let title = self.tasks[idx].title.clone();
        self.push_undo(if was_done {
            format!("恢复「{title}」")
        } else {
            format!("完成「{title}」")
        });

        if was_done {
            self.tasks[idx].status = TaskStatus::Todo;
            self.tasks[idx].completed_at = None;
            return Some((false, None));
        }

        self.tasks[idx].status = TaskStatus::Done;
        self.tasks[idx].completed_at = Some(now_unix);
        self.tasks[idx].is_sample = false;

        // Spawn next occurrence if recurring
        let rule = self.tasks[idx].recurrence.clone();
        let mut spawned_date = None;
        if !rule.is_empty() {
            let base = self.tasks[idx]
                .primary_date()
                .and_then(date::parse_date)
                .unwrap_or(today_days);
            if let Some(next_day) = date::next_occurrence(base, today_days, &rule) {
                let next_date_str = date::format_date(next_day);
                let mut next = self.tasks[idx].clone();
                next.id = self.next_id("t");
                next.status = TaskStatus::Todo;
                next.completed_at = None;
                next.created_at = now_unix;
                next.scheduled_date = Some(next_date_str.clone());
                if next.due_date.is_some() {
                    // Preserve lead time between scheduled_date and due_date
                    let lead = match (
                        self.tasks[idx].scheduled_date.as_deref().and_then(date::parse_date),
                        self.tasks[idx].due_date.as_deref().and_then(date::parse_date),
                    ) {
                        (Some(s), Some(d)) => (d - s).max(0),
                        _ => 0,
                    };
                    next.due_date = Some(date::format_date(next_day + lead));
                }
                for st in &mut next.subtasks {
                    st.done = false;
                }
                self.tasks.insert(0, next);
                spawned_date = Some(next_date_str);
            }
        }
        Some((true, spawned_date))
    }

    pub fn all_tags(&self) -> Vec<(String, usize)> {
        let mut map = std::collections::BTreeMap::<String, usize>::new();
        for t in &self.tasks {
            if t.status.is_done() {
                continue;
            }
            for tag in &t.tags {
                let clean = tag.trim();
                if !clean.is_empty() {
                    *map.entry(clean.to_string()).or_insert(0) += 1;
                }
            }
        }
        let mut items: Vec<(String, usize)> = map.into_iter().collect();
        items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        items
    }

    pub fn compute_badge(&self, settings: &PluginSettings, today_days: i64) -> (i32, Option<String>) {
        let overdue = self.tasks.iter().filter(|t| t.is_overdue(today_days)).count();
        let today_only = self
            .tasks
            .iter()
            .filter(|t| t.is_due_today(today_days) && !t.is_overdue(today_days))
            .count();
        let today_bucket = self.tasks.iter().filter(|t| t.is_today_bucket(today_days)).count();
        let all_active = self.tasks.iter().filter(|t| !t.status.is_done()).count();

        let count = match settings.badge_scope.as_str() {
            "overdue_only" => overdue,
            "all_active" => all_active,
            _ => today_bucket,
        } as i32;

        let tip = if count == 0 {
            Some("全部待办已完成".into())
        } else if overdue > 0 && today_only > 0 {
            Some(format!("今日 {today_only} 项 · 逾期 {overdue} 项"))
        } else if overdue > 0 {
            Some(format!("已逾期 {overdue} 项"))
        } else if settings.badge_scope == "all_active" {
            Some(format!("未完成 {all_active} 项"))
        } else {
            Some(format!("今日待办 {today_only} 项"))
        };
        (count, tip)
    }

    pub fn completed_count_on(&self, day: i64, offset_hours: i32) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.status.is_done() && t.completed_day(offset_hours) == Some(day))
            .count()
    }

    pub fn current_streak(&self, today_days: i64, offset_hours: i32) -> usize {
        let mut streak = 0;
        let mut cursor = today_days;
        if self.completed_count_on(cursor, offset_hours) == 0 {
            cursor -= 1;
        }
        while streak < 365 && self.completed_count_on(cursor, offset_hours) > 0 {
            streak += 1;
            cursor -= 1;
        }
        streak
    }

    /// Returns tasks matching the active smart view or list ID.
    pub fn view_matches(task: &Task, view: &str, today_days: i64) -> bool {
        match view {
            "inbox" => !task.status.is_done() && task.list_id == "inbox",
            "today" => task.is_today_bucket(today_days),
            "upcoming" => task.is_upcoming(today_days),
            "starred" => !task.status.is_done() && task.starred,
            "anytime" => task.is_anytime(),
            "done" => task.status.is_done(),
            "all" => !task.status.is_done(),
            "insights" => true,
            list_key if list_key.starts_with("list:") => {
                let lid = &list_key[5..];
                task.list_id == lid
            }
            _ => task.is_today_bucket(today_days),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recurring_completion_spawns_next_and_undo_restores() {
        let today = date::days_from_civil(2026, 12, 25);
        let now = today * 86_400 + 3600 * 9;
        let mut st = TodoState::default();
        st.seed_starter_data(8);
        let count_before = st.tasks.len();

        let (done, spawned) = st.toggle_task_done("sample-3", today, now).unwrap();
        assert!(done);
        assert_eq!(spawned.as_deref(), Some("2026-12-26"));
        assert_eq!(st.tasks.len(), count_before + 1);

        let undone = st.pop_undo();
        assert!(undone.is_some());
        assert_eq!(st.tasks.len(), count_before);
        assert!(!st.tasks.iter().find(|t| t.id == "sample-3").unwrap().status.is_done());
    }

    #[test]
    fn badge_scopes_and_streak_work() {
        let today = date::days_from_civil(2026, 12, 25);
        date::set_test_now_unix(Some(today * 86_400 + 3600 * 2)); // 10:00 CST
        let mut st = TodoState::default();
        st.seed_starter_data(8);
        let mut settings = PluginSettings {
            utc_offset_hours: 8,
            daily_goal: 5,
            badge_scope: "today_and_overdue".into(),
        };
        assert_eq!(st.compute_badge(&settings, today).0, 3); // sample-1, 2, 3
        settings.badge_scope = "overdue_only".into();
        assert_eq!(st.compute_badge(&settings, today).0, 1); // sample-1
        settings.badge_scope = "all_active".into();
        assert_eq!(st.compute_badge(&settings, today).0, 5);
        assert_eq!(st.current_streak(today, 8), 1); // sample-6 done today
        date::set_test_now_unix(None);
    }
}
