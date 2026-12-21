use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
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
    Ok(PluginPreparation {
        form: Some(PluginFormSchema {
            title: "生成代码 / 笔记分享卡片".into(),
            subtitle: Some(format!("已选中 {} 个文件，将渲染带语法着色的高清 PNG 分享图。", inv.files.len())),
            submit_label: Some("生成卡片".into()),
            fields: vec![
                PluginFormField {
                    id: "theme".into(),
                    field_type: "segmented".into(),
                    label: "主题配色".into(),
                    default: Some(json!("dark")),
                    options: Some(vec![
                        PluginSelectOption { value: "dark".into(), label: "暗夜终端".into(), description: None },
                        PluginSelectOption { value: "light".into(), label: "浅色清雅".into(), description: None },
                        PluginSelectOption { value: "nord".into(), label: "北欧深蓝".into(), description: None },
                    ]),
                    ..Default::default()
                },
                PluginFormField { id: "fontSize".into(), field_type: "number".into(), label: "代码字号".into(), default: Some(json!(20)), min: Some(14.0), max: Some(32.0), step: Some(1.0), suffix: Some("px".into()), ..Default::default() },
                PluginFormField { id: "maxLines".into(), field_type: "number".into(), label: "最多渲染行数".into(), default: Some(json!(50)), min: Some(10.0), max: Some(120.0), step: Some(5.0), ..Default::default() },
                PluginFormField { id: "showLineNumbers".into(), field_type: "toggle".into(), label: "显示行号".into(), default: Some(json!(true)), ..Default::default() },
            ],
            ..Default::default()
        }),
        ..Default::default()
    })
}

struct Palette {
    bg_start: &'static str,
    bg_end: &'static str,
    card_bg: &'static str,
    fg: &'static str,
    muted: &'static str,
    keyword: &'static str,
    string: &'static str,
    comment: &'static str,
    number: &'static str,
}

fn palette(theme: &str) -> Palette {
    match theme {
        "light" => Palette {
            bg_start: "#FFE0F2FE", bg_end: "#FFEDE9FE", card_bg: "#FFFFFFFF",
            fg: "#FF1E293B", muted: "#FF94A3B8", keyword: "#FF7C3AED",
            string: "#FF059669", comment: "#FF94A3B8", number: "#FFD97706",
        },
        "nord" => Palette {
            bg_start: "#FF38BDF8", bg_end: "#FF1E3A8A", card_bg: "#FF2E3440",
            fg: "#FFECEFF4", muted: "#FF616E88", keyword: "#FF81A1C1",
            string: "#FFA3BE8C", comment: "#FF616E88", number: "#FFB48EAD",
        },
        _ => Palette {
            bg_start: "#FF6366F1", bg_end: "#FFEC4899", card_bg: "#FF18181B",
            fg: "#FFF4F4F5", muted: "#FF71717A", keyword: "#FFC084FC",
            string: "#FF4ADE80", comment: "#FF71717A", number: "#FFFBBF24",
        },
    }
}

fn is_keyword(w: &str) -> bool {
    matches!(
        w,
        "fn" | "pub" | "let" | "mut" | "const" | "use" | "mod" | "struct" | "enum" | "impl"
            | "match" | "if" | "else" | "for" | "while" | "return" | "async" | "await"
            | "function" | "export" | "import" | "from" | "class" | "interface" | "type"
            | "def" | "with" | "try" | "except" | "public" | "private" | "static" | "void"
            | "var" | "true" | "false" | "null" | "None" | "Some" | "Ok" | "Err" | "Result"
    )
}

const DEFAULT_CODE_FONT_FAMILY: &str = "Menlo";

fn resolve_code_font_family() -> &'static str {
    match host::path_info(".").map(|info| info.platform).ok().as_deref() {
        Some("windows") => "Consolas",
        _ => DEFAULT_CODE_FONT_FAMILY,
    }
}

fn push_span(
    out: &mut Vec<Value>,
    text: &str,
    color: &str,
    italic: bool,
    font_weight: Option<&str>,
    code_font: &str,
) {
    if text.is_empty() {
        return;
    }
    let mut chars = text.chars().peekable();
    while let Some(&first) = chars.peek() {
        let is_ascii = first.is_ascii();
        let mut run = String::new();
        while let Some(&ch) = chars.peek() {
            if ch.is_ascii() != is_ascii {
                break;
            }
            run.push(ch);
            chars.next();
        }
        let mut span = json!({ "text": run, "color": color });
        if is_ascii {
            span["fontFamily"] = json!(code_font);
        }
        if italic {
            span["italic"] = json!(true);
        }
        if let Some(weight) = font_weight {
            span["fontWeight"] = json!(weight);
        }
        out.push(span);
    }
}

fn estimate_line_width(line: &str, font_size: f64) -> f64 {
    line.chars()
        .map(|ch| {
            if ch.is_ascii() {
                font_size * 0.61
            } else {
                font_size * 1.02
            }
        })
        .sum()
}

pub fn tokenize_line(line: &str, theme: &str) -> Vec<Value> {
    tokenize_line_with_font(line, theme, DEFAULT_CODE_FONT_FAMILY)
}

pub fn tokenize_line_with_font(line: &str, theme: &str, code_font: &str) -> Vec<Value> {
    let p = palette(theme);
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with("--") {
        let mut spans = Vec::new();
        push_span(&mut spans, line, p.comment, true, None, code_font);
        return spans;
    }
    let mut spans = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut plain = String::new();

    let flush_plain = |buf: &mut String, out: &mut Vec<Value>, color: &str| {
        if !buf.is_empty() {
            let text = std::mem::take(buf);
            push_span(out, &text, color, false, None, code_font);
        }
    };

    while i < chars.len() {
        let ch = chars[i];
        if ch == '"' || ch == '\'' {
            flush_plain(&mut plain, &mut spans, p.fg);
            let quote = ch;
            let mut s = String::new();
            s.push(ch);
            i += 1;
            while i < chars.len() {
                s.push(chars[i]);
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                    s.push(chars[i]);
                } else if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            push_span(&mut spans, &s, p.string, false, None, code_font);
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            flush_plain(&mut plain, &mut spans, p.fg);
            let rest: String = chars[i..].iter().collect();
            push_span(&mut spans, &rest, p.comment, true, None, code_font);
            break;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if is_keyword(&word) {
                flush_plain(&mut plain, &mut spans, p.fg);
                push_span(&mut spans, &word, p.keyword, false, Some("semibold"), code_font);
            } else {
                plain.push_str(&word);
            }
            continue;
        }
        if ch.is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num: String = chars[start..i].iter().collect();
            flush_plain(&mut plain, &mut spans, p.fg);
            push_span(&mut spans, &num, p.number, false, None, code_font);
            continue;
        }
        plain.push(ch);
        i += 1;
    }
    flush_plain(&mut plain, &mut spans, p.fg);
    if spans.is_empty() {
        push_span(&mut spans, " ", p.fg, false, None, code_font);
    }
    spans
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let theme = inv.param_str("theme").unwrap_or("dark");
    let font_size = inv.param_i64("fontSize").unwrap_or(20).clamp(14, 32) as i32;
    let max_lines = inv.param_i64("maxLines").unwrap_or(50).clamp(10, 120) as usize;
    let show_ln = inv.param_bool("showLineNumbers").unwrap_or(true);
    let p = palette(theme);
    let code_font = resolve_code_font_family();

    let mut outputs = Vec::new();
    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let raw = fs::read_to_string(file.effective_path())
            .map_err(|e| format!("无法按 UTF-8 读取 {name}：{e}"))?;
        let mut lines: Vec<String> = raw
            .lines()
            .take(max_lines)
            .map(|l| l.replace('\t', "    "))
            .collect();
        let truncated = raw.lines().count() > max_lines;
        if truncated {
            lines.push(format!("// ... 其余 {} 行已省略", raw.lines().count() - max_lines));
        }
        if lines.is_empty() {
            lines.push("// (空文件)".into());
        }

        let max_line_w = lines
            .iter()
            .map(|l| estimate_line_width(l, font_size as f64))
            .fold(0.0_f64, f64::max);
        let line_h = (font_size as f64 * 1.55) as i32;
        let ln_col_w = if show_ln { 56 } else { 0 };
        let card_pad = 32;
        let card_w = (max_line_w.ceil() as i32 + ln_col_w + card_pad * 2).clamp(640, 2200);
        let bar_h = 48;
        let card_h = bar_h + (lines.len() as i32) * line_h + card_pad * 2;
        let outer_pad = 72;
        let canvas_w = card_w + outer_pad * 2;
        let canvas_h = card_h + outer_pad * 2;

        let dots_svg = "<svg xmlns='http://www.w3.org/2000/svg' width='68' height='16' viewBox='0 0 68 16'>\
            <circle cx='8' cy='8' r='6' fill='#FF5F56'/>\
            <circle cx='28' cy='8' r='6' fill='#FFBD2E'/>\
            <circle cx='48' cy='8' r='6' fill='#27C93F'/>\
            </svg>";

        let mut layers = vec![
            json!({
                "type": "gradient", "x": 0, "y": 0, "width": canvas_w, "height": canvas_h,
                "startColor": p.bg_start, "endColor": p.bg_end, "direction": "vertical"
            }),
            json!({
                "type": "rect", "x": outer_pad, "y": outer_pad, "width": card_w, "height": card_h,
                "cornerRadius": 18, "color": p.card_bg,
                "strokeColor": "#26FFFFFF", "strokeWidth": 1.5,
                "shadow": { "dx": 0, "dy": 24, "blur": 48, "color": "#66000000", "only": false }
            }),
            json!({ "type": "svg", "svgText": dots_svg, "x": outer_pad + 20, "y": outer_pad + 16, "width": 68, "height": 16 }),
            json!({
                "type": "text", "text": name, "x": outer_pad + card_w / 2, "y": outer_pad + 14,
                "align": "center", "fontSize": 16, "fontWeight": "medium", "color": p.muted,
                "maxWidth": card_w - 180
            }),
        ];

        for (i, line) in lines.iter().enumerate() {
            let y = outer_pad + bar_h + card_pad / 2 + (i as i32) * line_h;
            if show_ln {
                layers.push(json!({
                    "type": "text",
                    "text": format!("{:>3}", i + 1),
                    "x": outer_pad + card_pad,
                    "y": y,
                    "fontFamily": code_font,
                    "fontSize": font_size,
                    "color": p.muted
                }));
            }
            let spans = tokenize_line_with_font(line, theme, code_font);
            layers.push(json!({
                "type": "text",
                "x": outer_pad + card_pad + ln_col_w,
                "y": y,
                "fontSize": font_size,
                "color": p.fg,
                "spans": spans
            }));
        }

        let out_path = format!("/work/code_card_{idx}.png");
        host::canvas_render(&json!({
            "width": canvas_w, "height": canvas_h,
            "backgroundColor": p.bg_start, "format": "png", "quality": 95,
            "output": out_path, "layers": layers
        }))?;

        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{stem}_card.png"),
            source_path: Some(file.path.clone()),
            subdirectory: None,
        });
    }

    Ok(PluginResult {
        notification: Some(format!("已生成 {} 张代码分享卡片", outputs.len())),
        outputs,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_highlights_keywords_strings_and_comments() {
        let spans = tokenize_line("pub fn hi() { let s = \"hello\"; // note", "dark");
        assert!(spans.iter().any(|s| s["text"] == "pub"));
        assert!(spans.iter().any(|s| s["text"] == "\"hello\""));
        assert!(spans.iter().any(|s| s["italic"] == true));
    }

    #[test]
    fn tokenizer_omits_menlo_for_cjk_and_keeps_it_for_ascii() {
        for line in [
            "let msg = \"你好，世界！\"; // 中文注释 123",
            "    // 中文标题：说明",
            "# 笔记标题",
        ] {
            let spans = tokenize_line(line, "dark");
            let joined: String = spans
                .iter()
                .map(|s| s["text"].as_str().unwrap())
                .collect();
            assert_eq!(joined, line);
            for span in &spans {
                let text = span["text"].as_str().unwrap();
                if text.is_ascii() {
                    assert_eq!(span["fontFamily"], "Menlo");
                } else {
                    assert!(text.chars().all(|ch| !ch.is_ascii()));
                    assert!(span.get("fontFamily").is_none());
                }
            }
        }
    }

    #[test]
    fn resolves_consolas_on_windows_and_menlo_on_macos() {
        let win_font = mock_host::with_mock(
            |op, _| match op {
                "path.info" => Ok(json!({ "platform": "windows", "normalized": ".", "fileName": "", "directory": "", "root": "", "isRoot": false, "isAbsolute": false, "separator": "\\", "caseInsensitive": true })),
                _ => Err("unexpected".into()),
            },
            resolve_code_font_family,
        );
        assert_eq!(win_font, "Consolas");
        let spans = tokenize_line_with_font("let x = 1; // 注释", "dark", win_font);
        assert_eq!(spans[0]["fontFamily"], "Consolas");
        assert!(spans.iter().any(|s| s["text"] == "注释" && s.get("fontFamily").is_none()));
    }

    #[test]
    fn estimate_line_width_accounts_for_cjk_chars() {
        let ascii = estimate_line_width("abcdefghij", 20.0);
        let cjk = estimate_line_width("你好世界中文测试文本", 20.0);
        assert!(cjk > ascii * 1.5);
    }
}
