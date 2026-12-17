use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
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
            title: "PDF 智能速读与翻译".into(),
            subtitle: Some(format!("已选中 {} 份 PDF，当前接口：{saved_base}", inv.files.len())),
            submit_label: Some("开始分析".into()),
            fields: vec![
                PluginFormField {
                    id: "mode".into(),
                    field_type: "segmented".into(),
                    label: "处理模式".into(),
                    default: Some(json!("summary")),
                    options: Some(vec![
                        PluginSelectOption { value: "summary".into(), label: "核心摘要".into(), description: None },
                        PluginSelectOption { value: "contract".into(), label: "合同风险体检".into(), description: None },
                        PluginSelectOption { value: "translate".into(), label: "中英双语翻译".into(), description: None },
                    ]),
                    ..Default::default()
                },
                PluginFormField { id: "enableOcr".into(), field_type: "toggle".into(), label: "扫描件自动启用 OCR 识字".into(), default: Some(json!(true)), ..Default::default() },
                PluginFormField { id: "customPrompt".into(), field_type: "multiline".into(), label: "补充要求（可选）".into(), placeholder: Some("例如：重点关注付款节点和违约责任，用通俗语言总结".into()), ..Default::default() },
                PluginFormField { id: "overrideBaseUrl".into(), field_type: "text".into(), label: "临时覆盖 Base URL（可选）".into(), default: Some(json!(saved_base)), ..Default::default() },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
}

pub fn build_system_prompt(mode: &str, custom: &str) -> String {
    let base = match mode {
        "contract" => "你是严谨的法务与风控助手。请审阅以下 PDF 文档正文，输出 Markdown 合同风险体检报告：1) 文档概要；2) 高/中/低风险条款清单；3) 具体修改建议。",
        "translate" => "你是专业中英双语翻译助手。请将以下 PDF 内容按段落输出清晰的中英双语对照 Markdown（保留原有标题结构）。",
        _ => "你是高效的中文文档速读助手。请提炼以下 PDF 的核心结论、关键数据与行动要点，输出结构清晰的 Markdown 摘要。",
    };
    if custom.trim().is_empty() {
        base.to_string()
    } else {
        format!("{base}\n用户补充要求：{}", custom.trim())
    }
}

pub fn extract_chat_content(resp_body: &str) -> Result<String, String> {
    let val: Value = serde_json::from_str(resp_body).map_err(|e| format!("模型响应 JSON 解析失败：{e}"))?;
    val.pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "模型响应中缺少 choices[0].message.content".into())
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let mode = inv.param_str("mode").unwrap_or("summary");
    let enable_ocr = inv.param_bool("enableOcr").unwrap_or(true);
    let custom = inv.param_str("customPrompt").unwrap_or("");
    let base_url = inv
        .param_str("overrideBaseUrl")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .or_else(|| host::setting_get("baseUrl").ok().flatten().map(|s| s.trim().trim_end_matches('/').to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://api.openai.com/v1".into());
    let model = host::setting_get("model")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "gpt-4o-mini".into());
    let api_key = host::secret_get("apiKey").ok().flatten().unwrap_or_default();

    let mut outputs = Vec::new();
    let mut items = Vec::new();
    let mut last_md = String::new();

    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        report_progress(&PluginProgress {
            message: format!("正在提取 PDF 文字：{name}…"),
            percent: Some(25.0),
            show_in_task_panel: true,
            task_title: Some("PDF 智能分析".into()),
        });

        let txt_res = host::pdf_op(
            "pdf.toText",
            &json!({
                "input": file.effective_path(),
                "format": "PdfToTxt",
                "workSubdir": format!("pdf_txt_{idx}"),
                "options": { "enableOcr": enable_ocr }
            }),
        )?;
        let txt_path = txt_res.get("outputPath").and_then(|v| v.as_str()).ok_or("PDF 提取文本失败")?;
        let text = fs::read_to_string(txt_path).map_err(|e| format!("读取提取文本失败：{e}"))?;
        if text.trim().is_empty() {
            return Err(format!("未从 {name} 提取到可读文字。"));
        }
        let clipped: String = text.chars().take(24_000).collect();

        report_progress(&PluginProgress {
            message: format!("正在调用 {model} 分析 {name}…"),
            percent: Some(65.0),
            show_in_task_panel: true,
            task_title: Some("PDF 智能分析".into()),
        });

        let mut headers = serde_json::Map::new();
        headers.insert("Content-Type".into(), json!("application/json"));
        if !api_key.trim().is_empty() {
            headers.insert("Authorization".into(), json!(format!("Bearer {}", api_key.trim())));
        }

        let resp = host::http_request(&json!({
            "url": format!("{base_url}/chat/completions"),
            "method": "POST",
            "headers": Value::Object(headers),
            "body": {
                "model": model,
                "messages": [
                    { "role": "system", "content": build_system_prompt(mode, custom) },
                    { "role": "user", "content": format!("文件名：{name}\n\n{clipped}") }
                ]
            },
            "timeoutSeconds": 120
        }))?;

        if !resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
            let status = resp.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
            let body = resp.get("body").and_then(|v| v.as_str()).unwrap_or("");
            return Err(format!("模型调用失败（HTTP {status}）：{}", &body[..body.len().min(220)]));
        }
        let content = extract_chat_content(resp.get("body").and_then(|v| v.as_str()).unwrap_or(""))?;

        let md = format!("# {name} — AI 分析报告（{mode}）\n\n{content}\n");
        let out_path = format!("/work/ai_pdf_{idx}.md");
        fs::write(&out_path, &md).map_err(|e| e.to_string())?;
        let suggested = format!("{stem}_ai_{mode}.md");
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
        let preview: String = content.lines().take(3).collect::<Vec<_>>().join(" ");
        items.push(PluginResultItem { label: suggested, value: preview, copyable: true });
        last_md = md;
    }

    Ok(PluginResult {
        outputs,
        clipboard_text: Some(last_md.clone()),
        notification: Some("PDF 智能分析完成，报告已保存并复制到剪贴板".into()),
        result_view: Some(PluginResultViewSchema {
            title: "PDF 智能分析完成".into(),
            summary: Some("Markdown 报告已保存到源目录并复制到剪贴板。".into()),
            items,
            copy_all_text: Some(last_md),
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_chat_completion_and_builds_prompt() {
        let p = build_system_prompt("contract", "关注违约金");
        assert!(p.contains("法务"));
        assert!(p.contains("关注违约金"));
        let txt = extract_chat_content(r#"{"choices":[{"message":{"content":"结论 OK"}}]}"#).unwrap();
        assert_eq!(txt, "结论 OK");
    }
}
