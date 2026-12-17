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
    match inv.command_id.as_str() {
        "strip-image-exif" => Ok(PluginPreparation {
            form: Some(PluginFormSchema {
                title: "清除图片隐私信息（EXIF）".to_string(),
                subtitle: Some(format!("已选中 {} 张图片，将生成移除拍摄参数与元数据的干净副本。", inv.files.len())),
                submit_label: Some("开始清除".to_string()),
                fields: vec![
                    PluginFormField {
                        id: "format".to_string(),
                        field_type: "segmented".to_string(),
                        label: "输出格式".to_string(),
                        default: Some(json!("keep")),
                        options: Some(vec![
                            PluginSelectOption { value: "keep".into(), label: "保持原格式".into(), description: None },
                            PluginSelectOption { value: "Jpg".into(), label: "JPG".into(), description: None },
                            PluginSelectOption { value: "Png".into(), label: "PNG".into(), description: None },
                            PluginSelectOption { value: "Webp".into(), label: "WebP".into(), description: None },
                        ]),
                        ..Default::default()
                    },
                    PluginFormField {
                        id: "quality".to_string(),
                        field_type: "number".to_string(),
                        label: "有损压缩质量".to_string(),
                        default: Some(json!(92)),
                        min: Some(60.0),
                        max: Some(100.0),
                        step: Some(1.0),
                        suffix: Some("%".to_string()),
                        ..Default::default()
                    },
                    PluginFormField {
                        id: "suffix".to_string(),
                        field_type: "text".to_string(),
                        label: "文件名后缀".to_string(),
                        default: Some(json!("_clean")),
                        required: true,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        }),
        "redact-text" => Ok(PluginPreparation {
            form: Some(PluginFormSchema {
                title: "文本 / 日志敏感信息打码".to_string(),
                subtitle: Some(format!("已选中 {} 个文本文件，将保留原文件并生成脱敏副本。", inv.files.len())),
                submit_label: Some("生成脱敏副本".to_string()),
                sections: vec![
                    PluginFormSection {
                        title: Some("打码规则".to_string()),
                        description: None,
                        fields: vec![
                            PluginFormField { id: "maskPhone".into(), field_type: "toggle".into(), label: "中国大陆手机号（13x–19x）".into(), default: Some(json!(true)), ..Default::default() },
                            PluginFormField { id: "maskEmail".into(), field_type: "toggle".into(), label: "电子邮箱地址".into(), default: Some(json!(true)), ..Default::default() },
                            PluginFormField { id: "maskIdCard".into(), field_type: "toggle".into(), label: "18 位身份证号".into(), default: Some(json!(true)), ..Default::default() },
                            PluginFormField { id: "maskBankCard".into(), field_type: "toggle".into(), label: "银行卡号（16–19 位数字）".into(), default: Some(json!(true)), ..Default::default() },
                            PluginFormField { id: "maskSecrets".into(), field_type: "toggle".into(), label: "API Key / Token（sk-/ghp_/AKIA/Bearer）".into(), default: Some(json!(true)), ..Default::default() },
                        ],
                    },
                    PluginFormSection {
                        title: Some("输出设置".to_string()),
                        description: None,
                        fields: vec![
                            PluginFormField { id: "suffix".into(), field_type: "text".into(), label: "副本后缀".into(), default: Some(json!("_redacted")), required: true, ..Default::default() },
                        ],
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        }),
        other => Err(format!("未知命令：{other}")),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    match inv.command_id.as_str() {
        "strip-image-exif" => execute_strip_exif(inv),
        "redact-text" => execute_redact_text(inv),
        other => Err(format!("未知命令：{other}")),
    }
}

fn pick_target_format(selected: &str, file_name: &str) -> (&'static str, &'static str) {
    match selected {
        "Jpg" => ("Jpg", "jpg"),
        "Png" => ("Png", "png"),
        "Webp" => ("Webp", "webp"),
        _ => {
            let ext = file_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            match ext.as_str() {
                "png" => ("Png", "png"),
                "webp" => ("Webp", "webp"),
                "heic" | "heif" => ("Heic", "heic"),
                "tif" | "tiff" => ("Tiff", "tiff"),
                _ => ("Jpg", "jpg"),
            }
        }
    }
}

fn split_stem_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(idx) if idx > 0 => (&name[..idx], &name[idx..]),
        _ => (name, ""),
    }
}

fn execute_strip_exif(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let format_choice = inv.param_str("format").unwrap_or("keep");
    let quality = inv.param_i64("quality").unwrap_or(92).clamp(60, 100);
    let suffix = inv.param_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_clean");

    let mut outputs = Vec::new();
    let mut items = Vec::new();
    let total = inv.files.len();

    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        report_progress(&PluginProgress {
            message: format!("正在清除 EXIF：{name}"),
            percent: Some((idx as f64) * 100.0 / (total.max(1) as f64)),
            show_in_task_panel: total > 1,
            task_title: Some("清除图片隐私信息".into()),
        });

        let vpath = file.effective_path();
        let mut found_tags = Vec::new();
        if let Ok(exif) = host::exif_read_typed(vpath) {
            if let Some(m) = exif.make { found_tags.push(format!("品牌:{m}")); }
            if let Some(m) = exif.model { found_tags.push(format!("机型:{m}")); }
            if let Some(l) = exif.lens_model { found_tags.push(format!("镜头:{l}")); }
            if let Some(d) = exif.date_time_original.or(exif.date_time) { found_tags.push(format!("时间:{d}")); }
            if let Some(s) = exif.software { found_tags.push(format!("软件:{s}")); }
        }

        let (fmt, ext) = pick_target_format(format_choice, &name);
        let conv = host::image_convert(&json!({
            "input": vpath,
            "format": fmt,
            "workSubdir": format!("clean_{idx}"),
            "options": {
                "quality": quality,
                "resizeMode": "original",
                "stripMetadata": true
            }
        }))?;

        let out_path = conv
            .get("outputPath")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("宿主未返回输出路径：{name}"))?
            .to_string();

        let (stem, _) = split_stem_ext(&name);
        let suggested = format!("{stem}{suffix}.{ext}");
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });

        let detail = if found_tags.is_empty() {
            format!("已重存为 {suggested}（原图无可见相机 EXIF）")
        } else {
            format!("已移除 {} 项元数据（{}）→ {suggested}", found_tags.len(), found_tags.join(" / "))
        };
        items.push(PluginResultItem {
            label: name,
            value: detail,
            copyable: true,
        });
    }

    Ok(PluginResult {
        outputs,
        notification: Some(format!("已清除 {} 张图片的 EXIF 隐私信息", total)),
        result_view: Some(PluginResultViewSchema {
            title: "图片隐私清除完成".to_string(),
            summary: Some("已保留原始图片，并生成清除元数据后的安全副本。".to_string()),
            items,
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct RedactStats {
    pub phones: usize,
    pub emails: usize,
    pub id_cards: usize,
    pub bank_cards: usize,
    pub secrets: usize,
}

impl RedactStats {
    pub fn total(&self) -> usize {
        self.phones + self.emails + self.id_cards + self.bank_cards + self.secrets
    }
}

#[derive(Clone, Copy)]
pub struct RedactOptions {
    pub phone: bool,
    pub email: bool,
    pub id_card: bool,
    pub bank_card: bool,
    pub secrets: bool,
}

pub fn redact_content(input: &str, opts: RedactOptions) -> (String, RedactStats) {
    let mut stats = RedactStats::default();
    let mut text = input.to_string();
    if opts.secrets {
        text = redact_secrets(&text, &mut stats.secrets);
    }
    if opts.email {
        text = redact_emails(&text, &mut stats.emails);
    }
    if opts.id_card {
        text = redact_id_cards(&text, &mut stats.id_cards);
    }
    if opts.bank_card {
        text = redact_bank_cards(&text, &mut stats.bank_cards);
    }
    if opts.phone {
        text = redact_phones(&text, &mut stats.phones);
    }
    (text, stats)
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

fn redact_secrets(input: &str, count: &mut usize) -> String {
    let prefixes = [
        "sk-proj-", "sk-ant-", "sk-", "ghp_", "gho_", "github_pat_", "AKIA", "xoxb-", "xoxp-",
        "AIza", "Bearer ",
    ];
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let mut matched = None;
        for p in &prefixes {
            if bytes[i..].starts_with(p.as_bytes()) {
                let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
                if prev_ok {
                    matched = Some(*p);
                    break;
                }
            }
        }
        if let Some(p) = matched {
            let start_tok = i + p.len();
            let mut end = start_tok;
            while end < bytes.len() && is_token_char(bytes[end]) {
                end += 1;
            }
            let min_tail = if p == "AKIA" { 12 } else { 10 };
            if end - start_tok >= min_tail {
                *count += 1;
                out.push_str(p);
                let visible_tail = 4.min(end - start_tok);
                out.push_str("********");
                out.push_str(&input[end - visible_tail..end]);
                i = end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_emails(input: &str, count: &mut usize) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' && !out.is_empty() {
            // Find local-part backward in `out`
            let out_bytes = out.as_bytes();
            let mut local_start = out_bytes.len();
            while local_start > 0 {
                let c = out_bytes[local_start - 1];
                if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'+') {
                    local_start -= 1;
                } else {
                    break;
                }
            }
            let local_len = out_bytes.len() - local_start;
            let mut dom_end = i + 1;
            let mut has_dot = false;
            while dom_end < bytes.len() {
                let c = bytes[dom_end];
                if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-') {
                    if c == b'.' {
                        has_dot = true;
                    }
                    dom_end += 1;
                } else {
                    break;
                }
            }
            let dom_len = dom_end - (i + 1);
            if local_len >= 1 && dom_len >= 4 && has_dot && bytes[dom_end - 1].is_ascii_alphabetic() {
                *count += 1;
                let first_char = out[local_start..].chars().next().unwrap();
                out.truncate(local_start);
                out.push(first_char);
                out.push_str("***@");
                out.push_str(&input[i + 1..dom_end]);
                i = dom_end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_id_cards(input: &str, count: &mut usize) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 18 <= bytes.len() {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let next_ok = i + 18 == bytes.len() || !bytes[i + 18].is_ascii_alphanumeric();
            if prev_ok
                && next_ok
                && matches!(bytes[i], b'1'..=b'8')
                && bytes[i..i + 17].iter().all(|b| b.is_ascii_digit())
                && (bytes[i + 17].is_ascii_digit() || matches!(bytes[i + 17], b'X' | b'x'))
            {
                let year: u32 = input[i + 6..i + 10].parse().unwrap_or(0);
                let month: u32 = input[i + 10..i + 12].parse().unwrap_or(0);
                let day: u32 = input[i + 12..i + 14].parse().unwrap_or(0);
                if (1900..=2099).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day) {
                    *count += 1;
                    out.push_str(&input[i..i + 3]);
                    out.push_str("***********");
                    out.push_str(&input[i + 14..i + 18]);
                    i += 18;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_bank_cards(input: &str, count: &mut usize) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let mut end = i;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let len = end - i;
            let next_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if prev_ok && next_ok && (16..=19).contains(&len) && matches!(bytes[i], b'3'..=b'6') {
                *count += 1;
                out.push_str(&input[i..i + 4]);
                out.push_str(&"*".repeat(len - 8));
                out.push_str(&input[end - 4..end]);
                i = end;
                continue;
            }
            out.push_str(&input[i..end]);
            i = end;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_phones(input: &str, count: &mut usize) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 11 <= bytes.len()
            && bytes[i] == b'1'
            && matches!(bytes[i + 1], b'3'..=b'9')
            && bytes[i..i + 11].iter().all(|b| b.is_ascii_digit())
        {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let next_ok = i + 11 == bytes.len() || !bytes[i + 11].is_ascii_alphanumeric();
            if prev_ok && next_ok {
                *count += 1;
                out.push_str(&input[i..i + 3]);
                out.push_str("****");
                out.push_str(&input[i + 7..i + 11]);
                i += 11;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn execute_redact_text(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let opts = RedactOptions {
        phone: inv.param_bool("maskPhone").unwrap_or(true),
        email: inv.param_bool("maskEmail").unwrap_or(true),
        id_card: inv.param_bool("maskIdCard").unwrap_or(true),
        bank_card: inv.param_bool("maskBankCard").unwrap_or(true),
        secrets: inv.param_bool("maskSecrets").unwrap_or(true),
    };
    let suffix = inv.param_str("suffix").filter(|s| !s.is_empty()).unwrap_or("_redacted");

    let mut outputs = Vec::new();
    let mut items = Vec::new();
    let mut grand_total = 0usize;

    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let raw = fs::read_to_string(file.effective_path())
            .map_err(|e| format!("无法按 UTF-8 文本读取 {name}：{e}"))?;
        let (redacted, stats) = redact_content(&raw, opts);
        grand_total += stats.total();

        let out_dir = format!("/work/redact_{idx}");
        fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
        let out_path = format!("{out_dir}/output.txt");
        fs::write(&out_path, redacted).map_err(|e| e.to_string())?;

        let (stem, ext) = split_stem_ext(&name);
        let ext = if ext.is_empty() { ".txt" } else { ext };
        let suggested = format!("{stem}{suffix}{ext}");
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: suggested.clone(),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
        items.push(PluginResultItem {
            label: name,
            value: format!(
                "共打码 {} 处（手机 {} / 邮箱 {} / 身份证 {} / 银行卡 {} / 密钥 {}）→ {}",
                stats.total(), stats.phones, stats.emails, stats.id_cards, stats.bank_cards, stats.secrets, suggested
            ),
            copyable: true,
        });
    }

    Ok(PluginResult {
        outputs,
        notification: Some(format!("脱敏完成：共打码 {} 处敏感信息", grand_total)),
        result_view: Some(PluginResultViewSchema {
            title: "敏感信息脱敏完成".to_string(),
            summary: Some(format!("处理 {} 个文件，累计打码 {} 处敏感信息。", inv.files.len(), grand_total)),
            items,
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_all_sensitive_categories() {
        let sample = "Phone: 13812345678\nEmail: alice.wang@example.com\nID: 11010119900307123X\nCard: 6222021234567890123\nKey: sk-proj-abc1234567890XYZ9876\nGH: ghp_1234567890abcdef123456\n";
        let (out, stats) = redact_content(
            sample,
            RedactOptions { phone: true, email: true, id_card: true, bank_card: true, secrets: true },
        );
        assert_eq!(stats.phones, 1);
        assert_eq!(stats.emails, 1);
        assert_eq!(stats.id_cards, 1);
        assert_eq!(stats.bank_cards, 1);
        assert_eq!(stats.secrets, 2);
        assert!(out.contains("138****5678"));
        assert!(out.contains("a***@example.com"));
        assert!(out.contains("110***********123X"));
        assert!(out.contains("6222***********0123"));
        assert!(!out.contains("abc1234567890"));
        assert!(!out.contains("1234567890abcdef"));
    }
}
