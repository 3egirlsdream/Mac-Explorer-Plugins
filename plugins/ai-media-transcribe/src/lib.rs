use macexplorer_plugin_sdk::*;
use serde_json::{json, Map, Value};
use std::fs;

export_plugin!(handle);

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
    let saved_base = host::setting_get("baseUrl")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://api.openai.com/v1".into());
    Ok(PluginPreparation {
        form: Some(PluginFormSchema {
            title: "音视频转字幕与会议纪要".into(),
            subtitle: Some(format!("已选中 {} 个媒体文件，视频会自动提取轻量音频后转写。", inv.files.len())),
            submit_label: Some("开始转写".into()),
            fields: vec![
                PluginFormField {
                    id: "language".into(),
                    field_type: "segmented".into(),
                    label: "识别语言".into(),
                    default: Some(json!("zh")),
                    options: Some(vec![
                        PluginSelectOption { value: "zh".into(), label: "中文".into(), description: None },
                        PluginSelectOption { value: "en".into(), label: "English".into(), description: None },
                        PluginSelectOption { value: "auto".into(), label: "自动".into(), description: None },
                    ]),
                    ..Default::default()
                },
                PluginFormField { id: "generateNotes".into(), field_type: "toggle".into(), label: "同步调用大模型整理 Markdown 会议纪要".into(), default: Some(json!(true)), ..Default::default() },
                PluginFormField { id: "overrideBaseUrl".into(), field_type: "text".into(), label: "临时覆盖 Base URL（可选）".into(), default: Some(json!(saved_base)), ..Default::default() },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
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

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let lang = inv.param_str("language").unwrap_or("zh");
    let gen_notes = inv.param_bool("generateNotes").unwrap_or(true);
    let base_url = inv
        .param_str("overrideBaseUrl")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .or_else(|| host::setting_get("baseUrl").ok().flatten().map(|s| s.trim().trim_end_matches('/').to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://api.openai.com/v1".into());
    let whisper_model = host::setting_get("whisperModel").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "whisper-1".into());
    let chat_model = host::setting_get("chatModel").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "gpt-4o-mini".into());
    let api_key = host::secret_get("apiKey").ok().flatten().unwrap_or_default();

    let mut auth_headers = Map::new();
    if !api_key.trim().is_empty() {
        auth_headers.insert("Authorization".into(), json!(format!("Bearer {}", api_key.trim())));
    }

    let mut outputs = Vec::new();
    let mut items = Vec::new();
    let mut clipboard_out = String::new();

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
            let conv = host::media_convert(&json!({
                "input": audio_path,
                "format": "M4a",
                "workSubdir": format!("audio_{idx}"),
                "options": { "audioBitrateKbps": 64 }
            }))?;
            if let Some(p) = conv.get("outputPath").and_then(|v| v.as_str()) {
                audio_path = p.to_string();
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
        let srt_path = format!("/work/sub_{idx}.srt");
        fs::write(&srt_path, &srt).map_err(|e| e.to_string())?;
        let srt_name = format!("{stem}.srt");
        outputs.push(PluginOutput {
            path: srt_path,
            suggested_name: srt_name.clone(),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
        items.push(PluginResultItem { label: "字幕文件".into(), value: srt_name, copyable: true });
        clipboard_out = srt.clone();

        if gen_notes {
            report_progress(&PluginProgress {
                message: format!("正在整理会议纪要：{name}…"),
                percent: Some(85.0),
                show_in_task_panel: true,
                task_title: Some("音视频转字幕与纪要".into()),
            });
            let mut chat_headers = auth_headers.clone();
            chat_headers.insert("Content-Type".into(), json!("application/json"));
            let chat_resp = host::http_request(&json!({
                "url": format!("{base_url}/chat/completions"),
                "method": "POST",
                "headers": Value::Object(chat_headers),
                "body": {
                    "model": chat_model,
                    "messages": [
                        { "role": "system", "content": "请根据以下 SRT 字幕内容，整理一份清晰的中文 Markdown 会议纪要（包含：主题、核心结论、行动项）。" },
                        { "role": "user", "content": srt }
                    ]
                },
                "timeoutSeconds": 120
            }))?;
            if chat_resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                if let Ok(v) = serde_json::from_str::<Value>(chat_resp.get("body").and_then(|b| b.as_str()).unwrap_or("")) {
                    if let Some(notes) = v.pointer("/choices/0/message/content").and_then(|x| x.as_str()) {
                        let md = format!("# {name} — 会议纪要\n\n{notes}\n");
                        let md_path = format!("/work/notes_{idx}.md");
                        fs::write(&md_path, &md).map_err(|e| e.to_string())?;
                        let md_name = format!("{stem}_notes.md");
                        outputs.push(PluginOutput {
                            path: md_path,
                            suggested_name: md_name.clone(),
                            source_path: Some(file.path.clone()),
                            subdirectory: None,
                        });
                        items.push(PluginResultItem { label: "会议纪要".into(), value: md_name, copyable: true });
                        clipboard_out = md;
                    }
                }
            }
        }
    }

    Ok(PluginResult {
        outputs,
        clipboard_text: Some(clipboard_out.clone()),
        notification: Some("转写与纪要整理完成，内容已复制到剪贴板".into()),
        result_view: Some(PluginResultViewSchema {
            title: "音视频转写完成".into(),
            summary: Some("字幕与纪要已保存至源目录。".into()),
            items,
            copy_all_text: Some(clipboard_out),
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_video_and_json_fallback() {
        assert!(is_video_ext("demo.mp4"));
        assert!(!is_video_ext("voice.wav"));
        let srt = extract_srt_text(r#"{"text":"你好世界"}"#);
        assert!(srt.contains("你好世界"));
    }
}
