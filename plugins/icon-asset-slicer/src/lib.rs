use macexplorer_plugin_sdk::*;
use serde_json::json;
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
    let name = inv.files.first().map(|f| f.display_name()).unwrap_or_default();
    Ok(PluginPreparation {
        form: Some(PluginFormSchema {
            title: format!("切图生成全套图标：{name}"),
            subtitle: Some("推荐使用 1024×1024 正方形源图，产物将统一整理到新建子文件夹。".into()),
            submit_label: Some("立即生成".into()),
            fields: vec![PluginFormField {
                id: "preset".into(),
                field_type: "select".into(),
                label: "目标规范套件".into(),
                default: Some(json!("macos")),
                options: Some(vec![
                    PluginSelectOption { value: "macos".into(), label: "macOS 应用图标集（16–1024px + .icns）".into(), description: None },
                    PluginSelectOption { value: "ios".into(), label: "iOS AppIcon（含 Xcode Contents.json）".into(), description: None },
                    PluginSelectOption { value: "web".into(), label: "Web Favicon + PWA（含 .ico 与 manifest）".into(), description: None },
                    PluginSelectOption { value: "wechat".into(), label: "微信表情包规范（240px 主图 / 50px 缩略 / 750×400 横幅）".into(), description: None },
                ]),
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    })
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

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let file = inv.files.first().ok_or("未选择源图片")?;
    let name = file.display_name();
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
    let preset = inv.param_str("preset").unwrap_or("macos");
    let specs = specs_for_preset(preset);
    let subdir = format!("{stem}_{preset}_icons");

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
        let res = host::image_convert(&json!({
            "input": file.effective_path(),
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
        let p = "/work/Contents.json";
        fs::write(p, serde_json::to_string_pretty(&contents).unwrap()).map_err(|e| e.to_string())?;
        outputs.push(PluginOutput {
            path: p.into(),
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
        let p = "/work/site.webmanifest";
        fs::write(p, serde_json::to_string_pretty(&manifest).unwrap()).map_err(|e| e.to_string())?;
        outputs.push(PluginOutput {
            path: p.into(),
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
    fn all_presets_produce_valid_specs() {
        for p in ["macos", "ios", "web", "wechat"] {
            let s = specs_for_preset(p);
            assert!(!s.is_empty());
            assert!(s.iter().all(|i| i.width > 0 && i.height > 0));
        }
    }
}
