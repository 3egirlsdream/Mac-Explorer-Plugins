use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;

export_plugin!(handle);

const CACHE_FILE: &str = "ai_pdf_cache.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionCache {
    outputs: Vec<(usize, String, String)>,
    last_md: String,
    last_raw: String,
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

fn clip_preview(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…\n（原文预览已截断）", &s[..cut])
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let saved_base = host::setting_get("baseUrl")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://api.openai.com/v1".into());

    let mut dm = BTreeMap::new();
    dm.insert("activeTab".into(), json!("report"));
    dm.insert("mode".into(), json!("summary"));
    dm.insert("enableOcr".into(), json!(true));
    dm.insert("customPrompt".into(), json!(""));
    dm.insert("overrideBaseUrl".into(), json!(saved_base));
    dm.insert("reportMarkdown".into(), json!("可先点击左侧「仅提取文字预览」检查 OCR 效果（不消耗 API 额度），再点击「提取并开始分析」生成结构化报告。"));
    dm.insert("rawText".into(), json!(""));
    dm.insert("progressPct".into(), json!(0.0));
    dm.insert("hasReport".into(), json!(false));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("已选中 {} 份 PDF · 支持 OpenAI / DeepSeek / Ollama", inv.files.len())));

    let left_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::scroll(vec![ui_v2::flex_col(
                8.0,
                vec![
                    ui_v2::badge(&format!("已选 {} 份 PDF", inv.files.len()), "accent")
                        .align_h("left"),
                    ui_v2::text_variant("处理模式", "section"),
                    ui_v2::segmented_stretch(
                        vec![
                            json!({ "value": "summary", "label": "核心摘要" }),
                            json!({ "value": "contract", "label": "合同体检" }),
                            json!({ "value": "translate", "label": "双语翻译" }),
                        ],
                        "mode",
                    ),
                    ui_v2::toggle("扫描件自动启用 OCR 识字", "enableOcr"),
                    ui_v2::text_variant("常用提示词预设", "section"),
                    ui_v2::wrap(
                        6.0,
                        vec![
                            ui_v2::local_button("通俗总结", "secondary", vec![PluginLocalAction::set("customPrompt", json!("请用通俗易懂的语言分条总结，避免晦涩术语。"))]),
                            ui_v2::local_button("付款与违约", "secondary", vec![PluginLocalAction::set("customPrompt", json!("重点检查付款节点、知识产权归属与违约责任条款。"))]),
                            ui_v2::local_button("行动项清单", "secondary", vec![PluginLocalAction::set("customPrompt", json!("提取所有待办行动项、负责人与时间节点。"))]),
                            ui_v2::local_button("学术要点", "secondary", vec![PluginLocalAction::set("customPrompt", json!("概括研究问题、实验方法、关键结论与局限性。"))]),
                        ],
                    ),
                    ui_v2::multiline_input("补充分析要求（可选）…", 76.0, "customPrompt"),
                    ui_v2::text_variant("接口 Base URL", "muted"),
                    ui_v2::text_input("https://api.openai.com/v1", "overrideBaseUrl"),
                    ui_v2::button("仅提取文字预览（本地）", "secondary", "extract_only")
                        .align_h("stretch"),
                    ui_v2::progress_bar(Some("progressPct"), false)
                        .visible(PluginUiV2Binding::gt("progressPct", 0.0)),
                ],
            )
            .padding("12")])
            .row(0),
            ui_v2::pane_footer(vec![ui_v2::button("提取并开始分析", "primary", "run_analyze")
                .bind("label", PluginUiV2Binding::expr("isBusy ? '正在分析 PDF…' : '提取并开始分析'"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("progressPct", json!(25.0)),
                        PluginLocalAction::set("statusText", json!("正在提取文字并调用大模型…")),
                    ],
                )
                .align_h("stretch")])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let report_tab = ui_v2::scroll(vec![ui_v2::markdown("reportMarkdown").padding("14")])
        .tab("report", "AI 分析报告")
        .tab_icon("document");
    let raw_tab = ui_v2::code_block("rawText", "text")
        .tab("raw", "PDF 原文")
        .tab_icon("code");

    let right_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::tabs("activeTab", vec![report_tab, raw_tab]).row(0),
            ui_v2::pane_footer(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::button("复制报告", "secondary", "copy_report")
                        .visible(PluginUiV2Binding::path("hasReport")),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::button("保存 Markdown 报告", "primary", "save_reports")
                        .visible(PluginUiV2Binding::path("hasReport")),
                ],
            )])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let schema = PluginSurfaceV2Schema::new("ai-pdf-v2", "PDF 智能速读与翻译")
        .subtitle(format!("已选 {} 份 PDF · 摘要 / 风险体检 / 双语翻译", inv.files.len()))
        .icon("pdf")
        .presentation("dialog")
        .size(1080, 720)
        .min_size(800, 540)
        .resizable(true)
        .show_title_bar_divider(true)
        .header_actions(vec![PluginUiAction::secondary("open_settings", "接口配置")])
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&["activeTab", "mode", "enableOcr", "customPrompt", "overrideBaseUrl", "isBusy"])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("activeTab", json!("report"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("activeTab", json!("raw"))]),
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

fn extract_pdf_text(file: &PluginFile, idx: usize, enable_ocr: bool) -> Result<String, String> {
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
        return Err(format!("未从 {} 提取到可读文字。", file.display_name()));
    }
    Ok(text)
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    let inv = &req.invocation;
    let enable_ocr = req.data_bool("enableOcr").unwrap_or(true);
    let mode = req.data_str("mode").unwrap_or("summary");
    let custom = req.data_str("customPrompt").unwrap_or("");
    let override_base = req.data_str("overrideBaseUrl").unwrap_or("");

    match req.action_id.as_str() {
        "open_settings" => Ok(SurfaceV2Patch::new()
            .host_action(PluginHostAction::open_plugin_settings())
            .build()),
        "extract_only" => {
            let first = inv.files.first().ok_or("未选择 PDF")?;
            let text = extract_pdf_text(first, 0, enable_ocr)?;
            let char_count = text.chars().count();
            Ok(SurfaceV2Patch::new()
                .set("rawText", json!(clip_preview(&text, 32_000)))
                .set("activeTab", json!("raw"))
                .set("statusText", json!(format!("已提取 {} 字（可切换到「PDF 原文」查看）", char_count)))
                .toast("原文提取成功", "success")
                .build())
        }
        "run_analyze" => {
            let (outputs, md, raw) = run_analyze(inv, mode, enable_ocr, custom, override_base)?;
            let cache = SessionCache {
                outputs: outputs
                    .iter()
                    .enumerate()
                    .map(|(i, o)| (i, o.path.clone(), o.suggested_name.clone()))
                    .collect(),
                last_md: md.clone(),
                last_raw: raw.clone(),
            };
            save_cache(&inv.work_directory, &cache);
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("progressPct", json!(100.0))
                .set("hasReport", json!(true))
                .set("reportMarkdown", json!(md))
                .set("rawText", json!(clip_preview(&raw, 32_000)))
                .set("activeTab", json!("report"))
                .set("statusText", json!(format!("分析完成 · 生成 {} 份 Markdown 报告", outputs.len())))
                .toast("AI 分析完成", "success")
                .build())
        }
        "copy_report" => {
            let cache = load_cache(&inv.work_directory);
            let _ = host::clipboard_write_text(&cache.last_md);
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(cache.last_md))
                .toast("已复制分析报告", "success")
                .build())
        }
        "save_reports" => {
            let cache = load_cache(&inv.work_directory);
            let outputs: Vec<PluginOutput> = cache
                .outputs
                .iter()
                .map(|(i, path, name)| PluginOutput {
                    path: path.clone(),
                    suggested_name: name.clone(),
                    source_path: inv.files.get(*i).map(|f| f.path.clone()),
                    subdirectory: None,
                })
                .collect();
            Ok(SurfaceV2Patch::new()
                .result(PluginResult {
                    outputs,
                    clipboard_text: Some(cache.last_md),
                    notification: Some("PDF 智能分析报告已保存".into()),
                    ..Default::default()
                }, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let mode = inv.param_str("mode").unwrap_or("summary");
    let enable_ocr = inv.param_bool("enableOcr").unwrap_or(true);
    let custom = inv.param_str("customPrompt").unwrap_or("");
    let override_base = inv.param_str("overrideBaseUrl").unwrap_or("");
    let (outputs, last_md, _) = run_analyze(inv, mode, enable_ocr, custom, override_base)?;
    Ok(PluginResult {
        outputs,
        clipboard_text: Some(last_md.clone()),
        notification: Some("PDF 智能分析完成，报告已保存并复制到剪贴板".into()),
        result_view: Some(PluginResultViewSchema {
            title: "PDF 智能分析完成".into(),
            summary: Some("Markdown 报告已保存到源目录并复制到剪贴板。".into()),
            copy_all_text: Some(last_md),
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn run_analyze(
    inv: &PluginInvocation,
    mode: &str,
    enable_ocr: bool,
    custom: &str,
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
    let model = host::setting_get("model")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "gpt-4o-mini".into());
    let api_key = host::secret_get("apiKey").ok().flatten().unwrap_or_default();

    let mut outputs = Vec::new();
    let mut last_md = String::new();
    let mut last_raw = String::new();

    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        report_progress(&PluginProgress {
            message: format!("正在提取 PDF 文字：{name}…"),
            percent: Some(25.0),
            show_in_task_panel: true,
            task_title: Some("PDF 智能分析".into()),
        });
        let text = extract_pdf_text(file, idx, enable_ocr)?;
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
        let out_path = format!("{}/ai_pdf_{idx}.md", inv.work_directory.trim_end_matches('/'));
        fs::write(&out_path, &md).map_err(|e| e.to_string())?;
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{stem}_ai_{mode}.md"),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
        last_md = md;
        last_raw = text;
    }

    Ok((outputs, last_md, last_raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_completion_builds_prompt_and_validates_surface_v2() {
        let p = build_system_prompt("contract", "关注违约金");
        assert!(p.contains("法务"));
        assert!(p.contains("关注违约金"));
        assert_eq!(extract_chat_content(r#"{"choices":[{"message":{"content":"结论 OK"}}]}"#).unwrap(), "结论 OK");

        let tmp = std::env::temp_dir().join("mep_ai_pdf_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let txt_path = tmp.join("extracted.txt");
        fs::write(&txt_path, "合同金额为 100 万元，违约金 20%。").unwrap();
        let txt_str = txt_path.to_string_lossy().to_string();

        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "analyze-pdf".into(),
            files: vec![PluginFile {
                path: "/in/0/contract.pdf".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/contract.pdf".into()),
                file_name: Some("contract.pdf".into()),
            }],
            work_directory: tmp.to_string_lossy().into(),
            parameters: None,
            culture: "zh-CN".into(),
        };

        mock_host::with_mock(
            move |op, _| match op {
                "storage.get" => Ok(json!({ "value": "" })),
                "secrets.get" => Ok(json!({ "value": "sk-test" })),
                "pdf.toText" => Ok(json!({ "outputPath": txt_str })),
                "http.request" => Ok(json!({ "ok": true, "status": 200, "body": r#"{"choices":[{"message":{"content":"违约金偏高"}}]}"# })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
                assert!(validate_surface_v2(&s).is_empty());

                let ext_ev = PluginSurfaceV2EventRequest {
                    surface_version: 2,
                    invocation: inv.clone(),
                    surface_id: "ai-pdf-v2".into(),
                    action_id: "extract_only".into(),
                    node_id: None,
                    event_type: None,
                    payload: None,
                    data_model: None,
                    form_values: None,
                };
                let ext_upd = handle_surface_event(&ext_ev).unwrap();
                assert!(ext_upd.patch_data.unwrap()["rawText"].as_str().unwrap().contains("100 万元"));

                let run_ev = PluginSurfaceV2EventRequest {
                    action_id: "run_analyze".into(),
                    data_model: Some(BTreeMap::from([("mode".into(), json!("contract"))])),
                    ..ext_ev
                };
                let run_upd = handle_surface_event(&run_ev).unwrap();
                assert!(run_upd.patch_data.unwrap()["reportMarkdown"].as_str().unwrap().contains("违约金偏高"));
            },
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
