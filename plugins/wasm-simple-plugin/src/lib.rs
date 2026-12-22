use macexplorer_plugin_sdk::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;

export_plugin!(handle);

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "prepare" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| format!("Invalid invocation: {e}"))?;
            serde_json::to_vec(&prepare(&inv)?).map_err(|e| e.to_string())
        }
        "surface_event" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| format!("Invalid surface_v2 event: {e}"))?;
            serde_json::to_vec(&handle_surface_event_safe(&req)).map_err(|e| e.to_string())
        }
        "execute" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| format!("Invalid invocation: {e}"))?;
            serde_json::to_vec(&execute(&inv)?).map_err(|e| e.to_string())
        }
        _ => Err(format!("Unsupported action: {action}")),
    }
}

fn display_name(file: &PluginFile) -> String {
    file.display_name()
}

fn query_capabilities_summary() -> (String, String) {
    match host::capabilities() {
        Ok(caps) => (
            format!("API v{} · A2UI v{}", caps.api_version, caps.a2_ui_version),
            format!(
                "宿主支持 **{}** 个组件、**{}** 个绑定操作、**{}** 个本地动作、**{}** 个节点补丁与 **{}** 项画布特性。",
                caps.components.len(),
                caps.binding_ops.len(),
                caps.local_action_ops.len(),
                caps.patch_ops.len(),
                caps.canvas_features.len()
            ),
        ),
        Err(err) => (
            "能力探测回退".to_string(),
            format!("未能读取宿主 `host.capabilities`：{err}（已按 API v4 兼容模式渲染）。"),
        ),
    }
}

fn preview_output_name(file_name: &str, suffix: &str) -> String {
    let (stem, ext) = match file_name.rfind('.') {
        Some(i) if i > 0 => (&file_name[..i], &file_name[i..]),
        _ => (file_name, ".txt"),
    };
    format!("{stem}{suffix}{ext}")
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    if inv.command_id != "copy-text" {
        return Ok(PluginPreparation::default());
    }

    let (cap_badge, cap_md) = query_capabilities_summary();
    let sample_name = inv
        .files
        .first()
        .map(display_name)
        .unwrap_or_else(|| "notes.txt".to_string());
    let file_count = inv.files.len();
    let preview_lines: Vec<String> = inv
        .files
        .iter()
        .take(4)
        .map(|f| {
            let name = display_name(f);
            format!("{name} -> {}", preview_output_name(&name, "_copy"))
        })
        .collect();
    let preview_code = if preview_lines.is_empty() {
        "example.txt -> example_copy.txt".to_string()
    } else {
        preview_lines.join("\n")
    };

    let mut dm = BTreeMap::new();
    dm.insert("suffix".into(), json!("_copy"));
    dm.insert("uppercase".into(), json!(false));
    dm.insert("headerFilePath".into(), json!(""));
    dm.insert("capBadge".into(), json!(cap_badge));
    dm.insert("summaryMarkdown".into(), json!(format!(
        "已选中 **{file_count}** 个文本文件（示例：`{sample_name}`）。\n\n{cap_md}"
    )));
    dm.insert("previewCode".into(), json!(preview_code));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("progressPct".into(), json!(0.0));
    dm.insert("statusText".into(), json!("就绪"));
    dm.insert("errorText".into(), json!(""));
    dm.insert("hasError".into(), json!(false));

    let surface = PluginSurfaceV2Schema::new("copy-text-v2", "生成文本副本")
        .subtitle(format!("{file_count} 个文件 · API v4 / A2UI v2"))
        .icon("document")
        .presentation("dialog")
        .size(520, 440)
        .min_size(460, 360)
        .max_size(680, 900)
        .size_to_content("height")
        .resizable(false)
        .content_padding("16")
        .data_map(dm)
        .send_data_keys(&["suffix", "uppercase", "headerFilePath", "isBusy"])
        .shortcut(PluginSurfaceShortcut::local_and_action(
            "Enter",
            vec![
                PluginLocalAction::set("isBusy", json!(true)),
                PluginLocalAction::set("statusText", json!("正在生成副本…")),
                PluginLocalAction::set("hasError", json!(false)),
            ],
            "run_copy",
        ))
        .root(build_copy_surface_tree());

    Ok(PluginPreparation::with_surface_v2(surface))
}

fn build_copy_surface_tree() -> PluginUiV2Node {
    let header_row = ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::text_variant("参数配置", "section").grow(1.0),
            ui_v2::badge_chip("", Some("code"))
                .bind("text", PluginUiV2Binding::path("capBadge"))
                .shrink(0.0),
        ],
    );

    let summary_md = ui_v2::markdown("summaryMarkdown")
        .id("cap_summary_md");

    let suffix_input = ui_v2::flex_row(
        10.0,
        vec![
            ui_v2::text_variant("文件名后缀", "muted").width(92.0).shrink(0.0),
            ui_v2::text_input("例如：_copy", "suffix")
                .id("suffix_input")
                .grow(1.0)
                .on("change", "preview_names"),
        ],
    );

    let uppercase_check = ui_v2::checkbox("将英文字母转为大写", "uppercase")
        .id("uppercase_checkbox");

    let template_picker = ui_v2::flex_row(
        10.0,
        vec![
            ui_v2::text_variant("附加页眉文件", "muted").width(92.0).shrink(0.0),
            ui_v2::file_picker("file", "选择…", "headerFilePath")
                .id("header_file_picker")
                .accept_extensions(&[".txt", ".md"])
                .grow(1.0),
        ],
    );

    let preview_block = ui_v2::code_block("previewCode", "text")
        .id("output_preview_code")
        .max_height(110.0);

    let busy_row = ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::progress_ring(14.0, true).shrink(0.0),
            ui_v2::progress_bar(Some("progressPct"), false).grow(1.0),
            ui_v2::text_variant("", "caption")
                .shrink(0.0)
                .bind("text", PluginUiV2Binding::path("statusText")),
        ],
    )
    .visible(PluginUiV2Binding::path("isBusy"));

    let error_banner = ui_v2::banner("danger", "生成失败", "")
        .bind("message", PluginUiV2Binding::path("errorText"))
        .visible(PluginUiV2Binding::path("hasError"));

    let submit_btn = ui_v2::button("生成副本", "primary", "run_copy")
        .id("submit_copy_btn")
        .shrink(0.0)
        .bind(
            "label",
            PluginUiV2Binding::expr("isBusy ? '生成中…' : '生成副本'"),
        )
        .enabled(PluginUiV2Binding::path("isBusy").not())
        .local_on(
            "click",
            vec![
                PluginLocalAction::set("isBusy", json!(true)),
                PluginLocalAction::set("statusText", json!("正在生成副本…")),
                PluginLocalAction::set("progressPct", json!(20.0)),
                PluginLocalAction::set("hasError", json!(false)),
            ],
        );

    let cancel_btn = ui_v2::button("取消", "secondary", "cancel_dialog")
        .id("cancel_copy_btn")
        .shrink(0.0);

    let footer = ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::text_variant("", "caption")
                .grow(1.0)
                .bind("text", PluginUiV2Binding::path("statusText")),
            cancel_btn,
            submit_btn,
        ],
    );

    ui_v2::flex_col(
        10.0,
        vec![
            header_row,
            ui_v2::card("10", vec![summary_md]).bg("SurfaceMutedBrush").radius(8.0),
            ui_v2::card(
                "12",
                vec![
                    ui_v2::flex_col(
                        10.0,
                        vec![suffix_input, uppercase_check, template_picker],
                    ),
                ],
            )
            .radius(8.0),
            ui_v2::flex_col(
                4.0,
                vec![
                    ui_v2::text_variant("输出文件名预览", "caption"),
                    preview_block,
                ],
            ),
            busy_row,
            error_banner,
            ui_v2::divider(false),
            footer,
        ],
    )
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("progressPct", json!(0.0))
            .set("statusText", json!("生成失败"))
            .set("errorText", json!(err))
            .set("hasError", json!(true))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    match req.action_id.as_str() {
        "preview_names" => {
            let suffix = req
                .payload_str("value")
                .or_else(|| req.data_str("suffix"))
                .filter(|s| !s.is_empty())
                .unwrap_or("_copy");
            let lines: Vec<String> = req
                .invocation
                .files
                .iter()
                .take(4)
                .map(|f| {
                    let name = display_name(f);
                    format!("{name} -> {}", preview_output_name(&name, suffix))
                })
                .collect();
            let preview = if lines.is_empty() {
                format!("example.txt -> example{suffix}.txt")
            } else {
                lines.join("\n")
            };
            Ok(SurfaceV2Patch::new()
                .set("previewCode", json!(preview))
                .build())
        }
        "cancel_dialog" => Ok(PluginSurfaceV2Update {
            a2_ui_version: A2UI_VERSION,
            completed: true,
            ..Default::default()
        }),
        "run_copy" => {
            let suffix = req
                .data_str("suffix")
                .filter(|s| !s.is_empty())
                .unwrap_or("_copy");
            let uppercase = req.data_bool("uppercase").unwrap_or(false);
            let mut params = req.invocation.parameters.clone().unwrap_or_default();
            params.insert("suffix".into(), json!(suffix));
            params.insert("uppercase".into(), json!(uppercase));
            let mut inv = req.invocation.clone();
            inv.parameters = Some(params);

            let res = execute_copy(&inv)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("progressPct", json!(100.0))
                .set("statusText", json!(format!("已生成 {} 个副本", res.outputs.len())))
                .set("hasError", json!(false))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    match inv.command_id.as_str() {
        "copy-text" => execute_copy(inv),
        "sha256" => execute_sha256(inv),
        "pack-folder" => execute_pack_folder(inv),
        other => Err(format!("未知命令：{other}")),
    }
}

fn execute_copy(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let suffix = inv
        .param_str("suffix")
        .filter(|s| !s.is_empty())
        .unwrap_or("_copy");
    let uppercase = inv.param_bool("uppercase").unwrap_or(false);

    let mut outputs = Vec::new();
    for (idx, file) in inv.files.iter().enumerate() {
        let name = display_name(file);
        report_progress(&PluginProgress {
            message: format!("正在处理 {name}"),
            percent: Some((idx as f64) * 100.0 / (inv.files.len().max(1) as f64)),
            show_in_task_panel: inv.files.len() > 1,
            task_title: None,
        });
        let content = fs::read_to_string(file.effective_path())
            .map_err(|e| format!("读取失败 {name}: {e}"))?;
        let out_content = if uppercase {
            content.to_uppercase()
        } else {
            content
        };
        let out_dir = format!("/work/{idx}");
        fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
        let out_path = format!("{out_dir}/copy.txt");
        fs::write(&out_path, out_content).map_err(|e| e.to_string())?;

        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: preview_output_name(&name, suffix),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
    }
    Ok(PluginResult {
        outputs,
        ..Default::default()
    })
}

fn execute_sha256(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let mut items = Vec::new();
    let mut lines = Vec::new();
    for file in &inv.files {
        let name = display_name(file);
        let hex = host::hash_file("sha256", file.effective_path())?;
        lines.push(format!("{hex}  {name}"));
        items.push(PluginResultItem {
            label: name,
            value: hex,
            copyable: true,
        });
    }
    let summary_text = lines.join("\n");
    Ok(PluginResult {
        clipboard_text: if items.len() == 1 {
            Some(items[0].value.clone())
        } else {
            Some(summary_text.clone())
        },
        notification: Some(format!("已计算 {} 个文件的 SHA-256 并复制到剪贴板", items.len())),
        result_view: Some(PluginResultViewSchema {
            title: "SHA-256 校验结果".to_string(),
            summary: Some("结果已自动复制到剪贴板，可点击单行复制。".to_string()),
            items,
            copy_all_text: Some(summary_text),
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn execute_pack_folder(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let mut outputs = Vec::new();
    for (idx, folder) in inv.files.iter().enumerate() {
        let name = display_name(folder);
        let out_path = format!("/work/{idx}/{name}.zip");
        host::zip_create(&[folder.effective_path()], &out_path)?;
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{name}.zip"),
            source_path: Some(folder.path.clone()),
            subdirectory: None,
        });
    }
    Ok(PluginResult {
        outputs,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_inv() -> PluginInvocation {
        PluginInvocation {
            invocation_id: "inv-1".into(),
            command_id: "copy-text".into(),
            files: vec![PluginFile {
                path: "/in/0/readme.md".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/readme.md".into()),
                file_name: Some("readme.md".into()),
            }],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        }
    }

    #[test]
    fn prepare_returns_size_to_content_surface_v2_with_capabilities() {
        let prep = mock_host::with_mock(
            |op, _| match op {
                "host.capabilities" => Ok(mock_host::default_capabilities_json()),
                _ => Err(format!("unexpected {op}")),
            },
            || prepare(&sample_inv()).unwrap(),
        );
        let s = prep.surface_v2.expect("surface_v2");
        assert!(validate_surface_v2(&s).is_empty(), "issues: {:?}", validate_surface_v2(&s));
        assert_eq!(s.a2_ui_version, 2);
        assert_eq!(s.size_to_content, "height");
        let dm = s.data_model.unwrap();
        assert_eq!(dm["capBadge"], "API v4 · A2UI v2");
        let tree_json = serde_json::to_string(&s.root).unwrap();
        assert!(tree_json.contains("markdown"));
        assert!(tree_json.contains("code_block"));
        assert!(tree_json.contains("checkbox"));
        assert!(tree_json.contains("file_picker"));
        assert!(tree_json.contains("progress"));
        assert!(tree_json.contains("localOn"));
    }

    #[test]
    fn surface_event_updates_preview_and_resets_busy_on_error() {
        let mut dm = BTreeMap::new();
        dm.insert("suffix".into(), json!("_bak"));
        let preview_upd = handle_surface_event_safe(&PluginSurfaceV2EventRequest {
            surface_version: A2UI_VERSION,
            invocation: sample_inv(),
            surface_id: "copy-text-v2".into(),
            action_id: "preview_names".into(),
            node_id: Some("suffix_input".into()),
            event_type: Some("change".into()),
            payload: Some(BTreeMap::from([("value".into(), json!("_v2"))])),
            data_model: Some(dm),
            form_values: None,
        });
        assert_eq!(
            preview_upd.patch_data.unwrap()["previewCode"],
            json!("readme.md -> readme_v2.md")
        );

        // Non-existent input path triggers Err branch and resets isBusy to false.
        let err_upd = handle_surface_event_safe(&PluginSurfaceV2EventRequest {
            surface_version: A2UI_VERSION,
            invocation: sample_inv(),
            surface_id: "copy-text-v2".into(),
            action_id: "run_copy".into(),
            node_id: Some("submit_copy_btn".into()),
            event_type: Some("click".into()),
            payload: None,
            data_model: Some(BTreeMap::from([("isBusy".into(), json!(true))])),
            form_values: None,
        });
        let patch = err_upd.patch_data.unwrap();
        assert_eq!(patch["isBusy"], json!(false));
        assert_eq!(patch["hasError"], json!(true));
    }
}
