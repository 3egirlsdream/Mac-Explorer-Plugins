use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;

export_plugin!(handle);

const CACHE_FILE: &str = "ai_transcribe_cache.json";
const DEFAULT_NOTES_PROMPT: &str = "请根据以下 SRT 字幕内容，整理一份清晰的中文 Markdown 会议纪要（包含：主题、核心结论、行动项）。";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionCache {
    outputs: Vec<(usize, String, String)>, // (file_idx, path, suggested_name)
    last_srt: String,
    last_md: String,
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

fn cache_path(work_dir: &str) -> String {
    format!("{}/{}", work_dir.trim_end_matches('/'), CACHE_FILE)
}

fn load_cache(work_dir: &str) -> SessionCache {
    fs::read_to_string(cache_path(work_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_cache(work_dir: &str, c: &SessionCache) {
    if let Ok(raw) = serde_json::to_string(c) {
        let _ = fs::write(cache_path(work_dir), raw);
    }
}

pub fn is_video_ext(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "mp4" | "mov" | "m4v")
}

pub fn extract_srt_text(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if let Some(t) = v.get("text").and_then(|x| x.as_str()) {
            return format!("1\n00:00:00,000 --> 00:01:00,000\n{t}\n");
        }
    }
    body.to_string()
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let saved_base = host::setting_get("baseUrl")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://api.openai.com/v1".into());
    let video_count = inv.files.iter().filter(|f| is_video_ext(&f.display_name())).count();

    let mut dm = BTreeMap::new();
    dm.insert("activeTab".into(), json!("notes"));
    dm.insert("language".into(), json!("zh"));
    dm.insert("generateNotes".into(), json!(true));
    dm.insert("notesPrompt".into(), json!(DEFAULT_NOTES_PROMPT));
    dm.insert("overrideBaseUrl".into(), json!(saved_base));
    dm.insert("notesMarkdown".into(), json!("点击左侧「开始转写」后，将在此处呈现结构化 Markdown 会议纪要；切换「SRT 字幕」页签可查看原始时间轴字幕。"));
    dm.insert("srtText".into(), json!(""));
    dm.insert("progressPct".into(), json!(0.0));
    dm.insert("hasResults".into(), json!(false));
    dm.insert("isBusy".into(), json!(false));
    dm.insert(
        "statusText".into(),
        json!(if video_count > 0 {
            format!("已选 {} 个文件（含 {video_count} 个视频，将自动提取轻量 M4A 音频）", inv.files.len())
        } else {
            format!("已选 {} 个音频文件 · 就绪", inv.files.len())
        }),
    );

    let left_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::scroll(vec![ui_v2::flex_col(
                8.0,
                vec![
                    ui_v2::flex_row(
                        6.0,
                        vec![
                            ui_v2::badge(&format!("已选 {} 个文件", inv.files.len()), "accent"),
                            ui_v2::badge(
                                &if video_count > 0 { format!("{video_count} 个视频将自动抽音") } else { "纯音频直传".into() },
                                "neutral",
                            ),
                        ],
                    ),
                    ui_v2::text_variant("识别语言", "section"),
                    ui_v2::segmented_stretch(
                        vec![
                            json!({ "value": "zh", "label": "中文" }),
                            json!({ "value": "en", "label": "English" }),
                            json!({ "value": "auto", "label": "自动" }),
                        ],
                        "language",
                    ),
                    ui_v2::toggle("同步整理 Markdown 纪要", "generateNotes"),
                    ui_v2::text_variant("纪要风格预设", "section"),
                    ui_v2::wrap(
                        6.0,
                        vec![
                            ui_v2::local_button("会议纪要", "secondary", vec![PluginLocalAction::set("notesPrompt", json!(DEFAULT_NOTES_PROMPT))]),
                            ui_v2::local_button("学习笔记", "secondary", vec![PluginLocalAction::set("notesPrompt", json!("请提炼为结构化学习笔记：核心概念、关键例子、常见误区与复习清单。"))]),
                            ui_v2::local_button("播客大纲", "secondary", vec![PluginLocalAction::set("notesPrompt", json!("请生成播客 Show Notes：一句话简介、章节要点列表与金句摘录。"))]),
                            ui_v2::local_button("口播脚本", "secondary", vec![PluginLocalAction::set("notesPrompt", json!("请去口水词并润色为顺畅的短视频口播文稿。"))]),
                        ],
                    ),
                    ui_v2::multiline_input("自定义纪要整理指令…", 76.0, "notesPrompt"),
                    ui_v2::text_variant("接口 Base URL", "muted"),
                    ui_v2::text_input("https://api.openai.com/v1", "overrideBaseUrl"),
                    ui_v2::progress_bar(Some("progressPct"), false)
                        .visible(PluginUiV2Binding::gt("progressPct", 0.0)),
                ],
            )
            .padding("12")])
            .row(0),
            ui_v2::pane_footer(vec![ui_v2::button("开始转写", "primary", "run_transcribe")
                .bind("label", PluginUiV2Binding::expr("isBusy ? '正在转写与整理…' : '开始转写'"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("progressPct", json!(20.0)),
                        PluginLocalAction::set("statusText", json!("正在提取音频并调用 Whisper 转写…")),
                    ],
                )
                .align_h("stretch")])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let notes_tab = ui_v2::scroll(vec![ui_v2::markdown("notesMarkdown").padding("14")])
        .tab("notes", "会议纪要")
        .tab_icon("document");
    let srt_tab = ui_v2::code_block("srtText", "srt")
        .tab("srt", "SRT 字幕")
        .tab_icon("code");

    let right_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::tabs("activeTab", vec![notes_tab, srt_tab]).row(0),
            ui_v2::pane_footer(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::button("复制当前内容", "secondary", "copy_active")
                        .visible(PluginUiV2Binding::path("hasResults")),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::button("保存字幕与纪要文件", "primary", "save_outputs")
                        .visible(PluginUiV2Binding::path("hasResults")),
                ],
            )])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let schema = PluginSurfaceV2Schema::new("ai-transcribe-v2", "音视频转字幕与纪要")
        .subtitle(format!("已选 {} 个媒体文件 · Whisper SRT + LLM 纪要", inv.files.len()))
        .icon("audio")
        .presentation("dialog")
        .size(1080, 720)
        .min_size(800, 540)
        .resizable(true)
        .show_title_bar_divider(true)
        .header_actions(vec![PluginUiAction::secondary("open_settings", "接口配置")])
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&["activeTab", "language", "generateNotes", "notesPrompt", "overrideBaseUrl", "isBusy"])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("activeTab", json!("notes"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("activeTab", json!("srt"))]),
        ])
        .root(ui_v2::workspace_split(&["344", "*"], &[290.0, 380.0], vec![left_pane, right_pane]));

    Ok(PluginPreparation::with_surface_v2(schema))
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("progressPct", json!(0.0))
            .set("statusText", json!(format!("处理失败：{err}")))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    let inv = &req.invocation;
    match req.action_id.as_str() {
        "open_settings" => Ok(SurfaceV2Patch::new()
            .host_action(PluginHostAction::open_plugin_settings())
            .build()),
        "run_transcribe" => {
            let lang = req.data_str("language").unwrap_or("zh");
            let gen_notes = req.data_bool("generateNotes").unwrap_or(true);
            let notes_prompt = req.data_str("notesPrompt").unwrap_or(DEFAULT_NOTES_PROMPT);
            let override_base = req.data_str("overrideBaseUrl").unwrap_or("");
            let (outputs, srt, md) = run_transcribe(inv, lang, gen_notes, notes_prompt, override_base)?;

            let cache = SessionCache {
                outputs: outputs
                    .iter()
                    .enumerate()
                    .map(|(i, o)| (i, o.path.clone(), o.suggested_name.clone()))
                    .collect(),
                last_srt: srt.clone(),
                last_md: md.clone(),
            };
            save_cache(&inv.work_directory, &cache);
            let active_md = if md.is_empty() { "（本次仅生成 SRT 字幕，请切换「SRT 字幕」页签查看）".to_string() } else { md };
            let target_tab = if gen_notes { "notes" } else { "srt" };
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("progressPct", json!(100.0))
                .set("hasResults", json!(true))
                .set("srtText", json!(srt))
                .set("notesMarkdown", json!(active_md))
                .set("activeTab", json!(target_tab))
                .set("statusText", json!(format!("转写完成 · 生成 {} 个文件", outputs.len())))
                .toast("转写完成", "success")
                .build())
        }
        "copy_active" => {
            let cache = load_cache(&inv.work_directory);
            let active = req.data_str("activeTab").unwrap_or("notes");
            let text = if active == "srt" || cache.last_md.is_empty() {
                cache.last_srt
            } else {
                cache.last_md
            };
            let _ = host::clipboard_write_text(&text);
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(text))
                .toast("已复制到剪贴板", "success")
                .build())
        }
        "save_outputs" => {
            let cache = load_cache(&inv.work_directory);
            let outputs: Vec<PluginOutput> = cache
                .outputs
                .iter()
                .map(|(_, path, name)| PluginOutput {
                    path: path.clone(),
                    suggested_name: name.clone(),
                    source_path: inv.files.first().map(|f| f.path.clone()),
                    subdirectory: None,
                })
                .collect();
            let clip = if cache.last_md.is_empty() { cache.last_srt } else { cache.last_md };
            Ok(SurfaceV2Patch::new()
                .result(PluginResult {
                    outputs,
                    clipboard_text: Some(clip),
                    notification: Some("已保存字幕与纪要文件".into()),
                    ..Default::default()
                }, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let lang = inv.param_str("language").unwrap_or("zh");
    let gen_notes = inv.param_bool("generateNotes").unwrap_or(true);
    let override_base = inv.param_str("overrideBaseUrl").unwrap_or("");
    let (outputs, srt, md) = run_transcribe(inv, lang, gen_notes, DEFAULT_NOTES_PROMPT, override_base)?;
    let clip = if md.is_empty() { srt } else { md };
    Ok(PluginResult {
        outputs,
        clipboard_text: Some(clip.clone()),
        notification: Some("转写与纪要整理完成，内容已复制到剪贴板".into()),
        result_view: Some(PluginResultViewSchema {
            title: "音视频转写完成".into(),
            summary: Some("字幕与纪要已保存至源目录。".into()),
            copy_all_text: Some(clip),
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn run_transcribe(
    inv: &PluginInvocation,
    lang: &str,
    gen_notes: bool,
    notes_prompt: &str,
    override_base: &str,
) -> Result<(Vec<PluginOutput>, String, String), String> {
    let base_url = if !override_base.trim().is_empty() {
        override_base.trim().trim_end_matches('/').to_string()
    } else {
        host::setting_get("baseUrl")
            .ok()
            .flatten()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "https://api.openai.com/v1".into())
    };
    let whisper_model = host::setting_get("whisperModel").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "whisper-1".into());
    let chat_model = host::setting_get("chatModel").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "gpt-4o-mini".into());
    let api_key = host::secret_get("apiKey").ok().flatten().unwrap_or_default();

    let mut auth_headers = Map::new();
    if !api_key.trim().is_empty() {
        auth_headers.insert("Authorization".into(), json!(format!("Bearer {}", api_key.trim())));
    }

    let mut outputs = Vec::new();
    let mut last_srt = String::new();
    let mut last_md = String::new();

    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        let mut audio_path = file.effective_path().to_string();

        if is_video_ext(&name) {
            report_progress(&PluginProgress {
                message: format!("正在从视频提取轻量音频：{name}…"),
                percent: Some(20.0),
                show_in_task_panel: true,
                task_title: Some("音视频转字幕与纪要".into()),
            });
            let conv = host::media_convert_typed(&json!({
                "input": audio_path,
                "format": "M4a",
                "workSubdir": format!("audio_{idx}"),
                "options": { "audioBitrateKbps": 64 }
            }))?;
            if !conv.output_path.is_empty() {
                audio_path = conv.output_path;
            }
        }

        report_progress(&PluginProgress {
            message: format!("正在语音转写 {name}…"),
            percent: Some(55.0),
            show_in_task_panel: true,
            task_title: Some("音视频转字幕与纪要".into()),
        });

        let mut fields = Map::new();
        fields.insert("model".into(), json!(whisper_model));
        fields.insert("response_format".into(), json!("srt"));
        if lang != "auto" {
            fields.insert("language".into(), json!(lang));
        }

        let resp = host::http_upload_file(&json!({
            "url": format!("{base_url}/audio/transcriptions"),
            "path": audio_path,
            "fieldName": "file",
            "fields": Value::Object(fields),
            "headers": Value::Object(auth_headers.clone()),
            "timeoutSeconds": 240
        }))?;
        if !resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            let st = resp.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
            let bd = resp.get("body").and_then(|v| v.as_str()).unwrap_or("");
            return Err(format!("语音转写失败（HTTP {st}）：{}", &bd[..bd.len().min(200)]));
        }

        let srt = extract_srt_text(resp.get("body").and_then(|v| v.as_str()).unwrap_or(""));
        let srt_path = format!("{}/sub_{idx}.srt", inv.work_directory.trim_end_matches('/'));
        fs::write(&srt_path, &srt).map_err(|e| e.to_string())?;
        outputs.push(PluginOutput {
            path: srt_path,
            suggested_name: format!("{stem}.srt"),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
        last_srt = srt.clone();

        if gen_notes {
            report_progress(&PluginProgress {
                message: format!("正在整理会议纪要：{name}…"),
                percent: Some(85.0),
                show_in_task_panel: true,
                task_title: Some("音视频转字幕与纪要".into()),
            });
            let mut chat_headers = auth_headers.clone();
            chat_headers.insert("Content-Type".into(), json!("application/json"));
            let sys = if notes_prompt.trim().is_empty() { DEFAULT_NOTES_PROMPT } else { notes_prompt.trim() };
            let chat_resp = host::http_request(&json!({
                "url": format!("{base_url}/chat/completions"),
                "method": "POST",
                "headers": Value::Object(chat_headers),
                "body": {
                    "model": chat_model,
                    "messages": [
                        { "role": "system", "content": sys },
                        { "role": "user", "content": srt }
                    ]
                },
                "timeoutSeconds": 120
            }))?;
            if chat_resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                if let Ok(v) = serde_json::from_str::<Value>(chat_resp.get("body").and_then(|b| b.as_str()).unwrap_or("")) {
                    if let Some(notes) = v.pointer("/choices/0/message/content").and_then(|x| x.as_str()) {
                        let md = format!("# {name} — 会议纪要\n\n{notes}\n");
                        let md_path = format!("{}/notes_{idx}.md", inv.work_directory.trim_end_matches('/'));
                        fs::write(&md_path, &md).map_err(|e| e.to_string())?;
                        outputs.push(PluginOutput {
                            path: md_path,
                            suggested_name: format!("{stem}_notes.md"),
                            source_path: Some(file.path.clone()),
                            subdirectory: None,
                        });
                        last_md = md;
                    }
                }
            }
        }
    }

    Ok((outputs, last_srt, last_md))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_video_and_validates_surface_v2() {
        assert!(is_video_ext("demo.mp4"));
        assert!(!is_video_ext("voice.wav"));
        assert!(extract_srt_text(r#"{"text":"你好世界"}"#).contains("你好世界"));

        let tmp = std::env::temp_dir().join("mep_ai_transcribe_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "transcribe".into(),
            files: vec![PluginFile {
                path: "/in/0/meeting.mp4".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/meeting.mp4".into()),
                file_name: Some("meeting.mp4".into()),
            }],
            work_directory: tmp.to_string_lossy().into(),
            parameters: None,
            culture: "zh-CN".into(),
        };

        mock_host::with_mock(
            |op, _| match op {
                "storage.get" => Ok(json!({ "value": "" })),
                "secrets.get" => Ok(json!({ "value": "sk-test" })),
                "media.convert" => Ok(json!({ "outputPath": "/work/audio.m4a" })),
                "http.uploadFile" => Ok(json!({ "ok": true, "status": 200, "body": "1\n00:00:00,000 --> 00:00:05,000\n讨论发布计划\n" })),
                "http.request" => Ok(json!({ "ok": true, "status": 200, "body": "{\"choices\":[{\"message\":{\"content\":\"## 核心结论\\n按期发布\"}}]}" })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
                assert!(validate_surface_v2(&s).is_empty());

                let ev = PluginSurfaceV2EventRequest {
                    surface_version: 2,
                    invocation: inv.clone(),
                    surface_id: "ai-transcribe-v2".into(),
                    action_id: "run_transcribe".into(),
                    node_id: None,
                    event_type: None,
                    payload: None,
                    data_model: Some(BTreeMap::from([("generateNotes".into(), json!(true))])),
                    form_values: None,
                };
                let upd = handle_surface_event(&ev).unwrap();
                let pd = upd.patch_data.unwrap();
                assert_eq!(pd["hasResults"], json!(true));
                assert!(pd["notesMarkdown"].as_str().unwrap().contains("按期发布"));
            },
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
