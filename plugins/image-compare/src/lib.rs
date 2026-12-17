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
            let req: PluginSurfaceEventRequest =
                serde_json::from_slice(req_bytes).map_err(|e| format!("Invalid event: {e}"))?;
            let update = handle_surface_event(&req)?;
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

    let surface = PluginSurfaceSchema {
        surface_id: "image-compare".into(),
        title: "图片重叠对比".into(),
        subtitle: Some(format!("{name_a}  ↔  {name_b}")),
        icon: Some("compare".into()),
        presentation: "dialog".into(),
        width: 1080,
        height: 740,
        resizable: true,
        refresh_interval_seconds: 0,
        header_actions: vec![
            PluginUiAction {
                id: "swap".into(),
                label: "交换 A/B".into(),
                style: "secondary".into(),
                enabled: true,
                payload: None,
            },
            PluginUiAction {
                id: "reset_view".into(),
                label: "复位视图".into(),
                style: "ghost".into(),
                enabled: true,
                payload: None,
            },
            PluginUiAction {
                id: "export".into(),
                label: "导出对比图".into(),
                style: "primary".into(),
                enabled: true,
                payload: None,
            },
        ],
        status_text: None,
        data_model: Some(data),
        root: Some(build_compare_tree()),
        ..Default::default()
    };

    Ok(PluginPreparation::with_surface(surface))
}

fn build_compare_tree() -> PluginUiNode {
    let mode_switcher = ui::segmented(
        vec![
            ui_option("curtain", "左右拉帘"),
            ui_option("overlay", "透明叠加"),
            ui_option("side_by_side", "并排对比"),
            ui_option("diff", "像素差值"),
            ui_option("flicker", "闪烁对比"),
        ],
        "mode",
    )
    .id("mode_switch");

    let opacity_controls = ui::row(
        8.0,
        vec![
            ui::text_variant("透明度", "muted"),
            ui::slider(0.0, 100.0, 1.0, "opacity")
                .id("opacity_slider")
                .width(140.0),
            ui::badge("", "accent")
                .width(46.0)
                .bind("text", PluginUiBinding::formatted("opacity", "{0:0}%")),
        ],
    )
    .align_v("center")
    .visible(PluginUiBinding::equals("mode", json!("overlay")));

    let split_controls = ui::row(
        8.0,
        vec![
            ui::text_variant("分界线", "muted"),
            ui::slider(0.0, 100.0, 0.5, "split")
                .id("split_slider")
                .width(140.0),
            ui::badge("", "accent")
                .width(46.0)
                .bind("text", PluginUiBinding::formatted("split", "{0:0}%")),
        ],
    )
    .align_v("center")
    .visible(PluginUiBinding::equals("mode", json!("curtain")));

    let right_controls = ui::row(
        10.0,
        vec![
            ui::toggle("透明格", "checkerboard").id("checker_toggle"),
            ui::badge("", "neutral")
                .width(52.0)
                .tooltip("滚轮缩放 · 拖拽平移 · 双击画布复位")
                .bind("text", PluginUiBinding::formatted("zoom", "{0:0}%")),
        ],
    )
    .align_v("center");

    let control_bar = ui::pane_header(vec![ui::grid(
        Some("Auto,*,Auto"),
        None,
        vec![
            mode_switcher.col(0),
            ui::row(12.0, vec![opacity_controls, split_controls])
                .col(1)
                .align_v("center")
                .margin("6,0,0,0"),
            right_controls.col(2),
        ],
    )
    .col_spacing(16.0)])
    .padding("14,8");

    let curtain_stage = ui::overlay(vec![
        ui::image("contain")
            .prop("percent", json!(true))
            .bind("path", PluginUiBinding::path("imageA"))
            .bind("clipRight", PluginUiBinding::path("split"))
            .bind("checkerboard", PluginUiBinding::path("checkerboard")),
        ui::image("contain")
            .prop("percent", json!(true))
            .bind("path", PluginUiBinding::path("imageB"))
            .bind("clipLeft", PluginUiBinding::path("split"))
            .bind("checkerboard", PluginUiBinding::path("checkerboard")),
        ui::compare_slider("split", true).id("curtain_handle"),
    ])
    .visible(PluginUiBinding::equals("mode", json!("curtain")));

    let overlay_stage = ui::overlay(vec![
        ui::image("contain")
            .bind("path", PluginUiBinding::path("imageA"))
            .bind("checkerboard", PluginUiBinding::path("checkerboard")),
        ui::image("contain")
            .prop("percent", json!(true))
            .bind("path", PluginUiBinding::path("imageB"))
            .bind("opacity", PluginUiBinding::path("opacity")),
    ])
    .visible(PluginUiBinding::equals("mode", json!("overlay")));

    let side_stage = ui::grid(
        Some("*,*"),
        None,
        vec![
            ui::image("contain")
                .col(0)
                .bind("path", PluginUiBinding::path("imageA"))
                .bind("checkerboard", PluginUiBinding::path("checkerboard")),
            ui::image("contain")
                .col(1)
                .bind("path", PluginUiBinding::path("imageB"))
                .bind("checkerboard", PluginUiBinding::path("checkerboard")),
        ],
    )
    .col_spacing(10.0)
    .visible(PluginUiBinding::equals("mode", json!("side_by_side")));

    let diff_stage = ui::image("contain")
        .visible(PluginUiBinding::equals("mode", json!("diff")))
        .bind("path", PluginUiBinding::path("imageA"))
        .bind("blendDifferencePath", PluginUiBinding::path("imageB"));

    let flicker_stage = ui::overlay(vec![
        ui::image("contain")
            .bind("path", PluginUiBinding::path("imageA"))
            .bind("checkerboard", PluginUiBinding::path("checkerboard")),
        ui::image("contain")
            .prop("flickerMs", json!(480))
            .bind("path", PluginUiBinding::path("imageB"))
            .bind("flicker", PluginUiBinding::equals("mode", json!("flicker"))),
    ])
    .visible(PluginUiBinding::equals("mode", json!("flicker")));

    let stage = ui::overlay(vec![
        ui::zoom_viewport(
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
        .id("zoom_vp"),
        ui::badge("", "neutral")
            .variant("overlay")
            .align_h("left")
            .align_v("top")
            .margin("12,12,0,0")
            .prop("maxWidth", json!(260))
            .bind("text", PluginUiBinding::path("labelA"))
            .bind("tooltip", PluginUiBinding::path("tipA")),
        ui::badge("", "accent")
            .variant("overlay")
            .align_h("right")
            .align_v("top")
            .margin("0,12,12,0")
            .prop("maxWidth", json!(260))
            .bind("text", PluginUiBinding::path("labelB"))
            .bind("tooltip", PluginUiBinding::path("tipB")),
    ])
    .prop("background", json!("SurfaceMutedBrush"))
    .prop("cornerRadius", json!(10))
    .margin("12,10,12,12")
    .clip(true);

    ui::pane(vec![ui::grid(
        None,
        Some("Auto,*"),
        vec![control_bar.row(0), stage.row(1)],
    )
    .row_spacing(0.0)])
}

fn handle_surface_event(req: &PluginSurfaceEventRequest) -> Result<PluginSurfaceUpdate, String> {
    match req.action_id.as_str() {
        "swap" => {
            let a = req.data_str("imageA").unwrap_or("").to_string();
            let b = req.data_str("imageB").unwrap_or("").to_string();
            let la = req.data_str("labelA").unwrap_or("A").to_string();
            let lb = req.data_str("labelB").unwrap_or("B").to_string();
            let ta = req.data_str("tipA").unwrap_or("").to_string();
            let tb = req.data_str("tipB").unwrap_or("").to_string();
            Ok(SurfacePatch::new()
                .set("imageA", json!(b))
                .set("imageB", json!(a))
                .set("labelA", json!(lb.replacen("B ·", "A ·", 1)))
                .set("labelB", json!(la.replacen("A ·", "B ·", 1)))
                .set("tipA", json!(tb))
                .set("tipB", json!(ta))
                .host_action(PluginHostAction::toast("已交换 A / B 图层顺序", "success"))
                .build())
        }
        "reset_view" => {
            let next_seq = req.data_f64("resetSeq").unwrap_or(0.0) as i64 + 1;
            Ok(SurfacePatch::new()
                .set("zoom", json!(100.0))
                .set("opacity", json!(50.0))
                .set("split", json!(50.0))
                .set("resetSeq", json!(next_seq))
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
            Ok(SurfacePatch::new()
                .toast(format!("已生成对比图：{name}"), "success")
                .result(res, false)
                .build())
        }
        _ => Ok(PluginSurfaceUpdate::default()),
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
    host::canvas_render(&json!({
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

    #[test]
    fn prepare_builds_dialog_surface_using_mock_host_image_info() {
        let inv = PluginInvocation {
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
        };

        let prep = mock_host::with_mock(
            |op, _| match op {
                "image.info" => Ok(json!({ "width": 1920, "height": 1080 })),
                _ => Err(format!("unexpected {op}")),
            },
            || prepare_compare(&inv).unwrap(),
        );
        let surface = prep.surface.expect("surface");
        assert_eq!(surface.presentation, "dialog");
        assert_eq!(surface.surface_id, "image-compare");
        let dm = surface.data_model.unwrap();
        assert_eq!(dm.get("mode").and_then(|v| v.as_str()), Some("curtain"));
        assert!(dm["metaText"].as_str().unwrap().contains("1920×1080"));
        assert!(dm["metaText"].as_str().unwrap().contains("尺寸完全一致"));
    }

    #[test]
    fn swap_event_patches_images_without_rebuilding_tree() {
        let mut dm = BTreeMap::new();
        dm.insert("imageA".into(), json!("/in/0/a.png"));
        dm.insert("imageB".into(), json!("/in/1/b.png"));
        dm.insert("labelA".into(), json!("A · a.png"));
        dm.insert("labelB".into(), json!("B · b.png"));
        let req = PluginSurfaceEventRequest {
            invocation: PluginInvocation {
                invocation_id: "1".into(),
                command_id: "compare".into(),
                files: vec![],
                work_directory: "/work".into(),
                parameters: None,
                culture: "zh-CN".into(),
            },
            surface_id: "image-compare".into(),
            action_id: "swap".into(),
            node_id: None,
            event_type: Some("header_action".into()),
            payload: None,
            data_model: Some(dm),
            form_values: None,
        };

        let upd = handle_surface_event(&req).unwrap();
        assert!(upd.replace_root.is_none());
        let patch = upd.patch_data.unwrap();
        assert_eq!(patch.get("imageA").and_then(|v| v.as_str()), Some("/in/1/b.png"));
        assert_eq!(patch.get("imageB").and_then(|v| v.as_str()), Some("/in/0/a.png"));
    }
}
