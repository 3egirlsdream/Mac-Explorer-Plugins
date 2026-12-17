mod html_capsule;
mod png_stego;

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hmac::Hmac;
use macexplorer_plugin_sdk::*;
use pbkdf2::pbkdf2;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use std::fs;
use std::path::Path;

export_plugin!(handle);

const MAGIC_V1: &[u8; 5] = b"MEVT\x01";
const MAGIC_V2: &[u8; 5] = b"MEVT\x02";
const BUNDLE_MAGIC: &[u8; 4] = b"MEB1";
const PBKDF2_ITERS: u32 = 100_000;
const MAX_HTML_PLAIN_BYTES: usize = 25 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultHeader {
    pub version: u32,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub payload_format: Option<String>,
    pub cipher: String,
    pub kdf: String,
    pub iterations: u32,
    pub salt_b64: String,
    pub nonce_b64: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub hint: Option<String>,
    pub item_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BundleMeta {
    files: Vec<BundleEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BundleEntry {
    name: String,
    size: usize,
}

fn handle(action: &str, req_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let inv: PluginInvocation =
        serde_json::from_slice(req_bytes).map_err(|e| format!("无效调用请求：{e}"))?;
    match action {
        "prepare" => serde_json::to_vec(&prepare(&inv)?).map_err(|e| e.to_string()),
        "execute" => serde_json::to_vec(&execute(&inv)?).map_err(|e| e.to_string()),
        _ => Err(format!("不支持的动作：{action}")),
    }
}

fn mode_label(mode: Option<&str>) -> &'static str {
    match mode {
        Some("stego_png") => "图种隐身 PNG",
        Some("self_html") => "浏览器自解压 HTML",
        _ => "旧版 .mevault 保险箱",
    }
}

fn extract_capsule_from_file(data: &[u8]) -> Result<Vec<u8>, String> {
    if png_stego::is_png(data) {
        return match png_stego::extract_from_png(data)? {
            Some(cap) => Ok(cap),
            None => Err("这张图片是普通 PNG，未检测到隐藏的密信胶囊。".into()),
        };
    }
    if data.starts_with(MAGIC_V2) || data.starts_with(MAGIC_V1) {
        return Ok(data.to_vec());
    }
    if let Ok(text) = std::str::from_utf8(data) {
        if let Some(cap) = html_capsule::extract_from_html(text) {
            return Ok(cap);
        }
        let trimmed = text.trim_start();
        if trimmed.starts_with("<!DOCTYPE") || trimmed.starts_with("<html") || trimmed.starts_with("<HTML") {
            return Err("这个 HTML 文件不包含密信胶囊数据。".into());
        }
    }
    Err("未在文件中检测到有效的密信胶囊数据（支持图种 PNG、自解压 HTML 或旧版 .mevault）。".into())
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    match inv.command_id.as_str() {
        "encrypt" => {
            let default_name = inv
                .files
                .first()
                .map(|f| {
                    let n = f.display_name();
                    let stem = n.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or(n);
                    format!("{stem}_capsule")
                })
                .unwrap_or_else(|| "secret_capsule".to_string());
            Ok(PluginPreparation {
                form: Some(PluginFormSchema {
                    title: "封装密信胶囊".to_string(),
                    subtitle: Some(format!(
                        "已选中 {} 项。所有原始文件名与内容都将使用 AES-256-GCM 隐藏加密。",
                        inv.files.len()
                    )),
                    submit_label: Some("立即封装".to_string()),
                    fields: vec![
                        PluginFormField {
                            id: "mode".into(),
                            field_type: "segmented".into(),
                            label: "封装模式".into(),
                            default: Some(json!("stego_png")),
                            options: Some(vec![
                                PluginSelectOption {
                                    value: "stego_png".into(),
                                    label: "图种隐身 (.png)".into(),
                                    description: None,
                                },
                                PluginSelectOption {
                                    value: "self_html".into(),
                                    label: "浏览器自解压 (.html)".into(),
                                    description: None,
                                },
                            ]),
                            ..Default::default()
                        },
                        PluginFormField {
                            id: "archiveName".into(),
                            field_type: "text".into(),
                            label: "输出文件名".into(),
                            default: Some(json!(default_name)),
                            placeholder: Some("自动按模式补充 .png 或 .html 后缀".into()),
                            required: true,
                            ..Default::default()
                        },
                        PluginFormField {
                            id: "password".into(),
                            field_type: "password".into(),
                            label: "加密口令".into(),
                            placeholder: Some("请输入高强度口令".into()),
                            required: true,
                            ..Default::default()
                        },
                        PluginFormField {
                            id: "confirmPassword".into(),
                            field_type: "password".into(),
                            label: "确认口令".into(),
                            placeholder: Some("再次输入同一口令".into()),
                            required: true,
                            ..Default::default()
                        },
                        PluginFormField {
                            id: "coverStyle".into(),
                            field_type: "select".into(),
                            label: "伪装封面图（图种模式）".into(),
                            default: Some(json!("aurora")),
                            options: Some(vec![
                                PluginSelectOption { value: "aurora".into(), label: "极简极光（自动生成高清 PNG）".into(), description: None },
                                PluginSelectOption { value: "sunset".into(), label: "暖阳海岸（自动生成高清 PNG）".into(), description: None },
                                PluginSelectOption { value: "forest".into(), label: "静谧松林（自动生成高清 PNG）".into(), description: None },
                            ]),
                            ..Default::default()
                        },
                        PluginFormField {
                            id: "note".into(),
                            field_type: "text".into(),
                            label: "公开封签说明（可选明文）".into(),
                            placeholder: Some("例如：发给财务部 · 仅限内部查阅（防篡改认证）".into()),
                            ..Default::default()
                        },
                        PluginFormField {
                            id: "hint".into(),
                            field_type: "text".into(),
                            label: "密码提示（可选明文）".into(),
                            placeholder: Some("例如：项目代号 + 4位日期".into()),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            })
        }
        "decrypt" => {
            let file = inv.files.first().ok_or("未选择密信文件")?;
            let raw = fs::read(file.effective_path()).map_err(|e| format!("读取文件失败：{e}"))?;
            let cap = extract_capsule_from_file(&raw)?;
            let (hdr, _, _) = parse_vault(&cap)?;
            let mut parts = vec![format!(
                "{} · 含 {} 个隐藏文件",
                mode_label(hdr.mode.as_deref()),
                hdr.item_count
            )];
            if let Some(n) = hdr.note.as_deref().filter(|s| !s.trim().is_empty()) {
                parts.push(format!("封签：{n}"));
            }
            if let Some(h) = hdr.hint.as_deref().filter(|s| !s.trim().is_empty()) {
                parts.push(format!("提示：{h}"));
            }
            Ok(PluginPreparation {
                form: Some(PluginFormSchema {
                    title: format!("解密密信：{}", file.display_name()),
                    subtitle: Some(parts.join(" | ")),
                    submit_label: Some("验证并解密".to_string()),
                    fields: vec![PluginFormField {
                        id: "password".into(),
                        field_type: "password".into(),
                        label: "解密口令".into(),
                        placeholder: Some("请输入封装时设置的口令".into()),
                        required: true,
                        ..Default::default()
                    }],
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
        "encrypt" => execute_encrypt(inv),
        "decrypt" => execute_decrypt(inv),
        other => Err(format!("未知命令：{other}")),
    }
}

pub fn encrypt_capsule(
    plain: &[u8],
    password: &str,
    mode: &str,
    payload_format: &str,
    note: Option<String>,
    hint: Option<String>,
    item_count: usize,
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), String> {
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    getrandom::getrandom(&mut salt).map_err(|e| format!("生成随机盐失败：{e}"))?;
    getrandom::getrandom(&mut nonce_bytes).map_err(|e| format!("生成随机 Nonce 失败：{e}"))?;

    let mut key = [0u8; 32];
    pbkdf2::<Hmac<Sha256>>(password.as_bytes(), &salt, PBKDF2_ITERS, &mut key)
        .map_err(|e| format!("密钥派生失败：{e}"))?;

    let header = VaultHeader {
        version: 2,
        mode: Some(mode.to_string()),
        payload_format: Some(payload_format.to_string()),
        cipher: "AES-256-GCM".to_string(),
        kdf: "PBKDF2-HMAC-SHA256".to_string(),
        iterations: PBKDF2_ITERS,
        salt_b64: B64.encode(salt),
        nonce_b64: B64.encode(nonce_bytes),
        note: note.filter(|s| !s.trim().is_empty()),
        hint: hint.filter(|s| !s.trim().is_empty()),
        item_count,
    };
    let hdr_bytes = serde_json::to_vec(&header).map_err(|e| e.to_string())?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| format!("初始化加密器失败：{e}"))?;
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload { msg: plain, aad: &hdr_bytes },
        )
        .map_err(|_| "AES-256-GCM 加密失败".to_string())?;

    let mut capsule = Vec::with_capacity(MAGIC_V2.len() + 4 + hdr_bytes.len() + ciphertext.len());
    capsule.extend_from_slice(MAGIC_V2);
    capsule.extend_from_slice(&(hdr_bytes.len() as u32).to_be_bytes());
    capsule.extend_from_slice(&hdr_bytes);
    capsule.extend_from_slice(&ciphertext);
    Ok((capsule, hdr_bytes, ciphertext))
}

pub fn parse_vault(data: &[u8]) -> Result<(VaultHeader, &[u8], &[u8]), String> {
    if data.len() < 9 || (!data.starts_with(MAGIC_V2) && !data.starts_with(MAGIC_V1)) {
        return Err("不是有效的密信胶囊数据。".to_string());
    }
    let hdr_len = u32::from_be_bytes(data[5..9].try_into().unwrap()) as usize;
    if hdr_len == 0 || 9 + hdr_len > data.len() {
        return Err("密信胶囊头部损坏。".to_string());
    }
    let hdr_bytes = &data[9..9 + hdr_len];
    let header: VaultHeader =
        serde_json::from_slice(hdr_bytes).map_err(|e| format!("密信头部解析失败：{e}"))?;
    Ok((header, hdr_bytes, &data[9 + hdr_len..]))
}

pub fn decrypt_bytes(vault_data: &[u8], password: &str) -> Result<(VaultHeader, Vec<u8>), String> {
    let (header, hdr_bytes, ciphertext) = parse_vault(vault_data)?;
    let salt = B64.decode(&header.salt_b64).map_err(|_| "盐值格式损坏".to_string())?;
    let nonce_vec = B64.decode(&header.nonce_b64).map_err(|_| "Nonce 格式损坏".to_string())?;
    if nonce_vec.len() != 12 {
        return Err("Nonce 长度无效".to_string());
    }
    let mut key = [0u8; 32];
    pbkdf2::<Hmac<Sha256>>(password.as_bytes(), &salt, header.iterations.max(1000), &mut key)
        .map_err(|e| format!("密钥派生失败：{e}"))?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| "密钥无效".to_string())?;
    let plain = cipher
        .decrypt(
            Nonce::from_slice(&nonce_vec),
            Payload { msg: ciphertext, aad: hdr_bytes },
        )
        .map_err(|_| "口令错误或密信文件已被篡改，校验未通过。".to_string())?;
    Ok((header, plain))
}

pub fn encode_meb1_bundle(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let meta = BundleMeta {
        files: files
            .iter()
            .map(|(name, bytes)| BundleEntry {
                name: name.clone(),
                size: bytes.len(),
            })
            .collect(),
    };
    let meta_bytes = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
    let total_data: usize = files.iter().map(|(_, b)| b.len()).sum();
    let mut out = Vec::with_capacity(8 + meta_bytes.len() + total_data);
    out.extend_from_slice(BUNDLE_MAGIC);
    out.extend_from_slice(&(meta_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(&meta_bytes);
    for (_, b) in files {
        out.extend_from_slice(b);
    }
    Ok(out)
}

pub fn decode_meb1_bundle(plain: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if plain.len() < 8 || &plain[..4] != BUNDLE_MAGIC {
        return Err("不是有效的 MEB1 文件束。".into());
    }
    let meta_len = u32::from_be_bytes(plain[4..8].try_into().unwrap()) as usize;
    if 8 + meta_len > plain.len() {
        return Err("密信文件束元数据损坏。".into());
    }
    let meta: BundleMeta =
        serde_json::from_slice(&plain[8..8 + meta_len]).map_err(|e| format!("解析文件束失败：{e}"))?;
    let mut pos = 8 + meta_len;
    let mut files = Vec::with_capacity(meta.files.len());
    for entry in meta.files {
        if pos + entry.size > plain.len() {
            return Err("密信文件束内容截断。".into());
        }
        files.push((entry.name, plain[pos..pos + entry.size].to_vec()));
        pos += entry.size;
    }
    Ok(files)
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '\0'))
        .collect();
    if cleaned.is_empty() { "secret_capsule".to_string() } else { cleaned }
}

fn collect_input_files(
    dir: &Path,
    prefix: &str,
    out: &mut Vec<(String, Vec<u8>)>,
    total_bytes: &mut usize,
    limit: usize,
) -> Result<(), String> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("读取目录失败：{e}"))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".DS_Store" {
            continue;
        }
        let path = entry.path();
        let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        if path.is_dir() {
            collect_input_files(&path, &rel, out, total_bytes, limit)?;
        } else if path.is_file() {
            let bytes = fs::read(&path).map_err(|e| format!("读取 {rel} 失败：{e}"))?;
            *total_bytes += bytes.len();
            if *total_bytes > limit {
                return Err(format!(
                    "浏览器自解压 HTML 密信总大小上限为 {} MB，更大文件请切换到「图种隐身 (.png)」模式。",
                    limit / (1024 * 1024)
                ));
            }
            out.push((rel, bytes));
        }
    }
    Ok(())
}

fn render_cover_png(style: &str, out_path: &str) -> Result<Vec<u8>, String> {
    let (bg, start_c, end_c, orb1, orb2, orb3) = match style {
        "sunset" => ("#FF1F1630", "#FFF97316", "#FF7C3AED", "#55FDE047", "#44FB7185", "#33FFFFFF"),
        "forest" => ("#FF0B2520", "#FF0F766E", "#FF064E3B", "#4434D399", "#33A7F3D0", "#22FFFFFF"),
        _ => ("#FF0F172A", "#FF1D4ED8", "#FF6D28D9", "#5538BDF8", "#44C084FC", "#28FFFFFF"),
    };
    host::canvas_render(&json!({
        "width": 1200,
        "height": 800,
        "backgroundColor": bg,
        "format": "png",
        "quality": 95,
        "output": out_path,
        "layers": [
            { "type": "gradient", "x": 0, "y": 0, "width": 1200, "height": 800, "startColor": start_c, "endColor": end_c, "angle": 135 },
            { "type": "rect", "x": 680, "y": -140, "width": 660, "height": 660, "cornerRadius": 330, "color": orb1 },
            { "type": "rect", "x": -180, "y": 360, "width": 640, "height": 640, "cornerRadius": 320, "color": orb2 },
            { "type": "rect", "x": 420, "y": 240, "width": 360, "height": 360, "cornerRadius": 180, "color": orb3 }
        ]
    }))?;
    fs::read(out_path).map_err(|e| format!("读取封面图失败：{e}"))
}

fn execute_encrypt(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let password = inv.param_str("password").unwrap_or("");
    let confirm = inv.param_str("confirmPassword").unwrap_or("");
    if password.is_empty() {
        return Err("请输入加密口令。".to_string());
    }
    if password != confirm {
        return Err("两次输入的口令不一致，请重新输入。".to_string());
    }
    let mode = inv.param_str("mode").unwrap_or("stego_png");
    let cover_style = inv.param_str("coverStyle").unwrap_or("aurora");
    let raw_name = inv.param_str("archiveName").unwrap_or("secret_capsule");
    let base_name = sanitize_filename(
        raw_name
            .trim_end_matches(".png")
            .trim_end_matches(".html")
            .trim_end_matches(".htm")
            .trim_end_matches(".mevault"),
    );
    let note = inv.param_str("note").map(|s| s.to_string());
    let hint = inv.param_str("hint").map(|s| s.to_string());

    if mode == "self_html" {
        report_progress(&PluginProgress {
            message: "正在打包并加密生成离线 HTML 密信…".into(),
            percent: Some(30.0),
            show_in_task_panel: true,
            task_title: Some("封装密信胶囊".into()),
        });

        let mut files = Vec::new();
        let mut total_bytes = 0usize;
        for f in &inv.files {
            let p = Path::new(f.effective_path());
            if p.is_dir() {
                collect_input_files(p, &f.display_name(), &mut files, &mut total_bytes, MAX_HTML_PLAIN_BYTES)?;
            } else {
                let bytes = fs::read(p).map_err(|e| format!("读取 {} 失败：{e}", f.display_name()))?;
                total_bytes += bytes.len();
                if total_bytes > MAX_HTML_PLAIN_BYTES {
                    return Err(format!(
                        "浏览器自解压 HTML 密信总大小上限为 {} MB，更大文件请切换到「图种隐身 (.png)」模式。",
                        MAX_HTML_PLAIN_BYTES / (1024 * 1024)
                    ));
                }
                files.push((f.display_name(), bytes));
            }
        }
        if files.is_empty() {
            return Err("选中的目录中没有可封装的文件。".into());
        }

        let item_count = files.len();
        let bundle = encode_meb1_bundle(&files)?;
        report_progress(&PluginProgress {
            message: "正在执行 AES-256-GCM 认证加密…".into(),
            percent: Some(70.0),
            show_in_task_panel: true,
            task_title: Some("封装密信胶囊".into()),
        });

        let (capsule, hdr_bytes, ciphertext) = encrypt_capsule(
            &bundle,
            password,
            "self_html",
            "meb1",
            note.clone(),
            hint.clone(),
            item_count,
        )?;
        let html = html_capsule::build_self_decrypt_html(
            &base_name,
            note.as_deref(),
            hint.as_deref(),
            item_count,
            &capsule,
            &hdr_bytes,
            &ciphertext,
        );
        let suggested = format!("{base_name}.html");
        let out_path = format!("/work/{suggested}");
        fs::write(&out_path, html.as_bytes()).map_err(|e| format!("写入 HTML 密信失败：{e}"))?;

        return Ok(PluginResult {
            outputs: vec![PluginOutput {
                path: out_path,
                suggested_name: suggested.clone(),
                source_path: inv.files.first().map(|f| f.path.clone()),
                subdirectory: None,
            }],
            notification: Some(format!("已生成浏览器离线自解压密信：{suggested}")),
            result_view: Some(PluginResultViewSchema {
                title: "浏览器自解压密信已生成".into(),
                summary: Some("对方无需安装任何软件，在 Mac / Windows / 手机浏览器中双击打开输入口令即可完全离线解密并预览下载。".into()),
                items: vec![
                    PluginResultItem { label: "输出文件".into(), value: suggested, copyable: true },
                    PluginResultItem { label: "封装模式".into(), value: "浏览器零依赖离线自解压 (.html)".into(), copyable: false },
                    PluginResultItem { label: "隐藏文件数".into(), value: format!("{item_count} 个文件（文件名已全隐藏）"), copyable: false },
                    PluginResultItem { label: "密信体积".into(), value: format!("{} 字节", html.len()), copyable: false },
                    PluginResultItem { label: "加密规格".into(), value: format!("AES-256-GCM / PBKDF2-SHA256 ({PBKDF2_ITERS} 次迭代)"), copyable: true },
                ],
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    // Default: Stego PNG mode
    report_progress(&PluginProgress {
        message: "正在打包原始文件…".into(),
        percent: Some(25.0),
        show_in_task_panel: true,
        task_title: Some("封装图种密信".into()),
    });

    let sources: Vec<&str> = inv.files.iter().map(|f| f.effective_path()).collect();
    let zip_path = "/work/plain.zip";
    let zip_info = host::zip_create(&sources, zip_path)?;
    let entry_count = zip_info
        .get("entries")
        .and_then(|v| v.as_u64())
        .unwrap_or(inv.files.len() as u64) as usize;

    report_progress(&PluginProgress {
        message: "正在绘制伪装封面图并执行 AES-256-GCM 加密…".into(),
        percent: Some(60.0),
        show_in_task_panel: true,
        task_title: Some("封装图种密信".into()),
    });

    let plain_zip = fs::read(zip_path).map_err(|e| format!("读取临时打包数据失败：{e}"))?;
    let (capsule, _, _) = encrypt_capsule(
        &plain_zip,
        password,
        "stego_png",
        "zip",
        note,
        hint,
        entry_count,
    )?;

    let cover_png = render_cover_png(cover_style, "/work/cover_raw.png")?;
    let stego_png = png_stego::embed_in_png(&cover_png, &capsule)?;
    let suggested = format!("{base_name}.png");
    let out_path = format!("/work/{suggested}");
    fs::write(&out_path, &stego_png).map_err(|e| format!("写入图种 PNG 失败：{e}"))?;

    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: inv.files.first().map(|f| f.path.clone()),
            subdirectory: None,
        }],
        notification: Some(format!("已将 {entry_count} 个文件隐身藏入 {suggested}")),
        result_view: Some(PluginResultViewSchema {
            title: "图种隐身密信已生成".into(),
            summary: Some("表面是一张正常预览的艺术 PNG 图片（所有文件名与内容完全隐身）。转发时请勾选「原图」避免社交软件二次压缩。".into()),
            items: vec![
                PluginResultItem { label: "输出图片".into(), value: suggested, copyable: true },
                PluginResultItem { label: "封装模式".into(), value: "图种隐身 PNG（标准 meVt 私有块 + CRC32）".into(), copyable: false },
                PluginResultItem { label: "隐藏文件数".into(), value: format!("{entry_count} 个文件（文件名已全隐藏）"), copyable: false },
                PluginResultItem { label: "成图大小".into(), value: format!("{} 字节", stego_png.len()), copyable: false },
                PluginResultItem { label: "加密规格".into(), value: format!("AES-256-GCM / PBKDF2-SHA256 ({PBKDF2_ITERS} 次迭代)"), copyable: true },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn collect_files_recursively(dir: &Path, base_rel: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = if base_rel.is_empty() { name.clone() } else { format!("{base_rel}/{name}") };
        if path.is_dir() {
            collect_files_recursively(&path, &rel, out)?;
        } else if path.is_file() {
            out.push((path.to_string_lossy().to_string(), rel));
        }
    }
    Ok(())
}

fn strip_known_ext(name: &str) -> String {
    for ext in [".png", ".PNG", ".html", ".htm", ".HTML", ".HTM", ".mevault"] {
        if let Some(s) = name.strip_suffix(ext) {
            return s.to_string();
        }
    }
    name.to_string()
}

fn execute_decrypt(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let file = inv.files.first().ok_or("未选择密信文件")?;
    let password = inv.param_str("password").unwrap_or("");
    if password.is_empty() {
        return Err("请输入解密口令。".to_string());
    }

    report_progress(&PluginProgress {
        message: "正在校验封签与口令并解密…".into(),
        percent: Some(35.0),
        show_in_task_panel: true,
        task_title: Some("解密密信胶囊".into()),
    });

    let raw_data = fs::read(file.effective_path()).map_err(|e| format!("读取文件失败：{e}"))?;
    let capsule_data = extract_capsule_from_file(&raw_data)?;
    let (hdr, plain) = decrypt_bytes(&capsule_data, password)?;

    let stem = strip_known_ext(&file.display_name());
    let subdir_name = format!("{stem}_decrypted");
    let extract_root = "/work/extracted";
    let _ = fs::remove_dir_all(extract_root);
    fs::create_dir_all(extract_root).map_err(|e| format!("创建临时目录失败：{e}"))?;

    let mut extracted_files: Vec<(String, String)> = Vec::new();
    let zip_path = "/work/decrypted.zip";

    if plain.starts_with(BUNDLE_MAGIC) {
        let bundle_files = decode_meb1_bundle(&plain)?;
        for (rel, bytes) in bundle_files {
            let safe_rel = rel.trim_start_matches('/');
            if safe_rel.contains("..") {
                return Err("检测到不安全的相对路径，已拒绝解压。".into());
            }
            let target = Path::new(extract_root).join(safe_rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建子目录失败：{e}"))?;
            }
            fs::write(&target, &bytes).map_err(|e| format!("写出 {safe_rel} 失败：{e}"))?;
            extracted_files.push((target.to_string_lossy().to_string(), safe_rel.to_string()));
        }
        if extracted_files.iter().any(|(_, rel)| rel.contains('/')) {
            let _ = host::zip_create(&[extract_root], zip_path)?;
        }
    } else {
        fs::write(zip_path, &plain).map_err(|e| format!("写入临时解密包失败：{e}"))?;
        host::zip_extract(zip_path, extract_root)?;
        collect_files_recursively(Path::new(extract_root), "", &mut extracted_files)?;
    }

    let mut outputs = Vec::new();
    let has_nested = extracted_files.iter().any(|(_, rel)| rel.contains('/'));
    if has_nested {
        outputs.push(PluginOutput {
            path: zip_path.to_string(),
            suggested_name: format!("{stem}_decrypted.zip"),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
    } else {
        for (abs, rel) in &extracted_files {
            outputs.push(PluginOutput {
                path: abs.clone(),
                suggested_name: rel.clone(),
                source_path: Some(file.path.clone()),
                subdirectory: Some(subdir_name.clone()),
            });
        }
    }

    let mut items = vec![PluginResultItem {
        label: "来源类型".into(),
        value: mode_label(hdr.mode.as_deref()).into(),
        copyable: false,
    }];
    if let Some(n) = hdr.note.as_deref().filter(|s| !s.trim().is_empty()) {
        items.push(PluginResultItem {
            label: "防篡改封签".into(),
            value: n.to_string(),
            copyable: true,
        });
    }
    for (_, rel) in extracted_files.iter().take(20) {
        items.push(PluginResultItem {
            label: "已还原文件".into(),
            value: rel.clone(),
            copyable: true,
        });
    }

    Ok(PluginResult {
        outputs,
        notification: Some(format!("解密成功：共还原 {} 个文件", extracted_files.len())),
        result_view: Some(PluginResultViewSchema {
            title: "密信胶囊解密成功".into(),
            summary: Some(if has_nested {
                "密信包含多层目录结构，已完整还原为标准 ZIP 压缩包。".into()
            } else {
                format!("已还原 {} 个文件到目录「{subdir_name}」。", extracted_files.len())
            }),
            items,
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_valid_png() -> Vec<u8> {
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        // IHDR (1x1 RGBA)
        let ihdr: [u8; 13] = [0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0];
        png.extend_from_slice(&(ihdr.len() as u32).to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&ihdr);
        let mut c = b"IHDR".to_vec();
        c.extend_from_slice(&ihdr);
        png.extend_from_slice(&png_stego::crc32(&c).to_be_bytes());
        // IEND
        png.extend_from_slice(&0u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&png_stego::crc32(b"IEND").to_be_bytes());
        png
    }

    #[test]
    fn stego_png_and_html_roundtrip_and_tamper_rejection() {
        let files = vec![
            ("secret.txt".into(), b"hello confidential world".to_vec()),
            ("nested/doc.md".into(), b"# Top Secret".to_vec()),
        ];
        let bundle = encode_meb1_bundle(&files).unwrap();
        let (capsule, hdr_bytes, ct) = encrypt_capsule(
            &bundle,
            "S3cur3!Pass",
            "stego_png",
            "meb1",
            Some("发给财务部".into()),
            Some("测试提示".into()),
            2,
        )
        .unwrap();

        // 1. Stego PNG embed + extract + decrypt
        let base_png = minimal_valid_png();
        assert!(png_stego::extract_from_png(&base_png).unwrap().is_none());
        let stego = png_stego::embed_in_png(&base_png, &capsule).unwrap();
        assert!(png_stego::is_png(&stego));
        let extracted = png_stego::extract_from_png(&stego).unwrap().unwrap();
        assert_eq!(extracted, capsule);
        let (hdr, plain) = decrypt_bytes(&extracted, "S3cur3!Pass").unwrap();
        assert_eq!(hdr.note.as_deref(), Some("发给财务部"));
        assert_eq!(hdr.hint.as_deref(), Some("测试提示"));
        assert_eq!(decode_meb1_bundle(&plain).unwrap(), files);

        // 2. Corrupted PNG chunk CRC rejected
        let mut bad_stego = stego.clone();
        let mid = bad_stego.len() - 20;
        bad_stego[mid] ^= 0xFF;
        assert!(png_stego::extract_from_png(&bad_stego).is_err());

        // 3. Wrong password rejected
        assert!(decrypt_bytes(&capsule, "WrongPass").unwrap_err().contains("口令错误"));

        // 4. Tampered header note fails GCM AAD authentication
        let mut tampered_cap = capsule.clone();
        let pos = tampered_cap
            .windows("测试提示".len())
            .position(|w| w == "测试提示".as_bytes())
            .unwrap();
        tampered_cap[pos] ^= 0x01;
        assert!(decrypt_bytes(&tampered_cap, "S3cur3!Pass").is_err());

        // 5. Self-decrypt HTML embed + extract roundtrip
        let html = html_capsule::build_self_decrypt_html(
            "机密报告",
            Some("发给财务部"),
            Some("测试提示"),
            2,
            &capsule,
            &hdr_bytes,
            &ct,
        );
        let from_html = html_capsule::extract_from_html(&html).unwrap();
        assert_eq!(from_html, capsule);
    }
}
