use macexplorer_plugin_sdk::*;
use serde_json::{json, Map, Value};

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

fn prepare(_inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let saved_url = host::setting_get("uploadUrl").ok().flatten().unwrap_or_default();
    Ok(PluginPreparation {
        form: Some(PluginFormSchema {
            title: "上传文件并生成分享链接".into(),
            subtitle: Some(if saved_url.is_empty() {
                "首次使用请在下方填入上传端点，或在「设置 → 插件 → 配置」中保存默认图床。".into()
            } else {
                format!("默认上传目标：{saved_url}")
            }),
            submit_label: Some("立即上传".into()),
            fields: vec![
                PluginFormField { id: "overrideUrl".into(), field_type: "text".into(), label: "上传接口 URL（留空使用插件设置）".into(), default: Some(json!(saved_url)), placeholder: Some("https://example.com/upload".into()), ..Default::default() },
                PluginFormField {
                    id: "linkFormat".into(),
                    field_type: "segmented".into(),
                    label: "复制链接格式".into(),
                    default: Some(json!("markdown")),
                    options: Some(vec![
                        PluginSelectOption { value: "markdown".into(), label: "Markdown".into(), description: None },
                        PluginSelectOption { value: "url".into(), label: "纯直链".into(), description: None },
                        PluginSelectOption { value: "html".into(), label: "HTML".into(), description: None },
                    ]),
                    ..Default::default()
                },
                PluginFormField { id: "compressWebp".into(), field_type: "toggle".into(), label: "图片上传前自动转为轻量 WebP（质量 85）".into(), default: Some(json!(true)), ..Default::default() },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn is_image_name(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "heic" | "heif" | "bmp" | "tif" | "tiff")
}

pub fn extract_url_from_body(body: &str, path_spec: &str) -> Option<String> {
    if let Ok(val) = serde_json::from_str::<Value>(body) {
        for candidate in path_spec.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let mut cur = &val;
            let mut ok = true;
            for seg in candidate.split('.') {
                if let Some(next) = cur.get(seg) {
                    cur = next;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                if let Some(s) = cur.as_str() {
                    if s.starts_with("http://") || s.starts_with("https://") {
                        return Some(s.to_string());
                    }
                }
            }
        }
    }
    let trimmed = body.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    None
}

pub fn format_link(format: &str, name: &str, url: &str, is_img: bool) -> String {
    match format {
        "url" => url.to_string(),
        "html" => {
            if is_img {
                format!("<img src=\"{url}\" alt=\"{name}\" />")
            } else {
                format!("<a href=\"{url}\">{name}</a>")
            }
        }
        _ => {
            if is_img {
                format!("![{name}]({url})")
            } else {
                format!("[{name}]({url})")
            }
        }
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let url = inv
        .param_str("overrideUrl")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .or_else(|| host::setting_get("uploadUrl").ok().flatten().filter(|s| !s.trim().is_empty()))
        .ok_or("未配置上传接口 URL，请在表单或「设置 → 插件 → 配置」中填写。")?;

    let field_name = host::setting_get("fieldName")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "file".into());
    let auth_header = host::setting_get("authHeader")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Authorization".into());
    let token = host::secret_get("apiToken").ok().flatten().unwrap_or_default();
    let path_spec = host::setting_get("urlJsonPath")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "data.url,url,data.links.url".into());

    let link_format = inv.param_str("linkFormat").unwrap_or("markdown");
    let compress_webp = inv.param_bool("compressWebp").unwrap_or(true);

    let mut headers = Map::new();
    if !token.trim().is_empty() {
        headers.insert(auth_header, json!(token.trim()));
    }

    let mut items = Vec::new();
    let mut formatted_lines = Vec::new();
    let mut first_url = None;

    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let img = is_image_name(&name) || name.to_ascii_lowercase().ends_with(".webp");
        report_progress(&PluginProgress {
            message: format!("正在上传 {name}…"),
            percent: Some(((idx + 1) as f64) * 100.0 / (inv.files.len().max(1) as f64)),
            show_in_task_panel: inv.files.len() > 1,
            task_title: Some("上传文件到图床".into()),
        });

        let mut upload_path = file.effective_path().to_string();
        if compress_webp && is_image_name(&name) {
            if let Ok(conv) = host::image_convert(&json!({
                "input": upload_path,
                "format": "Webp",
                "workSubdir": format!("webp_{idx}"),
                "options": { "quality": 85, "stripMetadata": true }
            })) {
                if let Some(p) = conv.get("outputPath").and_then(|v| v.as_str()) {
                    upload_path = p.to_string();
                }
            }
        }

        let resp = host::http_upload_file(&json!({
            "url": url,
            "path": upload_path,
            "fieldName": field_name,
            "headers": Value::Object(headers.clone()),
            "timeoutSeconds": 120
        }))?;

        let ok = resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        let status = resp.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
        let body = resp.get("body").and_then(|v| v.as_str()).unwrap_or("");
        if !ok {
            return Err(format!("上传 {name} 失败（HTTP {status}）：{}", &body[..body.len().min(200)]));
        }

        let extracted = extract_url_from_body(body, &path_spec)
            .ok_or_else(|| format!("上传成功但未能按路径「{path_spec}」解析 URL，原始响应：{}", &body[..body.len().min(200)]))?;
        if first_url.is_none() {
            first_url = Some(extracted.clone());
        }
        let line = format_link(link_format, &name, &extracted, img);
        formatted_lines.push(line.clone());
        items.push(PluginResultItem {
            label: name,
            value: line,
            copyable: true,
        });
    }

    let copy_all = formatted_lines.join("\n");
    Ok(PluginResult {
        clipboard_text: Some(copy_all.clone()),
        notification: Some(format!("已上传 {} 个文件并复制链接到剪贴板", items.len())),
        result_view: Some(PluginResultViewSchema {
            title: "上传完成".into(),
            summary: Some("分享链接已自动复制到系统剪贴板。".into()),
            items,
            copy_all_text: Some(copy_all),
            open_url: first_url,
            open_url_label: Some("在浏览器打开链接".into()),
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_nested_url_and_formats_markdown() {
        let body = r#"{"ok":true,"data":{"url":"https://cdn.example.com/a.webp"}}"#;
        let url = extract_url_from_body(body, "data.url,url").unwrap();
        assert_eq!(url, "https://cdn.example.com/a.webp");
        assert_eq!(format_link("markdown", "shot.png", &url, true), "![shot.png](https://cdn.example.com/a.webp)");
    }
}
