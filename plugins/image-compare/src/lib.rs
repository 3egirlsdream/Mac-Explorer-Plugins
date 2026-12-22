use macexplorer_plugin_sdk::*;
use serde_json::json;
use std::collections::BTreeMap;

export_plugin!(handle);

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    match action {
        "prepare" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| format!("Invalid invocation: {e}"))?;
            let prep = prepare_compare(&inv)?;
            serde_json::to_vec(&prep).map_err(|e| e.to_string())
        }
        "surface_event" => {
            let req: PluginSurfaceV2EventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| format!("Invalid v2 event: {e}"))?;
            let update = handle_surface_event_safe(&req);
            serde_json::to_vec(&update).map_err(|e| e.to_string())
        }
        "execute" => {
            let inv: PluginInvocation =
                serde_json::from_slice(req_bytes).map_err(|e| format!("Invalid invocation: {e}"))?;
            let res = export_comparison_image(&inv, "curtain", 50.0, 50.0)?;
            serde_json::to_vec(&res).map_err(|e| e.to_string())
        }
        _ => Err(format!("Unsupported action: {action}")),
    }
}

fn prepare_compare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    if inv.files.len() != 2 {
        return Err("请选中 2 张图片进行对比。".into());
    }
    let file_a = &inv.files[0];
    let file_b = &inv.files[1];
    let path_a = file_a.effective_path().to_string();
    let path_b = file_b.effective_path().to_string();
    let name_a = file_a.display_name();
    let name_b = file_b.display_name();

    let info_a = host::image_info_typed(&path_a).ok();
    let info_b = host::image_info_typed(&path_b).ok();
    let meta = format_meta(&name_a, info_a.as_ref(), &name_b, info_b.as_ref());

    let label_a = match &info_a {
        Some(i) => format!("A · {}×{}", i.width, i.height),
        None => format!("A · {name_a}"),
    };
    let label_b = match &info_b {
        Some(i) => format!("B · {}×{}", i.width, i.height),
        None => format!("B · {name_b}"),
    };
    let tip_a = match &info_a {
        Some(i) => format!("{name_a} ({}×{})", i.width, i.height),
        None => name_a.clone(),
    };
    let tip_b = match &info_b {
        Some(i) => format!("{name_b} ({}×{})", i.width, i.height),
        None => name_b.clone(),
    };

    let mut data = BTreeMap::new();
    data.insert("mode".into(), json!("curtain"));
    data.insert("opacity".into(), json!(50.0));
    data.insert("split".into(), json!(50.0));
    data.insert("checkerboard".into(), json!(true));
    data.insert("zoom".into(), json!(100.0));
    data.insert("resetSeq".into(), json!(0));
    data.insert("imageA".into(), json!(path_a));
    data.insert("imageB".into(), json!(path_b));
    data.insert("labelA".into(), json!(label_a));
    data.insert("labelB".into(), json!(label_b));
    data.insert("tipA".into(), json!(tip_a));
    data.insert("tipB".into(), json!(tip_b));
    data.insert("metaText".into(), json!(meta));
    data.insert("isBusy".into(), json!(false));
    data.insert("statusText".into(), json!("就绪 · 1-5 切换模式 · R 复位视图"));

    let surface = PluginSurfaceV2Schema::new("image-compare", "图片重叠对比")
        .subtitle(format!("{name_a}  ↔  {name_b}"))
        .icon("compare")
        .presentation("dialog")
        .size(1080, 740)
        .min_size(720, 500)
        .resizable(true)
        .show_title_bar_divider(true)
        .header_actions(vec![
            PluginUiAction::secondary("swap", "交换 A/B"),
        ])
        .footer_keys(Some("metaText"), Some("statusText"), None)
        .data_map(data)
        .send_data_keys(&[
            "mode", "opacity", "split", "zoom", "resetSeq",
            "imageA", "imageB", "labelA", "labelB", "tipA", "tipB", "isBusy",
        ])
        .shortcuts(vec![
            PluginSurfaceShortcut::local("D1", vec![PluginLocalAction::set("mode", json!("curtain"))]),
            PluginSurfaceShortcut::local("D2", vec![PluginLocalAction::set("mode", json!("overlay"))]),
            PluginSurfaceShortcut::local("D3", vec![PluginLocalAction::set("mode", json!("side_by_side"))]),
            PluginSurfaceShortcut::local("D4", vec![PluginLocalAction::set("mode", json!("diff"))]),
            PluginSurfaceShortcut::local("D5", vec![PluginLocalAction::set("mode", json!("flicker"))]),
            PluginSurfaceShortcut::local(
                "r",
                vec![
                    PluginLocalAction::set("zoom", json!(100.0)),
                    PluginLocalAction::set("opacity", json!(50.0)),
                    PluginLocalAction::set("split", json!(50.0)),
                    PluginLocalAction::increment("resetSeq", 1.0),
                    PluginLocalAction::set("statusText", json!("已复位视图")),
                ],
            ),
            PluginSurfaceShortcut::action("s", "swap"),
        ])
        .root(build_compare_tree());

    Ok(PluginPreparation::with_surface_v2(surface))
}

fn build_compare_tree() -> PluginUiV2Node {
    let mode_switcher = ui_v2::segmented(
        vec![
            ui_option("curtain", "左右拉帘"),
            ui_option("overlay", "透明叠加"),
            ui_option("side_by_side", "并排对比"),
            ui_option("diff", "像素差值"),
            ui_option("flicker", "闪烁对比"),
        ],
        "mode",
    )
    .id("mode_switch")
    .shrink(0.0);

    let opacity_controls = ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::text_variant("透明度", "muted").shrink(0.0),
            ui_v2::slider(0.0, 100.0, 1.0, "opacity")
                .id("opacity_slider")
                .width(132.0),
            ui_v2::badge("", "accent")
                .width(46.0)
                .shrink(0.0)
                .bind(
                    "text",
                    PluginUiV2Binding::expr("concat(string(round(opacity)), '%')"),
                ),
        ],
    )
    .visible(PluginUiV2Binding::equals("mode", json!("overlay")));

    let split_controls = ui_v2::flex_row(
        8.0,
        vec![
            ui_v2::text_variant("分界线", "muted").shrink(0.0),
            ui_v2::slider(0.0, 100.0, 0.5, "split")
                .id("split_slider")
                .width(132.0),
            ui_v2::badge("", "accent")
                .width(46.0)
                .shrink(0.0)
                .bind(
                    "text",
                    PluginUiV2Binding::expr("concat(string(round(split)), '%')"),
                ),
        ],
    )
    .visible(PluginUiV2Binding::equals("mode", json!("curtain")));

    let inline_actions = ui_v2::flex_row(
        6.0,
        vec![
            ui_v2::toggle("透明格", "checkerboard")
                .id("checker_toggle")
                .shrink(0.0),
            ui_v2::badge("", "neutral")
                .width(52.0)
                .shrink(0.0)
                .tooltip("滚轮缩放 · 拖拽平移 · R 复位视图")
                .bind(
                    "text",
                    PluginUiV2Binding::expr("concat(string(round(zoom)), '%')"),
                ),
            ui_v2::local_button(
                "复位",
                "ghost",
                vec![
                    PluginLocalAction::set("zoom", json!(100.0)),
                    PluginLocalAction::set("opacity", json!(50.0)),
                    PluginLocalAction::set("split", json!(50.0)),
                    PluginLocalAction::increment("resetSeq", 1.0),
                    PluginLocalAction::set("statusText", json!("已本地复位视图")),
                ],
            )
            .id("local_reset_btn")
            .shrink(0.0)
            .tooltip("零 IPC 立即复位缩放与分界线"),
            ui_v2::button("导出对比图", "primary", "export")
                .id("export_btn")
                .shrink(0.0)
                .bind(
                    "label",
                    PluginUiV2Binding::expr("isBusy ? '导出中…' : '导出对比图'"),
                )
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在合成对比图…")),
                    ],
                ),
        ],
    );

    let control_bar = ui_v2::pane_header(vec![ui_v2::flex_row(
        12.0,
        vec![
            mode_switcher,
            ui_v2::flex_row(12.0, vec![opacity_controls, split_controls]).grow(1.0),
            inline_actions,
        ],
    )
    .justify("space-between")])
    .padding("14,8");

    let curtain_stage = ui_v2::overlay(vec![
        ui_v2::image("contain")
            .prop("percent", json!(true))
            .bind("path", PluginUiV2Binding::path("imageA"))
            .bind("clipRight", PluginUiV2Binding::path("split"))
            .bind("checkerboard", PluginUiV2Binding::path("checkerboard")),
        ui_v2::image("contain")
            .prop("percent", json!(true))
            .bind("path", PluginUiV2Binding::path("imageB"))
            .bind("clipLeft", PluginUiV2Binding::path("split"))
            .bind("checkerboard", PluginUiV2Binding::path("checkerboard")),
        ui_v2::compare_slider("split", true).id("curtain_handle"),
    ])
    .visible(PluginUiV2Binding::equals("mode", json!("curtain")));

    let overlay_stage = ui_v2::overlay(vec![
        ui_v2::image("contain")
            .bind("path", PluginUiV2Binding::path("imageA"))
            .bind("checkerboard", PluginUiV2Binding::path("checkerboard")),
        ui_v2::image("contain")
            .prop("percent", json!(true))
            .bind("path", PluginUiV2Binding::path("imageB"))
            .bind("opacity", PluginUiV2Binding::path("opacity")),
    ])
    .visible(PluginUiV2Binding::equals("mode", json!("overlay")));

    let side_stage = ui_v2::flex_row(
        10.0,
        vec![
            ui_v2::image("contain")
                .grow(1.0)
                .bind("path", PluginUiV2Binding::path("imageA"))
                .bind("checkerboard", PluginUiV2Binding::path("checkerboard")),
            ui_v2::image("contain")
                .grow(1.0)
                .bind("path", PluginUiV2Binding::path("imageB"))
                .bind("checkerboard", PluginUiV2Binding::path("checkerboard")),
        ],
    )
    .align_items("stretch")
    .visible(PluginUiV2Binding::equals("mode", json!("side_by_side")));

    let diff_stage = ui_v2::image("contain")
        .visible(PluginUiV2Binding::equals("mode", json!("diff")))
        .bind("path", PluginUiV2Binding::path("imageA"))
        .bind("blendDifferencePath", PluginUiV2Binding::path("imageB"));

    let flicker_stage = ui_v2::overlay(vec![
        ui_v2::image("contain")
            .bind("path", PluginUiV2Binding::path("imageA"))
            .bind("checkerboard", PluginUiV2Binding::path("checkerboard")),
        ui_v2::image("contain")
            .prop("flickerMs", json!(480))
            .bind("path", PluginUiV2Binding::path("imageB"))
            .bind("flicker", PluginUiV2Binding::equals("mode", json!("flicker"))),
    ])
    .visible(PluginUiV2Binding::equals("mode", json!("flicker")));

    let zoom_vp = ui_v2::zoom_viewport(
        "zoom",
        "resetSeq",
        vec![
            curtain_stage,
            overlay_stage,
            side_stage,
            diff_stage,
            flicker_stage,
        ],
    )
    .id("zoom_vp");

    let stage = ui_v2::overlay(vec![
        zoom_vp,
        ui_v2::badge("", "neutral")
            .variant("overlay")
            .align_h("left")
            .align_v("top")
            .margin("12,12,0,0")
            .max_width(260.0)
            .bind("text", PluginUiV2Binding::path("labelA"))
            .bind("tooltip", PluginUiV2Binding::path("tipA")),
        ui_v2::badge("", "accent")
            .variant("overlay")
            .align_h("right")
            .align_v("top")
            .margin("0,12,12,0")
            .max_width(260.0)
            .bind("text", PluginUiV2Binding::path("labelB"))
            .bind("tooltip", PluginUiV2Binding::path("tipB")),
    ])
    .bg("SurfaceMutedBrush")
    .radius(10.0)
    .margin("12,10,12,12")
    .clip(true)
    .grow(1.0);

    ui_v2::pane(vec![ui_v2::flex_col(0.0, vec![control_bar, stage])])
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("statusText", json!(format!("导出失败：{err}")))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    match req.action_id.as_str() {
        "swap" => {
            let a = req.data_str("imageA").unwrap_or("").to_string();
            let b = req.data_str("imageB").unwrap_or("").to_string();
            let la = req.data_str("labelA").unwrap_or("A").to_string();
            let lb = req.data_str("labelB").unwrap_or("B").to_string();
            let ta = req.data_str("tipA").unwrap_or("").to_string();
            let tb = req.data_str("tipB").unwrap_or("").to_string();
            Ok(SurfaceV2Patch::new()
                .set("imageA", json!(b))
                .set("imageB", json!(a))
                .set("labelA", json!(lb.replacen("B ·", "A ·", 1)))
                .set("labelB", json!(la.replacen("A ·", "B ·", 1)))
                .set("tipA", json!(tb))
                .set("tipB", json!(ta))
                .set("statusText", json!("已交换 A / B 图层"))
                .toast("已交换 A / B 图层顺序", "success")
                .build())
        }
        "reset_view" => {
            let next_seq = req.data_f64("resetSeq").unwrap_or(0.0) as i64 + 1;
            Ok(SurfaceV2Patch::new()
                .set("zoom", json!(100.0))
                .set("opacity", json!(50.0))
                .set("split", json!(50.0))
                .set("resetSeq", json!(next_seq))
                .set("statusText", json!("已复位视图"))
                .build())
        }
        "export" => {
            let mode = req.data_str("mode").unwrap_or("curtain");
            let opacity = req.data_f64("opacity").unwrap_or(50.0);
            let split = req.data_f64("split").unwrap_or(50.0);
            let res = export_comparison_image(&req.invocation, mode, opacity, split)?;
            let name = res
                .outputs
                .first()
                .map(|o| o.suggested_name.clone())
                .unwrap_or_else(|| "compare.png".into());
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("statusText", json!(format!("已导出：{name}")))
                .toast(format!("已生成对比图：{name}"), "success")
                .result(res, false)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn export_comparison_image(
    inv: &PluginInvocation,
    mode: &str,
    opacity_pct: f64,
    split_pct: f64,
) -> Result<PluginResult, String> {
    if inv.files.len() < 2 {
        return Err("需要 2 张图片才能导出对比图。".into());
    }
    let path_a = inv.files[0].effective_path();
    let path_b = inv.files[1].effective_path();
    let info_a = host::image_info_typed(path_a).unwrap_or(ImageInfo {
        width: 1200,
        height: 800,
    });
    let info_b = host::image_info_typed(path_b).unwrap_or(ImageInfo {
        width: info_a.width,
        height: info_a.height,
    });
    let w = info_a.width.max(info_b.width).clamp(1, 4096);
    let h = info_a.height.max(info_b.height).clamp(1, 4096);

    let layers = if mode == "side_by_side" {
        json!([
            { "type": "image", "path": path_a, "x": 0, "y": 0, "width": w, "height": h, "fit": "contain" },
            { "type": "image", "path": path_b, "x": w + 12, "y": 0, "width": w, "height": h, "fit": "contain" }
        ])
    } else if mode == "overlay" {
        let op = (opacity_pct / 100.0).clamp(0.0, 1.0);
        json!([
            { "type": "image", "path": path_a, "x": 0, "y": 0, "width": w, "height": h, "fit": "contain" },
            { "type": "image", "path": path_b, "x": 0, "y": 0, "width": w, "height": h, "fit": "contain", "opacity": op }
        ])
    } else {
        let split_x = ((w as f64) * (split_pct / 100.0).clamp(0.0, 1.0)).round() as i32;
        json!([
            { "type": "image", "path": path_a, "x": 0, "y": 0, "width": w, "height": h, "fit": "contain",
              "clipRect": { "x": 0, "y": 0, "width": split_x, "height": h } },
            { "type": "image", "path": path_b, "x": 0, "y": 0, "width": w, "height": h, "fit": "contain",
              "clipRect": { "x": split_x, "y": 0, "width": (w - split_x).max(0), "height": h } },
            { "type": "line", "x1": split_x, "y1": 0, "x2": split_x, "y2": h, "strokeWidth": 2, "color": "#FFFFFFFF" }
        ])
    };

    let canvas_w = if mode == "side_by_side" { w * 2 + 12 } else { w };
    let out_path = "/work/image-compare.png";
    host::canvas_render_typed(&json!({
        "width": canvas_w,
        "height": h,
        "backgroundColor": "#FF1E1E22",
        "format": "png",
        "output": out_path,
        "layers": layers
    }))?;

    let stem = inv.files[0]
        .display_name()
        .rsplit_once('.')
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|| "compare".into());

    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path.into(),
            suggested_name: format!("{stem}-compare.png"),
            source_path: Some(path_a.into()),
            subdirectory: None,
        }],
        warnings: vec![],
        modified_paths: vec![],
        clipboard_text: None,
        notification: Some("对比图已导出".into()),
        result_view: None,
    })
}

fn format_meta(
    name_a: &str,
    info_a: Option<&ImageInfo>,
    name_b: &str,
    info_b: Option<&ImageInfo>,
) -> String {
    let dim_a = info_a
        .map(|i| format!("{}×{}", i.width, i.height))
        .unwrap_or_else(|| "未知尺寸".into());
    let dim_b = info_b
        .map(|i| format!("{}×{}", i.width, i.height))
        .unwrap_or_else(|| "未知尺寸".into());
    let diff_hint = match (info_a, info_b) {
        (Some(a), Some(b)) if a.width == b.width && a.height == b.height => "尺寸完全一致",
        (Some(_), Some(_)) => "尺寸不同（已自适应对齐）",
        _ => "",
    };
    if diff_hint.is_empty() {
        format!("A: {name_a} ({dim_a})  ·  B: {name_b} ({dim_b})")
    } else {
        format!("A: {name_a} ({dim_a})  ·  B: {name_b} ({dim_b})  ·  {diff_hint}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_files_inv() -> PluginInvocation {
        PluginInvocation {
            invocation_id: "1".into(),
            command_id: "compare".into(),
            files: vec![
                PluginFile {
                    path: "/in/0/before.png".into(),
                    source: "local".into(),
                    is_directory: false,
                    virtual_path: Some("/in/0/before.png".into()),
                    file_name: Some("before.png".into()),
                },
                PluginFile {
                    path: "/in/1/after.png".into(),
                    source: "local".into(),
                    is_directory: false,
                    virtual_path: Some("/in/1/after.png".into()),
                    file_name: Some("after.png".into()),
                },
            ],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        }
    }

    #[test]
    fn prepare_builds_surface_v2_with_shortcuts_flex_and_expr() {
        let prep = mock_host::with_mock(
            |op, _| match op {
                "image.info" => Ok(json!({ "width": 1920, "height": 1080 })),
                _ => Err(format!("unexpected {op}")),
            },
            || prepare_compare(&two_files_inv()).unwrap(),
        );
        let surface = prep.surface_v2.expect("surface_v2");
        assert!(validate_surface_v2(&surface).is_empty(), "issues: {:?}", validate_surface_v2(&surface));
        assert_eq!(surface.a2_ui_version, 2);
        assert_eq!(surface.presentation, "dialog");
        assert_eq!(surface.surface_id, "image-compare");
        let shortcuts = surface.shortcuts.as_ref().unwrap();
        assert_eq!(shortcuts.len(), 7);
        assert_eq!(shortcuts[0].key, "D1");
        assert_eq!(shortcuts[4].key, "D5");
        assert!(surface.send_data_keys.is_some());
        let dm = surface.data_model.unwrap();
        assert_eq!(dm["mode"], "curtain");
        assert!(dm["metaText"].as_str().unwrap().contains("1920×1080"));
        assert!(dm["metaText"].as_str().unwrap().contains("尺寸完全一致"));
        let json_tree = serde_json::to_string(&surface.root).unwrap();
        assert!(json_tree.contains("zoom_viewport"));
        assert!(json_tree.contains("compare_slider"));
        assert!(json_tree.contains("localOn"));
        assert!(!json_tree.contains("noop_reset"));
        assert!(json_tree.contains("expr"));
    }

    #[test]
    fn swap_and_export_error_events_patch_v2_state_cleanly() {
        let mut dm = BTreeMap::new();
        dm.insert("imageA".into(), json!("/in/0/a.png"));
        dm.insert("imageB".into(), json!("/in/1/b.png"));
        dm.insert("labelA".into(), json!("A · a.png"));
        dm.insert("labelB".into(), json!("B · b.png"));
        let upd = handle_surface_event_safe(&PluginSurfaceV2EventRequest {
            surface_version: A2UI_VERSION,
            invocation: two_files_inv(),
            surface_id: "image-compare".into(),
            action_id: "swap".into(),
            node_id: None,
            event_type: Some("header_action".into()),
            payload: None,
            data_model: Some(dm),
            form_values: None,
        });
        assert!(upd.replace_root.is_none());
        let patch = upd.patch_data.unwrap();
        assert_eq!(patch["imageA"], json!("/in/1/b.png"));
        assert_eq!(patch["imageB"], json!("/in/0/a.png"));

        let err_upd = mock_host::with_mock(
            |op, _| match op {
                "image.info" => Ok(json!({ "width": 800, "height": 600 })),
                "canvas.render" => Err("mock render failure".into()),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                handle_surface_event_safe(&PluginSurfaceV2EventRequest {
                    surface_version: A2UI_VERSION,
                    invocation: two_files_inv(),
                    surface_id: "image-compare".into(),
                    action_id: "export".into(),
                    node_id: Some("export_btn".into()),
                    event_type: Some("click".into()),
                    payload: None,
                    data_model: Some(BTreeMap::from([("isBusy".into(), json!(true))])),
                    form_values: None,
                })
            },
        );
        assert_eq!(err_upd.patch_data.unwrap()["isBusy"], json!(false));
    }
}
