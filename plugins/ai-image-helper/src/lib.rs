use base64::{engine::general_purpose::STANDARD as B64, Engine};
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
    match inv.command_id.as_str() {
        "remove-bg" => {
            let saved = host::setting_get("removeBgUrl")
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "https://api.remove.bg/v1.0/removebg".into());
            Ok(PluginPreparation {
                form: Some(PluginFormSchema {
                    title: "AI 一键抠图去背景".into(),
                    subtitle: Some(format!("已选中 {} 张图片，将输出透明背景 PNG。", inv.files.len())),
                    submit_label: Some("开始抠图".into()),
                    fields: vec![
                        PluginFormField { id: "overrideUrl".into(), field_type: "text".into(), label: "抠图接口 URL".into(), default: Some(json!(saved)), ..Default::default() },
                        PluginFormField { id: "suffix".into(), field_type: "text".into(), label: "输出后缀".into(), default: Some(json!("_nobg")), required: true, ..Default::default() },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            })
        }
        "smart-name" => {
            let saved = host::setting_get("visionBaseUrl")
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "https://api.openai.com/v1".into());
            Ok(PluginPreparation {
                form: Some(PluginFormSchema {
                    title: "AI 看图智能起名与打标".into(),
                    subtitle: Some(format!("已选中 {} 张图片，将由视觉大模型识别画面并生成规范文件名。", inv.files.len())),
                    submit_label: Some("开始识别".into()),
                    fields: vec![
                        PluginFormField { id: "overrideBaseUrl".into(), field_type: "text".into(), label: "视觉模型 Base URL".into(), default: Some(json!(saved)), ..Default::default() },
                        PluginFormField { id: "createCopy".into(), field_type: "toggle".into(), label: "自动按建议文件名生成副本".into(), default: Some(json!(true)), ..Default::default() },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            })
        }
        other => Err(format!("未知命令：{other}")),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    match inv.command_id.as_str() {
        "remove-bg" => execute_remove_bg(inv),
        "smart-name" => execute_smart_name(inv),
        other => Err(format!("未知命令：{other}")),
    }
}

fn execute_remove_bg(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let url = inv
        .param_str("overrideUrl")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .or_else(|| host::setting_get("removeBgUrl").ok().flatten())
        .unwrap_or_else(|| "https://api.remove.bg/v1.0/removebg".into());
    let key = host::secret_get("removeBgKey").ok().flatten().unwrap_or_default();
    let suffix = inv.param_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_nobg");

    let mut headers = Map::new();
    headers.insert("Content-Type".into(), json!("application/json"));
    if !key.trim().is_empty() {
        headers.insert("X-Api-Key".into(), json!(key.trim()));
    }

    let mut outputs = Vec::new();
    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        report_progress(&PluginProgress {
            message: format!("正在 AI 抠图：{name}…"),
            percent: Some(((idx + 1) as f64) * 100.0 / (inv.files.len().max(1) as f64)),
            show_in_task_panel: inv.files.len() > 1,
            task_title: Some("AI 抠图去背景".into()),
        });

        let raw = fs::read(file.effective_path()).map_err(|e| format!("读取 {name} 失败：{e}"))?;
        let resp = host::http_request(&json!({
            "url": url,
            "method": "POST",
            "headers": Value::Object(headers.clone()),
            "body": { "image_file_b64": B64.encode(&raw), "size": "auto" },
            "responseBase64": true,
            "timeoutSeconds": 120
        }))?;
        if !resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            let st = resp.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
            return Err(format!("抠图接口返回错误（HTTP {st}）"));
        }
        let png_b64 = resp.get("bodyBase64").and_then(|v| v.as_str()).ok_or("未收到二进制图片响应")?;
        let png_bytes = B64.decode(png_b64).map_err(|e| format!("解码 PNG 失败：{e}"))?;
        let out_path = format!("/work/nobg_{idx}.png");
        fs::write(&out_path, &png_bytes).map_err(|e| e.to_string())?;
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{stem}{suffix}.png"),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
    }

    Ok(PluginResult {
        notification: Some(format!("已完成 {} 张图片的 AI 抠图", outputs.len())),
        outputs,
        ..Default::default()
    })
}

pub fn sanitize_slug(s: &str) -> String {
    let cleaned: String = s
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '_' || c == '-' || (!c.is_ascii() && !c.is_whitespace()) { c } else { '_' })
        .collect();
    let compact = cleaned.trim_matches('_').to_string();
    if compact.is_empty() { "ai_named_image".into() } else { compact }
}

pub fn parse_vision_json(raw: &str) -> (String, String, Vec<String>) {
    let trimmed = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        let slug = sanitize_slug(v.get("suggestedName").and_then(|x| x.as_str()).unwrap_or("ai_image"));
        let desc = v.get("description").or_else(|| v.get("title")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let tags = v
            .get("tags")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|t| t.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        return (slug, desc, tags);
    }
    (sanitize_slug(trimmed), trimmed.to_string(), Vec::new())
}

fn execute_smart_name(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let base_url = inv
        .param_str("overrideBaseUrl")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .or_else(|| host::setting_get("visionBaseUrl").ok().flatten().map(|s| s.trim().trim_end_matches('/').to_string()))
        .unwrap_or_else(|| "https://api.openai.com/v1".into());
    let model = host::setting_get("visionModel").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "gpt-4o-mini".into());
    let api_key = host::secret_get("visionApiKey").ok().flatten().unwrap_or_default();
    let create_copy = inv.param_bool("createCopy").unwrap_or(true);

    let mut headers = Map::new();
    headers.insert("Content-Type".into(), json!("application/json"));
    if !api_key.trim().is_empty() {
        headers.insert("Authorization".into(), json!(format!("Bearer {}", api_key.trim())));
    }

    let mut outputs = Vec::new();
    let mut items = Vec::new();
    let mut lines = Vec::new();

    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("jpg");
        report_progress(&PluginProgress {
            message: format!("AI 正在识别图片：{name}…"),
            percent: Some(((idx + 1) as f64) * 100.0 / (inv.files.len().max(1) as f64)),
            show_in_task_panel: inv.files.len() > 1,
            task_title: Some("AI 看图智能起名".into()),
        });

        let thumb = host::image_convert(&json!({
            "input": file.effective_path(),
            "format": "Jpg",
            "workSubdir": format!("vision_{idx}"),
            "options": { "resizeMode": "max-edge", "maxEdge": 768, "quality": 80 }
        }))?;
        let thumb_path = thumb.get("outputPath").and_then(|v| v.as_str()).unwrap_or(file.effective_path());
        let data_url = format!("data:image/jpeg;base64,{}", B64.encode(fs::read(thumb_path).map_err(|e| e.to_string())?));

        let resp = host::http_request(&json!({
            "url": format!("{base_url}/chat/completions"),
            "method": "POST",
            "headers": Value::Object(headers.clone()),
            "body": {
                "model": model,
                "messages": [{
                    "role": "user",
                    "content": [
                        { "type": "text", "text": "请识别这张图片，仅返回 JSON：{\"suggestedName\":\"英文或中文简短文件名不含后缀\",\"title\":\"标题\",\"tags\":[\"标签1\",\"标签2\"],\"description\":\"一句话描述\"}" },
                        { "type": "image_url", "image_url": { "url": data_url } }
                    ]
                }]
            },
            "timeoutSeconds": 120
        }))?;
        if !resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            let st = resp.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
            return Err(format!("视觉模型请求失败（HTTP {st}）"));
        }
        let body = resp.get("body").and_then(|v| v.as_str()).unwrap_or("");
        let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
        let content = v.pointer("/choices/0/message/content").and_then(|x| x.as_str()).unwrap_or("");
        let (slug, desc, tags) = parse_vision_json(content);
        let new_name = format!("{slug}.{ext}");

        if create_copy {
            let copy_path = format!("/work/named_{idx}.{ext}");
            fs::copy(file.effective_path(), &copy_path).map_err(|e| e.to_string())?;
            outputs.push(PluginOutput {
                path: copy_path,
                suggested_name: new_name.clone(),
                source_path: Some(file.path.clone()),
                subdirectory: None,
            });
        }

        let summary_line = format!("{name} → {new_name} | 标签：[{}] | {desc}", tags.join(", "));
        lines.push(summary_line.clone());
        items.push(PluginResultItem { label: name, value: format!("{new_name}（{}）", tags.join(" / ")), copyable: true });
    }

    let copy_all = lines.join("\n");
    Ok(PluginResult {
        outputs,
        clipboard_text: Some(copy_all.clone()),
        notification: Some(format!("AI 已为 {} 张图片生成推荐命名", items.len())),
        result_view: Some(PluginResultViewSchema {
            title: "AI 看图智能命名结果".into(),
            summary: Some("命名清单已复制到剪贴板。".into()),
            items,
            copy_all_text: Some(copy_all),
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_vision_json() {
        let raw = "```json\n{\"suggestedName\":\"sunset desktop!\",\"tags\":[\"风景\",\"极简\"],\"description\":\"日落桌面\"}\n```";
        let (slug, desc, tags) = parse_vision_json(raw);
        assert_eq!(slug, "sunset_desktop");
        assert_eq!(desc, "日落桌面");
        assert_eq!(tags, vec!["风景", "极简"]);
    }
}
