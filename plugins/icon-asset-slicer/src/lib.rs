use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;

export_plugin!(handle);

const HERO_CANVAS_ID: &str = "icon_hero_canvas";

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

pub struct IconSpec {
    pub file_name: &'static str,
    pub format: &'static str,
    pub width: i32,
    pub height: i32,
}

pub fn specs_for_preset(preset: &str) -> Vec<IconSpec> {
    match preset {
        "ios" => vec![
            IconSpec { file_name: "icon_40x40.png", format: "Png", width: 40, height: 40 },
            IconSpec { file_name: "icon_60x60.png", format: "Png", width: 60, height: 60 },
            IconSpec { file_name: "icon_120x120.png", format: "Png", width: 120, height: 120 },
            IconSpec { file_name: "icon_152x152.png", format: "Png", width: 152, height: 152 },
            IconSpec { file_name: "icon_167x167.png", format: "Png", width: 167, height: 167 },
            IconSpec { file_name: "icon_180x180.png", format: "Png", width: 180, height: 180 },
            IconSpec { file_name: "icon_1024x1024.png", format: "Png", width: 1024, height: 1024 },
        ],
        "web" => vec![
            IconSpec { file_name: "favicon.ico", format: "Ico", width: 64, height: 64 },
            IconSpec { file_name: "favicon-16x16.png", format: "Png", width: 16, height: 16 },
            IconSpec { file_name: "favicon-32x32.png", format: "Png", width: 32, height: 32 },
            IconSpec { file_name: "apple-touch-icon.png", format: "Png", width: 180, height: 180 },
            IconSpec { file_name: "android-chrome-192x192.png", format: "Png", width: 192, height: 192 },
            IconSpec { file_name: "android-chrome-512x512.png", format: "Png", width: 512, height: 512 },
        ],
        "wechat" => vec![
            IconSpec { file_name: "sticker_main_240x240.png", format: "Png", width: 240, height: 240 },
            IconSpec { file_name: "sticker_thumb_50x50.png", format: "Png", width: 50, height: 50 },
            IconSpec { file_name: "sticker_cover_240x240.png", format: "Png", width: 240, height: 240 },
            IconSpec { file_name: "sticker_banner_750x400.png", format: "Png", width: 750, height: 400 },
        ],
        _ => vec![
            IconSpec { file_name: "AppIcon.icns", format: "Icns", width: 512, height: 512 },
            IconSpec { file_name: "icon_16x16.png", format: "Png", width: 16, height: 16 },
            IconSpec { file_name: "icon_32x32.png", format: "Png", width: 32, height: 32 },
            IconSpec { file_name: "icon_128x128.png", format: "Png", width: 128, height: 128 },
            IconSpec { file_name: "icon_256x256.png", format: "Png", width: 256, height: 256 },
            IconSpec { file_name: "icon_512x512.png", format: "Png", width: 512, height: 512 },
            IconSpec { file_name: "icon_1024x1024.png", format: "Png", width: 1024, height: 1024 },
        ],
    }
}

pub fn center_square_src_rect(w: i32, h: i32) -> Value {
    let wf = w.max(1) as f64;
    let hf = h.max(1) as f64;
    if wf > hf {
        let ratio = hf / wf;
        json!({ "x": (1.0 - ratio) * 0.5, "y": 0.0, "width": ratio, "height": 1.0, "normalized": true })
    } else if hf > wf {
        let ratio = wf / hf;
        json!({ "x": 0.0, "y": (1.0 - ratio) * 0.5, "width": 1.0, "height": ratio, "normalized": true })
    } else {
        json!({ "x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0, "normalized": true })
    }
}

fn build_spec_items(preset: &str, src_path: &str) -> Vec<Value> {
    specs_for_preset(preset)
        .into_iter()
        .map(|s| {
            let preview_size = s.width.min(s.height).clamp(24, 96);
            json!({
                "id": s.file_name,
                "name": s.file_name,
                "sizeLabel": format!("{}×{}", s.width, s.height),
                "format": s.format.to_ascii_uppercase(),
                "src": src_path,
                "previewSize": preview_size,
            })
        })
        .collect()
}

fn build_hero_layers(
    src_path: &str,
    src_w: i32,
    src_h: i32,
    use_bg: bool,
    bg_color: &str,
    corner_pct: f64,
    padding_pct: f64,
    crop_square: bool,
) -> Vec<Value> {
    let size = 512.0;
    let radius = (corner_pct.clamp(0.0, 50.0) / 100.0) * size;
    let pad = (padding_pct.clamp(0.0, 25.0) / 100.0) * size;
    let inner = (size - pad * 2.0).max(64.0);
    let mut layers = Vec::new();
    if use_bg {
        layers.push(json!({
            "type": "rect",
            "x": 0, "y": 0, "width": size, "height": size,
            "cornerRadius": radius,
            "color": bg_color
        }));
    }
    let mut img_layer = json!({
        "type": "image",
        "path": src_path,
        "x": pad, "y": pad, "width": inner, "height": inner,
        "fit": if crop_square { "cover" } else { "contain" },
        "cornerRadius": if use_bg { (radius - pad * 0.6).max(0.0) } else { radius }
    });
    if crop_square {
        img_layer["srcRect"] = center_square_src_rect(src_w, src_h);
    }
    layers.push(img_layer);
    layers
}

fn build_hero_canvas(
    src_path: &str,
    src_w: i32,
    src_h: i32,
    use_bg: bool,
    bg_color: &str,
    corner_pct: f64,
    padding_pct: f64,
    crop_square: bool,
) -> PluginUiV2Node {
    ui_v2::canvas(
        512,
        512,
        "#00000000",
        build_hero_layers(src_path, src_w, src_h, use_bg, bg_color, corner_pct, padding_pct, crop_square),
    )
    .id(HERO_CANVAS_ID)
    .checkerboard(true)
    .width(220.0)
    .height(220.0)
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let file = inv.files.first().ok_or("未选择源图片")?;
    let vpath = file.effective_path().to_string();
    let name = file.display_name();
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
    let info = host::image_info_typed(&vpath).unwrap_or(ImageInfo { width: 1024, height: 1024 });
    let palette = host::image_palette(&vpath, Some(5)).unwrap_or_default();
    let default_bg = palette.first().cloned().unwrap_or_else(|| "#FFFFFF".into());

    let mut dm = BTreeMap::new();
    dm.insert("preset".into(), json!("macos"));
    dm.insert("useBg".into(), json!(false));
    dm.insert("bgColor".into(), json!(default_bg));
    dm.insert("cornerPct".into(), json!(22.0));
    dm.insert("paddingPct".into(), json!(0.0));
    dm.insert("cropSquare".into(), json!(info.width != info.height));
    dm.insert("srcPath".into(), json!(vpath));
    dm.insert("srcW".into(), json!(info.width.max(1)));
    dm.insert("srcH".into(), json!(info.height.max(1)));
    dm.insert("specItems".into(), json!(build_spec_items("macos", &vpath)));
    dm.insert("palette".into(), json!(palette));
    dm.insert("subdirText".into(), json!(format!("输出目录：{stem}_macos_icons/")));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("源图 {}×{} · 已提取 {} 种推荐主色", info.width, info.height, palette.len())));

    let mut swatch_buttons = vec![
        ui_v2::local_button("透明底", "secondary", vec![PluginLocalAction::set("useBg", json!(false))])
            .on("click", "refresh_preview"),
        ui_v2::local_button(
            "纯白",
            "secondary",
            vec![
                PluginLocalAction::set("useBg", json!(true)),
                PluginLocalAction::set("bgColor", json!("#FFFFFF")),
            ],
        )
        .on("click", "refresh_preview"),
        ui_v2::local_button(
            "深炭",
            "secondary",
            vec![
                PluginLocalAction::set("useBg", json!(true)),
                PluginLocalAction::set("bgColor", json!("#111827")),
            ],
        )
        .on("click", "refresh_preview"),
    ];
    for hex in palette.iter().take(4) {
        swatch_buttons.push(
            ui_v2::local_button(
                hex,
                "secondary",
                vec![
                    PluginLocalAction::set("useBg", json!(true)),
                    PluginLocalAction::set("bgColor", json!(hex)),
                ],
            )
            .tooltip(&format!("应用推荐主色 {hex}"))
            .on("click", "refresh_preview"),
        );
    }

    let left_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("*,Auto"),
        vec![
            ui_v2::scroll(vec![ui_v2::flex_col(
                10.0,
                vec![
                    ui_v2::text_variant("目标规范套件", "section"),
                    ui_v2::segmented_stretch(
                        vec![
                            json!({ "value": "macos", "label": "macOS" }),
                            json!({ "value": "ios", "label": "iOS" }),
                            json!({ "value": "web", "label": "Web" }),
                            json!({ "value": "wechat", "label": "微信" }),
                        ],
                        "preset",
                    )
                    .on("change", "switch_preset"),
                    ui_v2::text_variant("", "caption").bind("text", PluginUiV2Binding::path("subdirText")),
                    ui_v2::divider(false),
                    ui_v2::text_variant("底色与主色推荐（image.palette）", "section"),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::toggle("填充背景底色", "useBg").grow(1.0).on("change", "refresh_preview"),
                            ui_v2::color_picker("bgColor", false).on("change", "refresh_preview"),
                        ],
                    ),
                    ui_v2::wrap(6.0, swatch_buttons),
                    ui_v2::divider(false),
                    ui_v2::text_variant("构图与圆角", "section"),
                    ui_v2::toggle("非方图居中裁剪为正方形（srcRect）", "cropSquare").on("change", "refresh_preview"),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("圆角比例", "muted").width(72.0),
                            ui_v2::slider(0.0, 50.0, 1.0, "cornerPct").grow(1.0).on("change", "refresh_preview"),
                            ui_v2::badge("", "neutral").bind("text", PluginUiV2Binding::expr("concat(string(round(cornerPct)), '%')")),
                        ],
                    ),
                    ui_v2::flex_row(
                        8.0,
                        vec![
                            ui_v2::text_variant("留白内缩", "muted").width(72.0),
                            ui_v2::slider(0.0, 25.0, 1.0, "paddingPct").grow(1.0).on("change", "refresh_preview"),
                            ui_v2::badge("", "neutral").bind("text", PluginUiV2Binding::expr("concat(string(round(paddingPct)), '%')")),
                        ],
                    ),
                ],
            )
            .padding("12")])
            .row(0),
            ui_v2::pane_footer(vec![ui_v2::button("一键生成全套切图", "primary", "export_icons")
                .bind("label", PluginUiV2Binding::expr("isBusy ? '正在切图生成…' : '一键生成全套切图'"))
                .enabled(PluginUiV2Binding::path("isBusy").not())
                .local_on(
                    "click",
                    vec![
                        PluginLocalAction::set("isBusy", json!(true)),
                        PluginLocalAction::set("statusText", json!("正在合成并导出全套规范尺寸…")),
                    ],
                )
                .align_h("stretch")])
            .row(1)
            .padding("12,10"),
        ],
    )]);

    let spec_card = ui_v2::card(
        "10",
        vec![ui_v2::flex_col(
            6.0,
            vec![
                ui_v2::flex_row(
                    6.0,
                    vec![
                        ui_v2::badge("", "accent").bind("text", PluginUiV2Binding::path("$item.format")),
                        ui_v2::spacer(0.0, 0.0).grow(1.0),
                        ui_v2::badge("", "neutral").bind("text", PluginUiV2Binding::path("$item.sizeLabel")),
                    ],
                ),
                ui_v2::box_node(vec![ui_v2::image_path("contain", PluginUiV2Binding::path("$item.src"))
                    .checkerboard(true)
                    .width(64.0)
                    .height(64.0)])
                .width(76.0)
                .height(76.0)
                .align_h("center")
                .padding("6")
                .radius(10.0)
                .bg("SurfaceMutedBrush"),
                ui_v2::text_variant("", "caption")
                    .max_lines(1)
                    .bind("text", PluginUiV2Binding::path("$item.name")),
            ],
        )],
    );

    let right_pane = ui_v2::pane(vec![ui_v2::grid(
        None,
        Some("Auto,*"),
        vec![
            ui_v2::card(
                "14,12",
                vec![ui_v2::flex_row(
                    16.0,
                    vec![
                        build_hero_canvas(&vpath, info.width, info.height, false, &default_bg, 22.0, 0.0, info.width != info.height),
                        ui_v2::flex_col(
                            6.0,
                            vec![
                                ui_v2::text_variant("成图效果实时预览", "section"),
                                ui_v2::text_variant(&format!("源图：{name} ({}×{})", info.width, info.height), "muted"),
                                ui_v2::badge("", "neutral").bind("text", PluginUiV2Binding::expr("useBg ? concat('底色 ', bgColor) : '保留透明底'")),
                                ui_v2::text_variant("点击左侧推荐主色或调节圆角/内缩可即时预览；导出的 PNG / ICO / ICNS 均采用同一构图。", "caption").wrap_text(true),
                            ],
                        )
                        .grow(1.0),
                    ],
                )],
            )
            .row(0)
            .margin("12,12,12,0"),
            ui_v2::repeat("specItems", "responsive_grid", spec_card)
                .key_field("id")
                .min_item_width(164.0)
                .gap(10.0)
                .scrollable(true)
                .padding("12")
                .row(1),
        ],
    )]);

    let schema = PluginSurfaceV2Schema::new("icon-slicer-v2", "全套图标与表情包切图机")
        .subtitle(format!("源图：{name} · 智能主色推荐与多尺寸预览"))
        .icon("apps")
        .presentation("dialog")
        .size(1080, 720)
        .min_size(800, 540)
        .resizable(true)
        .show_title_bar_divider(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&["preset", "useBg", "bgColor", "cornerPct", "paddingPct", "cropSquare", "srcPath", "srcW", "srcH", "isBusy"])
        .root(ui_v2::workspace_split(&["336", "*"], &[290.0, 400.0], vec![left_pane, right_pane]));

    Ok(PluginPreparation::with_surface_v2(schema))
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("statusText", json!(format!("切图失败：{err}")))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    let inv = &req.invocation;
    let file = inv.files.first().ok_or("未选择源图片")?;
    let name = file.display_name();
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
    let preset = req.data_str("preset").unwrap_or("macos");
    let use_bg = req.data_bool("useBg").unwrap_or(false);
    let bg_color = req.data_str("bgColor").unwrap_or("#FFFFFF");
    let corner_pct = req.data_f64("cornerPct").unwrap_or(22.0);
    let padding_pct = req.data_f64("paddingPct").unwrap_or(0.0);
    let crop_square = req.data_bool("cropSquare").unwrap_or(false);
    let src_path = req.data_str("srcPath").unwrap_or(file.effective_path());
    let src_w = req.data_i64("srcW").unwrap_or(1024) as i32;
    let src_h = req.data_i64("srcH").unwrap_or(1024) as i32;

    match req.action_id.as_str() {
        "switch_preset" => Ok(SurfaceV2Patch::new()
            .set("specItems", json!(build_spec_items(preset, src_path)))
            .set("subdirText", json!(format!("输出目录：{stem}_{preset}_icons/")))
            .build()),
        "refresh_preview" => Ok(SurfaceV2Patch::new()
            .replace_node(
                HERO_CANVAS_ID,
                build_hero_canvas(src_path, src_w, src_h, use_bg, bg_color, corner_pct, padding_pct, crop_square),
            )
            .build()),
        "export_icons" => {
            let res = run_slice(inv, preset, use_bg, bg_color, corner_pct, padding_pct, crop_square, src_w, src_h)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let preset = inv.param_str("preset").unwrap_or("macos");
    let use_bg = inv.param_bool("useBg").unwrap_or(false);
    let bg_color = inv.param_str("bgColor").unwrap_or("#FFFFFF");
    let corner_pct = inv.param_f64("cornerPct").unwrap_or(0.0);
    let padding_pct = inv.param_f64("paddingPct").unwrap_or(0.0);
    let crop_square = inv.param_bool("cropSquare").unwrap_or(false);
    run_slice(inv, preset, use_bg, bg_color, corner_pct, padding_pct, crop_square, 1024, 1024)
}

#[allow(clippy::too_many_arguments)]
fn run_slice(
    inv: &PluginInvocation,
    preset: &str,
    use_bg: bool,
    bg_color: &str,
    corner_pct: f64,
    padding_pct: f64,
    crop_square: bool,
    src_w: i32,
    src_h: i32,
) -> Result<PluginResult, String> {
    let file = inv.files.first().ok_or("未选择源图片")?;
    let name = file.display_name();
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
    let specs = specs_for_preset(preset);
    let subdir = format!("{stem}_{preset}_icons");

    let needs_compose = use_bg || corner_pct > 0.1 || padding_pct > 0.1 || crop_square;
    let effective_input = if needs_compose {
        let master_path = format!("{}/master_icon.png", inv.work_directory.trim_end_matches('/'));
        let pad = (padding_pct.clamp(0.0, 25.0) / 100.0) * 1024.0;
        let radius = (corner_pct.clamp(0.0, 50.0) / 100.0) * 1024.0;
        let inner = (1024.0 - pad * 2.0).max(64.0);
        let mut layers = Vec::new();
        if use_bg {
            layers.push(json!({
                "type": "rect", "x": 0, "y": 0, "width": 1024, "height": 1024,
                "cornerRadius": radius, "color": bg_color
            }));
        }
        let mut img_layer = json!({
            "type": "image",
            "path": file.effective_path(),
            "x": pad, "y": pad, "width": inner, "height": inner,
            "fit": if crop_square { "cover" } else { "contain" },
            "cornerRadius": if use_bg { (radius - pad * 0.6).max(0.0) } else { radius }
        });
        if crop_square {
            img_layer["srcRect"] = center_square_src_rect(src_w, src_h);
        }
        layers.push(img_layer);
        let _ = host::canvas_render_typed(&json!({
            "width": 1024,
            "height": 1024,
            "backgroundColor": "#00000000",
            "format": "png",
            "quality": 100,
            "output": master_path,
            "layers": layers
        }))?;
        master_path
    } else {
        file.effective_path().to_string()
    };

    let mut outputs = Vec::new();
    let mut warnings = Vec::new();
    let total = specs.len();

    for (idx, spec) in specs.iter().enumerate() {
        report_progress(&PluginProgress {
            message: format!("生成 {} ({}×{})", spec.file_name, spec.width, spec.height),
            percent: Some(((idx + 1) as f64) * 100.0 / (total as f64)),
            show_in_task_panel: true,
            task_title: Some("全套图标切图".into()),
        });
        let input_for_spec = if spec.width != spec.height && !use_bg {
            file.effective_path()
        } else {
            &effective_input
        };
        let res = host::image_convert(&json!({
            "input": input_for_spec,
            "format": spec.format,
            "width": spec.width,
            "height": spec.height,
            "workSubdir": format!("icon_{idx}"),
            "options": { "stripMetadata": true }
        }));
        match res {
            Ok(v) => {
                if let Some(p) = v.get("outputPath").and_then(|x| x.as_str()) {
                    outputs.push(PluginOutput {
                        path: p.to_string(),
                        suggested_name: spec.file_name.to_string(),
                        source_path: Some(file.path.clone()),
                        subdirectory: Some(subdir.clone()),
                    });
                }
            }
            Err(e) => warnings.push(format!("{} 生成失败：{e}", spec.file_name)),
        }
    }

    if preset == "ios" {
        let contents = json!({
            "images": [
                { "idiom": "iphone", "size": "20x20", "scale": "2x", "filename": "icon_40x40.png" },
                { "idiom": "iphone", "size": "20x20", "scale": "3x", "filename": "icon_60x60.png" },
                { "idiom": "iphone", "size": "60x60", "scale": "2x", "filename": "icon_120x120.png" },
                { "idiom": "iphone", "size": "60x60", "scale": "3x", "filename": "icon_180x180.png" },
                { "idiom": "ipad", "size": "76x76", "scale": "2x", "filename": "icon_152x152.png" },
                { "idiom": "ipad", "size": "83.5x83.5", "scale": "2x", "filename": "icon_167x167.png" },
                { "idiom": "ios-marketing", "size": "1024x1024", "scale": "1x", "filename": "icon_1024x1024.png" }
            ],
            "info": { "version": 1, "author": "Mac Explorer Icon Asset Slicer" }
        });
        let p = format!("{}/Contents.json", inv.work_directory.trim_end_matches('/'));
        fs::write(&p, serde_json::to_string_pretty(&contents).unwrap()).map_err(|e| e.to_string())?;
        outputs.push(PluginOutput {
            path: p,
            suggested_name: "Contents.json".into(),
            source_path: Some(file.path.clone()),
            subdirectory: Some(subdir.clone()),
        });
    } else if preset == "web" {
        let manifest = json!({
            "name": stem,
            "short_name": stem,
            "icons": [
                { "src": "/android-chrome-192x192.png", "sizes": "192x192", "type": "image/png" },
                { "src": "/android-chrome-512x512.png", "sizes": "512x512", "type": "image/png" }
            ],
            "display": "standalone"
        });
        let p = format!("{}/site.webmanifest", inv.work_directory.trim_end_matches('/'));
        fs::write(&p, serde_json::to_string_pretty(&manifest).unwrap()).map_err(|e| e.to_string())?;
        outputs.push(PluginOutput {
            path: p,
            suggested_name: "site.webmanifest".into(),
            source_path: Some(file.path.clone()),
            subdirectory: Some(subdir.clone()),
        });
    }

    Ok(PluginResult {
        notification: Some(format!("已生成 {} 个规范图标文件到目录「{subdir}」", outputs.len())),
        outputs,
        warnings,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_presets_and_surface_v2_with_palette_work() {
        for p in ["macos", "ios", "web", "wechat"] {
            let s = specs_for_preset(p);
            assert!(!s.is_empty());
            assert!(s.iter().all(|i| i.width > 0 && i.height > 0));
        }
        let rect = center_square_src_rect(1200, 600);
        assert_eq!(rect["width"], json!(0.5));
        assert_eq!(rect["x"], json!(0.25));

        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "slice-icons".into(),
            files: vec![PluginFile {
                path: "/in/0/logo.png".into(),
                source: "local".into(),
                is_directory: false,
                virtual_path: Some("/in/0/logo.png".into()),
                file_name: Some("logo.png".into()),
            }],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        };

        mock_host::with_mock(
            |op, _| match op {
                "image.info" => Ok(json!({ "width": 1200, "height": 800 })),
                "image.palette" => Ok(json!({ "colors": ["#264653", "#E76F51", "#2A9D8F"] })),
                _ => Err(format!("unexpected {op}")),
            },
            || {
                let s = prepare(&inv).unwrap().surface_v2.expect("surface_v2");
                let issues = validate_surface_v2(&s);
                assert!(issues.is_empty(), "issues: {issues:?}");
                assert_eq!(s.data_model.unwrap()["bgColor"], json!("#264653"));

                let ev = PluginSurfaceV2EventRequest {
                    surface_version: 2,
                    invocation: inv.clone(),
                    surface_id: "icon-slicer-v2".into(),
                    action_id: "switch_preset".into(),
                    node_id: None,
                    event_type: None,
                    payload: None,
                    data_model: Some(BTreeMap::from([("preset".into(), json!("ios"))])),
                    form_values: None,
                };
                let upd = handle_surface_event(&ev).unwrap();
                assert_eq!(upd.patch_data.unwrap()["specItems"].as_array().unwrap().len(), 7);
            },
        );
    }
}
