use base64::{engine::general_purpose::STANDARD as B64, Engine};
use macexplorer_plugin_sdk::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;

export_plugin!(handle);

const CACHE_FILE: &str = "ai_image_results.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionCache {
    nobg_paths: BTreeMap<usize, String>,
    named_outputs: Vec<(usize, String, String)>, // (idx, copy_path, suggested_name)
    naming_md: String,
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

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let first = inv.files.first().ok_or("未选择图片")?;
    let remove_url = host::setting_get("removeBgUrl")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://api.remove.bg/v1.0/removebg".into());
    let vision_url = host::setting_get("visionBaseUrl")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://api.openai.com/v1".into());
    let palette = host::image_palette(first.effective_path(), Some(5)).unwrap_or_default();
    let palette_text = if palette.is_empty() {
        "主色未提取".to_string()
    } else {
        format!("主色：{}", palette.join(" · "))
    };
    let active_tab = if inv.command_id == "smart-name" { "smart-name" } else { "remove-bg" };

    let mut dm = BTreeMap::new();
    dm.insert("activeTab".into(), json!(active_tab));
    dm.insert("currentIdx".into(), json!(0));
    dm.insert("fileCount".into(), json!(inv.files.len()));
    dm.insert("currentName".into(), json!(first.display_name()));
    dm.insert("beforePath".into(), json!(first.effective_path()));
    dm.insert("afterPath".into(), json!(""));
    dm.insert("hasAfter".into(), json!(false));
    dm.insert("split".into(), json!(50.0));
    dm.insert("zoom".into(), json!(100.0));
    dm.insert("resetSeq".into(), json!(0));
    dm.insert("checkerboard".into(), json!(true));
    dm.insert("paletteText".into(), json!(palette_text));
    dm.insert("overrideUrl".into(), json!(remove_url));
    dm.insert("suffix".into(), json!("_nobg"));
    dm.insert("overrideBaseUrl".into(), json!(vision_url));
    dm.insert("customPrompt".into(), json!("命名简洁规范，适合文件搜索与归档"));
    dm.insert("createCopy".into(), json!(true));
    dm.insert("namingMarkdown".into(), json!("点击左侧「开始 AI 识别」后，这里将展示 Markdown 格式的推荐文件名、描述与标签。"));
    dm.insert("hasNaming".into(), json!(false));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("已选中 {} 张图片 · D1/D2 切换抠图与智能命名", inv.files.len())));

    let compare_stage = ui_v2::zoom_viewport(
        "zoom",
        "resetSeq",
        vec![
            ui_v2::image_path("contain", PluginUiV2Binding::path("beforePath"))
                .checkerboard(true)
                .visible(PluginUiV2Binding::path("hasAfter").not()),
            ui_v2::overlay(vec![
                ui_v2::image("contain")
                    .prop("percent", json!(true))
                    .bind("path", PluginUiV2Binding::path("beforePath"))
                    .bind("clipRight", PluginUiV2Binding::path("split"))
                    .bind("checkerboard", PluginUiV2Binding::path("checkerboard")),
                ui_v2::image("contain")
                    .prop("percent", json!(true))
                    .bind("path", PluginUiV2Binding::path("afterPath"))
                    .bind("clipLeft", PluginUiV2Binding::path("split"))
                    .bind("checkerboard", PluginUiV2Binding::path("checkerboard")),
                ui_v2::compare_slider("split", true),
            ])
            .visible(PluginUiV2Binding::path("hasAfter")),
        ],
    )
    .grow(1.0);

    let bg_left = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,*,Auto"),
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("", "section").grow(1.0).bind("text", PluginUiV2Binding::path("currentName")),
                    ui_v2::badge("", "neutral").bind("text", PluginUiV2Binding::path("paletteText")),
                    ui_v2::button("上一张", "ghost", "prev_img").visible(PluginUiV2Binding::gt("fileCount", 1.0)),
                    ui_v2::button("下一张", "ghost", "next_img").visible(PluginUiV2Binding::gt("fileCount", 1.0)),
                ],
            )])
            .row(0)
            .padding("12,8"),
            compare_stage.row(1).margin("10"),
            ui_v2::pane_footer(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::toggle("透明格", "checkerboard"),
                    ui_v2::slider(0.0, 100.0, 1.0, "split")
                        .width(140.0)
                        .visible(PluginUiV2Binding::path("hasAfter")),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::local_button(
                        "复位视图",
                        "ghost",
                        vec![
                            PluginLocalAction::set("zoom", json!(100.0)),
                            PluginLocalAction::set("split", json!(50.0)),
                            PluginLocalAction::increment("resetSeq", 1.0),
                        ],
                    ),
                ],
            )])
            .row(2)
            .padding("12,8"),
        ],
    )]);

    let bg_right = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::scroll(vec![ui_v2::flex_col(
                10.0,
                vec![
                    ui_v2::text_variant("Remove.bg 兼容接口", "section"),
                    ui_v2::text_input("抠图接口 URL", "overrideUrl"),
                    ui_v2::text_variant("输出文件名后缀", "muted"),
                    ui_v2::text_input("_nobg", "suffix"),
                    ui_v2::banner("info", "前后拉帘对比", "抠图完成后将直接在左侧实时展示透明 PNG，可拖动分界线检查边缘发丝细节。"),
                ],
            )
            .padding("12")])
            .row(0),
            ui_v2::pane_footer(vec![ui_v2::flex_col(
                8.0,
                vec![
                    ui_v2::button("开始 AI 抠图", "primary", "run_remove_bg")
                        .bind("label", PluginUiV2Binding::expr("isBusy ? '正在 AI 抠图…' : '开始 AI 抠图'"))
                        .enabled(PluginUiV2Binding::path("isBusy").not())
                        .local_on(
                            "click",
                            vec![
                                PluginLocalAction::set("isBusy", json!(true)),
                                PluginLocalAction::set("statusText", json!("正在调用抠图接口…")),
                            ],
                        )
                        .align_h("stretch"),
                    ui_v2::button("保存透明 PNG 结果", "secondary", "save_nobg")
                        .visible(PluginUiV2Binding::path("hasAfter"))
                        .align_h("stretch"),
                ],
            )])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let remove_bg_tab = ui_v2::workspace_split(&["*", "316"], &[400.0, 270.0], vec![bg_left, bg_right])
        .tab("remove-bg", "AI 抠图去背景")
        .tab_icon("image");

    let name_left = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::scroll(vec![ui_v2::flex_col(
                8.0,
                vec![
                    ui_v2::image_path("contain", PluginUiV2Binding::path("beforePath"))
                        .height(160.0)
                        .checkerboard(true),
                    ui_v2::badge("", "neutral").bind("text", PluginUiV2Binding::path("paletteText")),
                    ui_v2::text_variant("风格提示词预设", "section"),
                    ui_v2::wrap(
                        6.0,
                        vec![
                            ui_v2::local_button("电商商品", "secondary", vec![PluginLocalAction::set("customPrompt", json!("突出品牌、品类与核心配色，适合电商素材归档"))]),
                            ui_v2::local_button("摄影作品", "secondary", vec![PluginLocalAction::set("customPrompt", json!("突出构图主体、光线氛围与地点，适合图库检索"))]),
                            ui_v2::local_button("设计截图", "secondary", vec![PluginLocalAction::set("customPrompt", json!("概括界面模块、功能与页面状态，用短横线连接"))]),
                            ui_v2::local_button("文档扫描", "secondary", vec![PluginLocalAction::set("customPrompt", json!("识别标题或单据类型，生成便于归档的名称"))]),
                        ],
                    ),
                    ui_v2::multiline_input("补充命名偏好…", 72.0, "customPrompt"),
                    ui_v2::text_input("视觉模型 Base URL", "overrideBaseUrl"),
                    ui_v2::toggle("导出时自动生成建议命名副本", "createCopy"),
                ],
            )
            .padding("12")])
            .row(0),
            ui_v2::pane_footer(vec![ui_v2::button("开始 AI 识别", "primary", "run_smart_name")
                .bind("label", PluginUiV2Binding::expr("isBusy ? '正在识别画面…' : '开始 AI 识别'"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在调用视觉大模型识别图片…")),
                    ],
                )
                .align_h("stretch")])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let name_right = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::scroll(vec![ui_v2::markdown("namingMarkdown").padding("14")]).row(0),
            ui_v2::pane_footer(vec![ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::button("复制命名清单", "secondary", "copy_naming")
                        .visible(PluginUiV2Binding::path("hasNaming")),
                    ui_v2::spacer(0.0, 0.0).grow(1.0),
                    ui_v2::button("保存命名副本", "primary", "save_naming")
                        .visible(PluginUiV2Binding::path("hasNaming")),
                ],
            )])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let smart_name_tab = ui_v2::workspace_split(&["360", "*"], &[300.0, 380.0], vec![name_left, name_right])
        .tab("smart-name", "智能起名打标")
        .tab_icon("document");

    let schema = PluginSurfaceV2Schema::new("ai-image-v2", "图片 AI 抠图与智能命名")
        .subtitle(format!("已选 {} 张图片 · 对比预览与视觉识别", inv.files.len()))
        .icon("image")
        .presentation("dialog")
        .size(1080, 720)
        .min_size(800, 540)
        .resizable(true)
        .show_title_bar_divider(true)
        .header_actions(vec![PluginUiAction::secondary("open_settings", "接口配置")])
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "activeTab", "currentIdx", "overrideUrl", "suffix", "overrideBaseUrl",
            "customPrompt", "createCopy", "isBusy",
        ])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("activeTab", json!("remove-bg"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("activeTab", json!("smart-name"))]),
        ])
        .root(ui_v2::tabs("activeTab", vec![remove_bg_tab, smart_name_tab]));

    Ok(PluginPreparation::with_surface_v2(schema))
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("statusText", json!(format!("处理失败：{err}")))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    let inv = &req.invocation;
    let total = inv.files.len().max(1);
    let idx = req.data_i64("currentIdx").unwrap_or(0).clamp(0, (total - 1) as i64) as usize;
    let mut cache = load_cache(&inv.work_directory);

    match req.action_id.as_str() {
        "open_settings" => Ok(SurfaceV2Patch::new()
            .host_action(PluginHostAction::open_plugin_settings())
            .build()),
        "prev_img" | "next_img" => {
            let next = if req.action_id == "prev_img" { (idx + total - 1) % total } else { (idx + 1) % total };
            let file = &inv.files[next];
            let pal = host::image_palette(file.effective_path(), Some(5)).unwrap_or_default();
            let after = cache.nobg_paths.get(&next).cloned().unwrap_or_default();
            Ok(SurfaceV2Patch::new()
                .set("currentIdx", json!(next))
                .set("currentName", json!(file.display_name()))
                .set("beforePath", json!(file.effective_path()))
                .set("afterPath", json!(after))
                .set("hasAfter", json!(!after.is_empty()))
                .set("paletteText", json!(if pal.is_empty() { "主色未提取".to_string() } else { format!("主色：{}", pal.join(" · ")) }))
                .build())
        }
        "run_remove_bg" => {
            let url = req.data_str("overrideUrl").unwrap_or("");
            let suffix = req.data_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_nobg");
            let outputs = run_remove_bg(inv, url, suffix)?;
            for (i, o) in outputs.iter().enumerate() {
                cache.nobg_paths.insert(i, o.path.clone());
            }
            save_cache(&inv.work_directory, &cache);
            let cur_after = cache.nobg_paths.get(&idx).cloned().unwrap_or_default();
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("afterPath", json!(cur_after))
                .set("hasAfter", json!(!cur_after.is_empty()))
                .set("statusText", json!(format!("已完成 {} 张抠图，拖动分界线对比边缘后可保存", outputs.len())))
                .toast("抠图完成，请检查对比效果", "success")
                .build())
        }
        "save_nobg" => {
            let suffix = req.data_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_nobg");
            let mut outputs = Vec::new();
            for (i, f) in inv.files.iter().enumerate() {
                if let Some(p) = cache.nobg_paths.get(&i) {
                    let n = f.display_name();
                    let stem = n.rsplit_once('.').map(|(s, _)| s).unwrap_or(&n);
                    outputs.push(PluginOutput {
                        path: p.clone(),
                        suggested_name: format!("{stem}{suffix}.png"),
                        source_path: Some(f.path.clone()),
                        subdirectory: None,
                    });
                }
            }
            if outputs.is_empty() {
                return Err("请先执行 AI 抠图".into());
            }
            Ok(SurfaceV2Patch::new()
                .result(PluginResult {
                    notification: Some(format!("已保存 {} 张透明 PNG", outputs.len())),
                    outputs,
                    ..Default::default()
                }, true)
                .build())
        }
        "run_smart_name" => {
            let base = req.data_str("overrideBaseUrl").unwrap_or("");
            let custom = req.data_str("customPrompt").unwrap_or("");
            let create_copy = req.data_bool("createCopy").unwrap_or(true);
            let (outputs, md, raw_lines) = run_smart_name(inv, base, custom, create_copy)?;
            cache.named_outputs = outputs
                .iter()
                .enumerate()
                .map(|(i, o)| (i, o.path.clone(), o.suggested_name.clone()))
                .collect();
            cache.naming_md = md.clone();
            save_cache(&inv.work_directory, &cache);
            let _ = host::clipboard_write_text(&raw_lines);
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("hasNaming", json!(true))
                .set("namingMarkdown", json!(md))
                .set("statusText", json!("AI 识别完成，命名清单已复制到剪贴板"))
                .toast("识别完成", "success")
                .build())
        }
        "copy_naming" => {
            let md = cache.naming_md.clone();
            let _ = host::clipboard_write_text(&md);
            Ok(SurfaceV2Patch::new()
                .host_action(PluginHostAction::copy_text(md))
                .toast("已复制命名报告", "success")
                .build())
        }
        "save_naming" => {
            let outputs: Vec<PluginOutput> = cache
                .named_outputs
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
                    notification: Some(format!("已保存 {} 个智能命名副本", outputs.len())),
                    outputs,
                    clipboard_text: Some(cache.naming_md),
                    ..Default::default()
                }, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    match inv.command_id.as_str() {
        "remove-bg" => {
            let url = inv.param_str("overrideUrl").unwrap_or("");
            let suffix = inv.param_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_nobg");
            let outputs = run_remove_bg(inv, url, suffix)?;
            Ok(PluginResult {
                notification: Some(format!("已完成 {} 张图片的 AI 抠图", outputs.len())),
                outputs,
                ..Default::default()
            })
        }
        "smart-name" => {
            let base = inv.param_str("overrideBaseUrl").unwrap_or("");
            let create_copy = inv.param_bool("createCopy").unwrap_or(true);
            let (outputs, md, copy_all) = run_smart_name(inv, base, "", create_copy)?;
            Ok(PluginResult {
                outputs,
                clipboard_text: Some(copy_all.clone()),
                notification: Some("AI 已生成推荐命名".into()),
                result_view: Some(PluginResultViewSchema {
                    title: "AI 看图智能命名结果".into(),
                    summary: Some(md),
                    copy_all_text: Some(copy_all),
                    ..Default::default()
                }),
                ..Default::default()
            })
        }
        other => Err(format!("未知命令：{other}")),
    }
}

fn run_remove_bg(inv: &PluginInvocation, override_url: &str, suffix: &str) -> Result<Vec<PluginOutput>, String> {
    let url = if !override_url.trim().is_empty() {
        override_url.trim().to_string()
    } else {
        host::setting_get("removeBgUrl").ok().flatten().unwrap_or_else(|| "https://api.remove.bg/v1.0/removebg".into())
    };
    let key = host::secret_get("removeBgKey").ok().flatten().unwrap_or_default();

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
        let out_path = format!("{}/nobg_{idx}.png", inv.work_directory.trim_end_matches('/'));
        fs::write(&out_path, &png_bytes).map_err(|e| e.to_string())?;
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{stem}{suffix}.png"),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
    }
    Ok(outputs)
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

fn run_smart_name(
    inv: &PluginInvocation,
    override_base: &str,
    custom_prompt: &str,
    create_copy: bool,
) -> Result<(Vec<PluginOutput>, String, String), String> {
    let base_url = if !override_base.trim().is_empty() {
        override_base.trim().trim_end_matches('/').to_string()
    } else {
        host::setting_get("visionBaseUrl")
            .ok()
            .flatten()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .unwrap_or_else(|| "https://api.openai.com/v1".into())
    };
    let model = host::setting_get("visionModel").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "gpt-4o-mini".into());
    let api_key = host::secret_get("visionApiKey").ok().flatten().unwrap_or_default();

    let mut headers = Map::new();
    headers.insert("Content-Type".into(), json!("application/json"));
    if !api_key.trim().is_empty() {
        headers.insert("Authorization".into(), json!(format!("Bearer {}", api_key.trim())));
    }

    let mut outputs = Vec::new();
    let mut md = String::from("# AI 看图智能命名结果\n\n");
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

        let thumb = host::image_convert_typed(&json!({
            "input": file.effective_path(),
            "format": "Jpg",
            "workSubdir": format!("vision_{idx}"),
            "options": { "resizeMode": "max-edge", "maxEdge": 768, "quality": 80 }
        }))?;
        let thumb_path = if thumb.output_path.is_empty() { file.effective_path().to_string() } else { thumb.output_path };
        let data_url = format!("data:image/jpeg;base64,{}", B64.encode(fs::read(&thumb_path).map_err(|e| e.to_string())?));

        let extra = if custom_prompt.trim().is_empty() { String::new() } else { format!(" 偏好要求：{}", custom_prompt.trim()) };
        let resp = host::http_request(&json!({
            "url": format!("{base_url}/chat/completions"),
            "method": "POST",
            "headers": Value::Object(headers.clone()),
            "body": {
                "model": model,
                "messages": [{
                    "role": "user",
                    "content": [
                        { "type": "text", "text": format!("请识别这张图片，仅返回 JSON：{{\"suggestedName\":\"英文或中文简短文件名不含后缀\",\"title\":\"标题\",\"tags\":[\"标签1\",\"标签2\"],\"description\":\"一句话描述\"}}{extra}") },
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
            let copy_path = format!("{}/named_{idx}.{ext}", inv.work_directory.trim_end_matches('/'));
            fs::copy(file.effective_path(), &copy_path).map_err(|e| e.to_string())?;
            outputs.push(PluginOutput {
                path: copy_path,
                suggested_name: new_name.clone(),
                source_path: Some(file.path.clone()),
                subdirectory: None,
            });
        }

        md.push_str(&format!("### `{name}` → `{new_name}`\n\n- **标签**：{}\n- **描述**：{desc}\n\n", tags.join(" / ")));
        lines.push(format!("{name} → {new_name} | [{}] | {desc}", tags.join(", ")));
    }

    Ok((outputs, md, lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vision_json_and_validates_surface_v2() {
        let raw = "```json\n{\"suggestedName\":\"sunset desktop!\",\"tags\":[\"风景\",\"极简\"],\"description\":\"日落桌面\"}\n```";
        let (slug, desc, tags) = parse_vision_json(raw);
        assert_eq!(slug, "sunset_desktop");
        assert_eq!(desc, "日落桌面");
        assert_eq!(tags, vec!["风景", "极简"]);

        let tmp = std::env::temp_dir().join("mep_ai_img_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let src = tmp.join("pic.png");
        fs::write(&src, b"fakeimg").unwrap();

        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "remove-bg".into(),
            files: vec![PluginFile {
                path: src.to_string_lossy().into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some(src.to_string_lossy().into()),
                file_name: Some("pic.png".into()),
            }],
            work_directory: tmp.to_string_lossy().into(),
            parameters: None,
            culture: "zh-CN".into(),
        };

        let png_b64 = B64.encode(b"\x89PNG\r\n\x1a\n");
        mock_host::with_mock(
            move |op, _| match op {
                "storage.get" => Ok(json!({ "value": "" })),
                "secrets.get" => Ok(json!({ "value": "k" })),
                "image.palette" => Ok(json!({ "colors": ["#264653", "#E9C46A"] })),
                "http.request" => Ok(json!({ "ok": true, "status": 200, "bodyBase64": png_b64 })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
                let issues = validate_surface_v2(&s);
                assert!(issues.is_empty(), "issues: {issues:?}");

                let ev = PluginSurfaceV2EventRequest {
                    surface_version: 2,
                    invocation: inv.clone(),
                    surface_id: "ai-image-v2".into(),
                    action_id: "run_remove_bg".into(),
                    node_id: None,
                    event_type: None,
                    payload: None,
                    data_model: Some(BTreeMap::from([("suffix".into(), json!("_cut"))])),
                    form_values: None,
                };
                let upd = handle_surface_event(&ev).unwrap();
                assert_eq!(upd.patch_data.unwrap()["hasAfter"], json!(true));
            },
        );
        let _ = fs::remove_dir_all(&tmp);
    }
}
