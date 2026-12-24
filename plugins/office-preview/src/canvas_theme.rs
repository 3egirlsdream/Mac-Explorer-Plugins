use serde_json::{json, Value};

pub const WORD_BLUE: &str = "#2B579A";
pub const WORD_BLUE_SOFT: &str = "#EBF2FA";
pub const EXCEL_GREEN: &str = "#217346";
pub const EXCEL_GREEN_SOFT: &str = "#E9F5EE";
pub const PPT_ORANGE: &str = "#D24726";
pub const PPT_ORANGE_SOFT: &str = "#FCECE8";

pub const PAPER_BG: &str = "#FFFFFF";
pub const CANVAS_INK: &str = "#1F2937";
pub const CANVAS_MUTED: &str = "#64748B";
pub const CANVAS_SUBTLE: &str = "#94A3B8";
pub const CANVAS_DIVIDER: &str = "#E2E8F0";
pub const CANVAS_HEADER_BG: &str = "#F8FAFC";
pub const CANVAS_ZEBRA_BG: &str = "#F9FBFD";

/// Estimates visual width of a string in Latin-character units (CJK/fullwidth = 1.9).
pub fn visual_width(s: &str) -> f64 {
    s.chars().map(char_visual_width).sum()
}

pub fn char_visual_width(ch: char) -> f64 {
    if ch == '\t' {
        4.0
    } else if is_wide_char(ch) {
        1.9
    } else if ch.is_ascii_uppercase() {
        1.15
    } else if matches!(ch, 'i' | 'l' | 'I' | '1' | '.' | ',' | ':' | ';' | '!' | ' ') {
        0.55
    } else {
        0.95
    }
}

pub fn is_wide_char(ch: char) -> bool {
    let cp = ch as u32;
    (0x1100..=0x115F).contains(&cp)
        || (0x2E80..=0xA4CF).contains(&cp)
        || (0xAC00..=0xD7A3).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFE10..=0xFE6F).contains(&cp)
        || (0xFF00..=0xFF60).contains(&cp)
        || (0xFFE0..=0xFFE6).contains(&cp)
        || (0x20000..=0x2FFFD).contains(&cp)
        || (0x30000..=0x3FFFD).contains(&cp)
}

/// Estimates how many wrapped lines `text` takes inside `max_chars` Latin-width units.
pub fn estimate_wrapped_lines(text: &str, max_chars: f64) -> usize {
    let cap = max_chars.max(8.0);
    let mut lines = 0usize;
    for raw_line in text.split('\n') {
        let w = visual_width(raw_line);
        if w <= 0.1 {
            lines += 1;
        } else {
            lines += (w / cap).ceil() as usize;
        }
    }
    lines.max(1)
}

/// Wraps text into lines respecting CJK characters, avoiding dangling punctuation and mid-word Latin splits.
pub fn wrap_text_lines(text: &str, max_visual_chars: f64, max_lines: usize) -> Vec<String> {
    let cap = max_visual_chars.max(6.0);
    let mut out = Vec::new();

    for raw in text.replace('\r', "").split('\n') {
        if out.len() >= max_lines {
            break;
        }
        if raw.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        let mut width = 0.0;
        let chars: Vec<char> = raw.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let ch = chars[i];
            let cw = char_visual_width(ch);
            let is_closing_punct = matches!(ch, '。' | '，' | '、' | '；' | '：' | '！' | '？' | '）' | '】' | '”' | '.' | ',' | ';' | ':' | '!' | '?' | ')');
            // Allow closing punctuation to stay on the current line instead of dropping orphaned onto the next.
            if width + cw > cap && !line.is_empty() && !is_closing_punct {
                // If breaking mid-ASCII-word, backtrack to the nearest space or non-ASCII boundary.
                if ch.is_ascii_alphanumeric() {
                    if let Some(split_pos) = line
                        .char_indices()
                        .rev()
                        .take(16)
                        .find(|(_, c)| !c.is_ascii_alphanumeric())
                        .map(|(idx, c)| idx + c.len_utf8())
                    {
                        if split_pos > 0 && split_pos < line.len() {
                            let carry: String = line.drain(split_pos..).collect();
                            let carried_chars: Vec<char> = carry.chars().collect();
                            if out.len() + 1 >= max_lines {
                                let mut clipped = line.trim_end().to_string();
                                clipped.push('…');
                                out.push(clipped);
                                return out;
                            }
                            out.push(line.trim_end().to_string());
                            line = carry;
                            width = carried_chars.iter().map(|c| char_visual_width(*c)).sum();
                            continue;
                        }
                    }
                }
                if out.len() + 1 >= max_lines {
                    let mut clipped = line.trim_end().to_string();
                    if clipped.chars().count() > 1 {
                        clipped.pop();
                    }
                    clipped.push('…');
                    out.push(clipped);
                    return out;
                }
                out.push(line.trim_end().to_string());
                line.clear();
                width = 0.0;
                if ch == ' ' {
                    i += 1;
                    continue;
                }
            }
            line.push(ch);
            width += cw;
            i += 1;
        }
        if !line.is_empty() {
            out.push(line.trim_end().to_string());
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

pub fn truncate_to_width(text: &str, max_visual_chars: f64) -> String {
    let cap = max_visual_chars.max(3.0);
    let mut width = 0.0;
    let mut out = String::new();
    for ch in text.chars() {
        let cw = char_visual_width(ch);
        if width + cw > cap - 1.0 && !out.is_empty() {
            out.push('…');
            return out;
        }
        out.push(ch);
        width += cw;
    }
    out
}

pub fn rect_layer(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    fill: Option<&str>,
    stroke: Option<&str>,
    stroke_width: f64,
    radius: f64,
) -> Value {
    let mut obj = json!({
        "type": "rect",
        "x": round1(x),
        "y": round1(y),
        "width": round1(w.max(0.5)),
        "height": round1(h.max(0.5)),
    });
    if radius > 0.0 {
        obj["cornerRadius"] = json!(round1(radius));
    }
    if let Some(c) = fill {
        obj["color"] = json!(c);
    }
    if let Some(sc) = stroke {
        obj["strokeColor"] = json!(sc);
        obj["strokeWidth"] = json!(stroke_width.max(0.5));
    }
    obj
}

pub fn rect_shadow_layer(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    fill: &str,
    radius: f64,
    dy: f64,
    blur: f64,
    shadow_color: &str,
) -> Value {
    json!({
        "type": "rect",
        "x": round1(x),
        "y": round1(y),
        "width": round1(w),
        "height": round1(h),
        "cornerRadius": round1(radius),
        "color": fill,
        "shadow": {
            "dx": 0,
            "dy": round1(dy),
            "blur": round1(blur),
            "color": shadow_color,
        }
    })
}

pub fn gradient_layer(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    start_color: &str,
    end_color: &str,
    horizontal: bool,
    radius: f64,
) -> Value {
    let mut obj = json!({
        "type": "gradient",
        "x": round1(x),
        "y": round1(y),
        "width": round1(w),
        "height": round1(h),
        "startColor": start_color,
        "endColor": end_color,
        "direction": if horizontal { "horizontal" } else { "vertical" },
    });
    if radius > 0.0 {
        obj["cornerRadius"] = json!(round1(radius));
    }
    obj
}

pub fn line_layer(x1: f64, y1: f64, x2: f64, y2: f64, stroke_width: f64, color: &str) -> Value {
    json!({
        "type": "line",
        "x1": round1(x1),
        "y1": round1(y1),
        "x2": round1(x2),
        "y2": round1(y2),
        "strokeWidth": stroke_width.max(0.5),
        "color": color,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn text_layer(
    text: &str,
    x: f64,
    y: f64,
    font_size: f64,
    weight: &str,
    color: &str,
    align: &str,
    max_width: Option<f64>,
) -> Value {
    let mut obj = json!({
        "type": "text",
        "text": text,
        "x": round1(x),
        "y": round1(y),
        "fontSize": round1(font_size.max(8.0)),
        "fontWeight": weight,
        "color": color,
        "align": align,
    });
    if let Some(mw) = max_width {
        if mw > 4.0 {
            obj["maxWidth"] = json!(round1(mw));
        }
    }
    obj
}

pub fn spans_layer(
    spans: Vec<Value>,
    x: f64,
    y: f64,
    wrap_width: f64,
    align: &str,
    line_height_multiplier: f64,
) -> Value {
    json!({
        "type": "text",
        "x": round1(x),
        "y": round1(y),
        "wrapWidth": round1(wrap_width.max(20.0)),
        "align": align,
        "lineHeight": line_height_multiplier,
        "spans": spans,
    })
}

pub fn image_layer(
    path: &str,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    fit: &str,
    radius: f64,
) -> Value {
    let mut obj = json!({
        "type": "image",
        "path": path,
        "x": round1(x),
        "y": round1(y),
        "width": round1(w.max(1.0)),
        "height": round1(h.max(1.0)),
        "fit": fit,
    });
    if radius > 0.0 {
        obj["cornerRadius"] = json!(round1(radius));
    }
    obj
}

/// Renders a canvas spec via the host native SkiaSharp engine (`canvas.render`).
pub fn render_canvas_to_file(
    width: i32,
    height: i32,
    bg_color: &str,
    output_path: &str,
    format: &str,
    quality: i32,
    layers: Vec<Value>,
) -> Result<(i32, i32), String> {
    let req = json!({
        "width": width.clamp(1, 8192),
        "height": height.clamp(1, 8192),
        "backgroundColor": bg_color,
        "format": format,
        "quality": quality.clamp(1, 100),
        "output": output_path,
        "layers": layers,
    });
    let res = macexplorer_plugin_sdk::call_host("canvas.render", &req)?;
    let out_w = res.get("width").and_then(|v| v.as_i64()).unwrap_or(width as i64) as i32;
    let out_h = res.get("height").and_then(|v| v.as_i64()).unwrap_or(height as i64) as i32;
    Ok((out_w, out_h))
}

#[inline]
pub fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn normalize_hex_color(raw: &str) -> Option<String> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", s.to_ascii_uppercase()))
    } else if s.len() == 8 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", s.to_ascii_uppercase()))
    } else if s.len() == 3 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        let mut chars = s.chars();
        let r = chars.next()?;
        let g = chars.next()?;
        let b = chars.next()?;
        Some(format!("#{r}{r}{g}{g}{b}{b}").to_ascii_uppercase())
    } else {
        None
    }
}

/// Blends `#RRGGBB` foreground over background with alpha in `0.0..=1.0`.
pub fn with_alpha(hex: &str, alpha: f64) -> String {
    let clean = hex.trim().trim_start_matches('#');
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    if clean.len() == 6 && clean.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{a:02X}{}", clean.to_ascii_uppercase())
    } else {
        hex.to_string()
    }
}

pub fn luminance(hex: &str) -> f64 {
    let clean = hex.trim().trim_start_matches('#');
    let rgb = if clean.len() == 8 { &clean[2..] } else { clean };
    if rgb.len() != 6 {
        return 1.0;
    }
    let r = u8::from_str_radix(&rgb[0..2], 16).unwrap_or(255) as f64 / 255.0;
    let g = u8::from_str_radix(&rgb[2..4], 16).unwrap_or(255) as f64 / 255.0;
    let b = u8::from_str_radix(&rgb[4..6], 16).unwrap_or(255) as f64 / 255.0;
    0.299 * r + 0.587 * g + 0.114 * b
}

pub fn contrasting_text_color(bg_hex: &str) -> &'static str {
    if luminance(bg_hex) < 0.5 {
        "#FFFFFF"
    } else {
        CANVAS_INK
    }
}
