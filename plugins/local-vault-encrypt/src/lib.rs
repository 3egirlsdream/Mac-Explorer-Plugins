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

const MAGIC: &[u8; 5] = b"MEVT\x01";
const PBKDF2_ITERS: u32 = 60_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultHeader {
    version: u32,
    cipher: String,
    kdf: String,
    iterations: u32,
    salt_b64: String,
    nonce_b64: String,
    hint: Option<String>,
    item_count: usize,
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

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    match inv.command_id.as_str() {
        "encrypt" => {
            let default_name = inv
                .files
                .first()
                .map(|f| {
                    let n = f.display_name();
                    n.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or(n)
                })
                .unwrap_or_else(|| "vault".to_string());
            Ok(PluginPreparation {
                form: Some(PluginFormSchema {
                    title: "加密为本地保险箱".to_string(),
                    subtitle: Some(format!("将使用 AES-256-GCM 加密已选中的 {} 项内容。", inv.files.len())),
                    submit_label: Some("立即加密".to_string()),
                    fields: vec![
                        PluginFormField { id: "archiveName".into(), field_type: "text".into(), label: "保险箱文件名".into(), default: Some(json!(default_name)), suffix: Some(".mevault".into()), required: true, ..Default::default() },
                        PluginFormField { id: "password".into(), field_type: "password".into(), label: "加密密码".into(), placeholder: Some("请输入高强度密码".into()), required: true, ..Default::default() },
                        PluginFormField { id: "confirmPassword".into(), field_type: "password".into(), label: "确认密码".into(), placeholder: Some("再次输入同一密码".into()), required: true, ..Default::default() },
                        PluginFormField { id: "hint".into(), field_type: "text".into(), label: "密码提示（可选明文）".into(), placeholder: Some("例如：常用四位纪念日 + 缩写".into()), ..Default::default() },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            })
        }
        "decrypt" => {
            let file = inv.files.first().ok_or("未选择保险箱文件")?;
            let subtitle = match fs::read(file.effective_path()).ok().and_then(|b| parse_vault(&b).ok().map(|(hdr, _, _)| hdr)) {
                Some(hdr) => match hdr.hint.filter(|h| !h.trim().is_empty()) {
                    Some(h) => format!("密码提示：{h}（包含 {} 项打包内容）", hdr.item_count),
                    None => format!("AES-256-GCM 加密保险箱（包含 {} 项打包内容）", hdr.item_count),
                },
                None => "输入加密时设置的密码以验证并还原文件。".to_string(),
            };
            Ok(PluginPreparation {
                form: Some(PluginFormSchema {
                    title: format!("解密 {}", file.display_name()),
                    subtitle: Some(subtitle),
                    submit_label: Some("解密还原".to_string()),
                    fields: vec![PluginFormField {
                        id: "password".into(),
                        field_type: "password".into(),
                        label: "保险箱密码".into(),
                        placeholder: Some("请输入解密密码".into()),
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

pub fn encrypt_bytes(plain: &[u8], password: &str, hint: Option<String>, item_count: usize) -> Result<Vec<u8>, String> {
    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    getrandom::getrandom(&mut salt).map_err(|e| format!("生成随机盐失败：{e}"))?;
    getrandom::getrandom(&mut nonce_bytes).map_err(|e| format!("生成随机 Nonce 失败：{e}"))?;

    let mut key = [0u8; 32];
    pbkdf2::<Hmac<Sha256>>(password.as_bytes(), &salt, PBKDF2_ITERS, &mut key)
        .map_err(|e| format!("密钥派生失败：{e}"))?;

    let header = VaultHeader {
        version: 1,
        cipher: "AES-256-GCM".to_string(),
        kdf: "PBKDF2-HMAC-SHA256".to_string(),
        iterations: PBKDF2_ITERS,
        salt_b64: B64.encode(salt),
        nonce_b64: B64.encode(nonce_bytes),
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

    let mut out = Vec::with_capacity(MAGIC.len() + 4 + hdr_bytes.len() + ciphertext.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(hdr_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(&hdr_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn parse_vault(data: &[u8]) -> Result<(VaultHeader, &[u8], &[u8]), String> {
    if data.len() < MAGIC.len() + 4 || &data[..MAGIC.len()] != MAGIC {
        return Err("不是有效的 .mevault 加密保险箱文件。".to_string());
    }
    let hdr_len = u32::from_be_bytes(data[5..9].try_into().unwrap()) as usize;
    if hdr_len == 0 || 9 + hdr_len > data.len() {
        return Err("保险箱文件头损坏。".to_string());
    }
    let hdr_bytes = &data[9..9 + hdr_len];
    let header: VaultHeader =
        serde_json::from_slice(hdr_bytes).map_err(|e| format!("保险箱头解析失败：{e}"))?;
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
        .map_err(|_| "密码错误或保险箱文件已被篡改，校验未通过。".to_string())?;
    Ok((header, plain))
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '\0'))
        .collect();
    if cleaned.is_empty() { "vault".to_string() } else { cleaned }
}

fn execute_encrypt(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let password = inv.param_str("password").unwrap_or("");
    let confirm = inv.param_str("confirmPassword").unwrap_or("");
    if password.is_empty() {
        return Err("请输入加密密码。".to_string());
    }
    if password != confirm {
        return Err("两次输入的密码不一致，请重新输入。".to_string());
    }
    let raw_name = inv.param_str("archiveName").unwrap_or("vault");
    let base_name = sanitize_filename(raw_name.trim_end_matches(".mevault"));
    let hint = inv.param_str("hint").map(|s| s.to_string());

    report_progress(&PluginProgress {
        message: "正在打包文件…".into(),
        percent: Some(25.0),
        show_in_task_panel: true,
        task_title: Some("加密本地保险箱".into()),
    });

    let sources: Vec<&str> = inv.files.iter().map(|f| f.effective_path()).collect();
    let zip_path = "/work/plain.zip";
    let zip_info = host::zip_create(&sources, zip_path)?;
    let entry_count = zip_info.get("entries").and_then(|v| v.as_u64()).unwrap_or(inv.files.len() as u64) as usize;

    report_progress(&PluginProgress {
        message: "正在使用 AES-256-GCM 加密…".into(),
        percent: Some(65.0),
        show_in_task_panel: true,
        task_title: Some("加密本地保险箱".into()),
    });

    let plain = fs::read(zip_path).map_err(|e| format!("读取临时压缩包失败：{e}"))?;
    let vault = encrypt_bytes(&plain, password, hint, entry_count)?;
    let out_path = format!("/work/{base_name}.mevault");
    fs::write(&out_path, &vault).map_err(|e| format!("写入保险箱失败：{e}"))?;

    let suggested = format!("{base_name}.mevault");
    Ok(PluginResult {
        outputs: vec![PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: inv.files.first().map(|f| f.path.clone()),
            subdirectory: None,
        }],
        notification: Some(format!("已加密生成 {suggested}")),
        result_view: Some(PluginResultViewSchema {
            title: "保险箱加密完成".into(),
            summary: Some("文件已使用 AES-256-GCM + PBKDF2-HMAC-SHA256 认证加密。".into()),
            items: vec![
                PluginResultItem { label: "输出文件".into(), value: suggested, copyable: true },
                PluginResultItem { label: "加密条目数".into(), value: format!("{entry_count} 个文件"), copyable: false },
                PluginResultItem { label: "加密后大小".into(), value: format!("{} 字节", vault.len()), copyable: false },
                PluginResultItem { label: "算法规格".into(), value: format!("AES-256-GCM / PBKDF2-SHA256 ({PBKDF2_ITERS} 次迭代)"), copyable: true },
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

fn execute_decrypt(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let file = inv.files.first().ok_or("未选择保险箱文件")?;
    let password = inv.param_str("password").unwrap_or("");
    if password.is_empty() {
        return Err("请输入解密密码。".to_string());
    }

    report_progress(&PluginProgress {
        message: "正在校验密码并解密…".into(),
        percent: Some(35.0),
        show_in_task_panel: true,
        task_title: Some("解密本地保险箱".into()),
    });

    let vault_data = fs::read(file.effective_path()).map_err(|e| format!("读取保险箱失败：{e}"))?;
    let (_hdr, plain_zip) = decrypt_bytes(&vault_data, password)?;

    let zip_path = "/work/decrypted.zip";
    fs::write(zip_path, &plain_zip).map_err(|e| format!("写入临时解密包失败：{e}"))?;

    let extract_root = "/work/extracted";
    host::zip_extract(zip_path, extract_root)?;

    let stem = file
        .display_name()
        .strip_suffix(".mevault")
        .unwrap_or(&file.display_name())
        .to_string();
    let subdir_name = format!("{stem}_decrypted");

    let mut extracted_files = Vec::new();
    collect_files_recursively(Path::new(extract_root), "", &mut extracted_files)?;

    // Note: PluginOutput.subdirectory supports single-level directory; if the archive had nested paths,
    // preserve flattened or also provide the decrypted ZIP when nested folders exist.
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

    Ok(PluginResult {
        outputs,
        notification: Some(format!("解密成功：共还原 {} 个文件", extracted_files.len())),
        result_view: Some(PluginResultViewSchema {
            title: "保险箱解密成功".into(),
            summary: Some(if has_nested {
                "保险箱包含多层子目录，已还原为标准 ZIP 压缩包以完整保留目录层级。".into()
            } else {
                format!("已还原 {} 个文件到目录「{subdir_name}」。", extracted_files.len())
            }),
            items: extracted_files
                .iter()
                .take(20)
                .map(|(_, rel)| PluginResultItem {
                    label: "文件".into(),
                    value: rel.clone(),
                    copyable: true,
                })
                .collect(),
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_roundtrip_and_wrong_password_rejection() {
        let payload = b"secret zip payload bytes 1234567890";
        let vault = encrypt_bytes(payload, "MyStr0ng!Pass", Some("test hint".into()), 3).unwrap();
        let (hdr, plain) = decrypt_bytes(&vault, "MyStr0ng!Pass").unwrap();
        assert_eq!(plain, payload);
        assert_eq!(hdr.hint.as_deref(), Some("test hint"));
        assert_eq!(hdr.item_count, 3);

        let err = decrypt_bytes(&vault, "WrongPass").unwrap_err();
        assert!(err.contains("密码错误"));
    }
}
