use macexplorer_plugin_sdk::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;

export_plugin!(handle);

#[cfg(test)]
const A2UI_VERSION: i32 = 2;
const CANVAS_NODE_ID: &str = "code_live_canvas";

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
            bg_start: "#FFE0F2FE",
            bg_end: "#FFEDE9FE",
            card_bg: "#FFFFFFFF",
            fg: "#FF1E293B",
            muted: "#FF94A3B8",
            keyword: "#FF7C3AED",
            string: "#FF059669",
            comment: "#FF94A3B8",
            number: "#FFD97706",
        },
        "nord" => Palette {
            bg_start: "#FF38BDF8",
            bg_end: "#FF1E3A8A",
            card_bg: "#FF2E3440",
            fg: "#FFECEFF4",
            muted: "#FF616E88",
            keyword: "#FF81A1C1",
            string: "#FFA3BE8C",
            comment: "#FF616E88",
            number: "#FFB48EAD",
        },
        _ => Palette {
            bg_start: "#FF6366F1",
            bg_end: "#FFEC4899",
            card_bg: "#FF18181B",
            fg: "#FFF4F4F5",
            muted: "#FF71717A",
            keyword: "#FFC084FC",
            string: "#FF4ADE80",
            comment: "#FF71717A",
            number: "#FFFBBF24",
        },
    }
}

fn is_keyword(w: &str) -> bool {
    matches!(
        w,
        "fn" | "pub"
            | "let"
            | "mut"
            | "const"
            | "use"
            | "mod"
            | "struct"
            | "enum"
            | "impl"
            | "match"
            | "if"
            | "else"
            | "for"
            | "while"
            | "return"
            | "async"
            | "await"
            | "function"
            | "export"
            | "import"
            | "from"
            | "class"
            | "interface"
            | "type"
            | "def"
            | "with"
            | "try"
            | "except"
            | "public"
            | "private"
            | "static"
            | "void"
            | "var"
            | "true"
            | "false"
            | "null"
            | "None"
            | "Some"
            | "Ok"
            | "Err"
            | "Result"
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

#[derive(Clone)]
pub struct CardOptions {
    theme: String,
    font_size: i32,
    max_lines: usize,
    show_ln: bool,
    padding: i32,
    format: String,
    preview_index: usize,
}

impl Default for CardOptions {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            font_size: 20,
            max_lines: 50,
            show_ln: true,
            padding: 72,
            format: "png".into(),
            preview_index: 0,
        }
    }
}

fn normalize_format(fmt: &str) -> &'static str {
    match fmt {
        "jpg" | "jpeg" => "jpg",
        "webp" => "webp",
        _ => "png",
    }
}

pub fn build_card_spec(
    name: &str,
    raw: &str,
    opts: &CardOptions,
    code_font: &str,
) -> (i32, i32, &'static str, Vec<Value>) {
    let p = palette(&opts.theme);
    let mut lines: Vec<String> = raw
        .lines()
        .take(opts.max_lines)
        .map(|l| l.replace('\t', "    "))
        .collect();
    let total_lines = raw.lines().count();
    if total_lines > opts.max_lines {
        lines.push(format!("// ... 其余 {} 行已省略", total_lines - opts.max_lines));
    }
    if lines.is_empty() {
        lines.push("// (空文件)".into());
    }

    let max_line_w = lines
        .iter()
        .map(|l| estimate_line_width(l, opts.font_size as f64))
        .fold(0.0_f64, f64::max);
    let line_h = (opts.font_size as f64 * 1.55) as i32;
    let ln_col_w = if opts.show_ln { 56 } else { 0 };
    let card_pad = 32;
    let card_w = (max_line_w.ceil() as i32 + ln_col_w + card_pad * 2).clamp(640, 2200);
    let bar_h = 48;
    let card_h = bar_h + (lines.len() as i32) * line_h + card_pad * 2;
    let outer_pad = opts.padding.clamp(24, 160);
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
        if opts.show_ln {
            layers.push(json!({
                "type": "text",
                "text": format!("{:>3}", i + 1),
                "x": outer_pad + card_pad,
                "y": y,
                "fontFamily": code_font,
                "fontSize": opts.font_size,
                "color": p.muted
            }));
        }
        let spans = tokenize_line_with_font(line, &opts.theme, code_font);
        layers.push(json!({
            "type": "text",
            "x": outer_pad + card_pad + ln_col_w,
            "y": y,
            "fontSize": opts.font_size,
            "color": p.fg,
            "spans": spans
        }));
    }

    (canvas_w, canvas_h, p.bg_start, layers)
}

fn read_preview_file(inv: &PluginInvocation, index: usize) -> (String, String) {
    let Some(file) = inv.files.get(index).or_else(|| inv.files.first()) else {
        return ("example.rs".into(), "pub fn hello() {\n    println!(\"Mac Explorer\");\n}\n".into());
    };
    let name = file.display_name();
    let raw = fs::read_to_string(file.effective_path())
        .unwrap_or_else(|e| format!("// 无法按 UTF-8 读取 {name}：{e}"));
    (name, raw)
}

fn build_live_canvas_node(
    inv: &PluginInvocation,
    opts: &CardOptions,
    code_font: &str,
) -> (PluginUiV2Node, String, i32, i32) {
    let (name, raw) = read_preview_file(inv, opts.preview_index);
    let (w, h, bg, layers) = build_card_spec(&name, &raw, opts, code_font);
    let node = ui_v2::canvas(w, h, bg, layers)
        .id(CANVAS_NODE_ID)
        .checkerboard(true)
        .grow(1.0);
    (node, name, w, h)
}

fn opts_from_event(req: &PluginSurfaceV2EventRequest) -> CardOptions {
    let max_idx = req.invocation.files.len().saturating_sub(1);
    CardOptions {
        theme: req.data_str("theme").unwrap_or("dark").to_string(),
        font_size: req.data_f64("fontSize").unwrap_or(20.0).round().clamp(14.0, 32.0) as i32,
        max_lines: req.data_f64("maxLines").unwrap_or(50.0).round().clamp(10.0, 120.0) as usize,
        show_ln: req.data_bool("showLineNumbers").unwrap_or(true),
        padding: req.data_f64("padding").unwrap_or(72.0).round().clamp(24.0, 160.0) as i32,
        format: normalize_format(req.data_str("format").unwrap_or("png")).to_string(),
        preview_index: (req.data_f64("previewIndex").unwrap_or(0.0).round().max(0.0) as usize).min(max_idx),
    }
}

fn prepare(inv: &PluginInvocation) -> Result<PluginPreparation, String> {
    let opts = CardOptions::default();
    let code_font = resolve_code_font_family();
    let (canvas_node, active_name, w, h) = build_live_canvas_node(inv, &opts, code_font);
    let total = inv.files.len().max(1);

    let mut dm = BTreeMap::new();
    dm.insert("theme".into(), json!(opts.theme));
    dm.insert("fontSize".into(), json!(opts.font_size));
    dm.insert("maxLines".into(), json!(opts.max_lines));
    dm.insert("showLineNumbers".into(), json!(opts.show_ln));
    dm.insert("padding".into(), json!(opts.padding));
    dm.insert("format".into(), json!(opts.format));
    dm.insert("previewIndex".into(), json!(0));
    dm.insert("fileCount".into(), json!(total));
    dm.insert("activeFile".into(), json!(active_name));
    dm.insert("dimText".into(), json!(format!("{w}×{h}")));
    dm.insert("fontLabel".into(), json!(code_font));
    dm.insert("isBusy".into(), json!(false));
    dm.insert("statusText".into(), json!(format!("已选中 {total} 个文件 · 字体：{code_font}")));

    let mut header_children = vec![ui_v2::text_variant("实时代码卡片预览", "section").grow(1.0)];
    if total > 1 {
        header_children.push(
            ui_v2::button("上一份", "ghost", "prev_file")
                .bind("enabled", PluginUiV2Binding::gt("previewIndex", 0.0)),
        );
        header_children.push(
            ui_v2::badge("", "neutral")
                .shrink(0.0)
                .bind("text", PluginUiV2Binding::expr("concat(string(previewIndex + 1), '/', string(fileCount))")),
        );
        header_children.push(
            ui_v2::button("下一份", "ghost", "next_file")
                .bind("enabled", PluginUiV2Binding::expr("previewIndex + 1 < fileCount")),
        );
    }
    header_children.push(
        ui_v2::badge("", "neutral")
            .shrink(0.0)
            .bind("text", PluginUiV2Binding::path("dimText")),
    );

    let preview_pane = ui_v2::pane(vec![ui_v2::flex_col(
        8.0,
        vec![
            ui_v2::pane_header(vec![ui_v2::flex_row(8.0, header_children)]).padding("12,8"),
            canvas_node,
        ],
    )
    .padding("10")]);

    let controls_scroll = ui_v2::scroll(vec![ui_v2::flex_col(
        10.0,
        vec![
            ui_v2::text_variant("外观与排版", "section"),
            ui_v2::segmented_stretch(
                vec![
                    json!({ "value": "dark", "label": "暗夜终端" }),
                    json!({ "value": "light", "label": "浅色清雅" }),
                    json!({ "value": "nord", "label": "北欧深蓝" }),
                ],
                "theme",
            )
            .on("change", "refresh_preview"),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("代码字号", "muted").grow(1.0),
                    ui_v2::number_input(14.0, 32.0, 1.0, "fontSize")
                        .suffix("px")
                        .width(108.0)
                        .on("change", "refresh_preview"),
                ],
            ),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("最多行数", "muted").grow(1.0),
                    ui_v2::number_input(10.0, 120.0, 5.0, "maxLines")
                        .suffix("行")
                        .width(108.0)
                        .on("change", "refresh_preview"),
                ],
            ),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("外边距", "muted").grow(1.0),
                    ui_v2::number_input(24.0, 160.0, 4.0, "padding")
                        .suffix("px")
                        .width(108.0)
                        .on("change", "refresh_preview"),
                ],
            ),
            ui_v2::flex_row(
                8.0,
                vec![
                    ui_v2::text_variant("显示行号", "muted").grow(1.0),
                    ui_v2::toggle("", "showLineNumbers")
                        .shrink(0.0)
                        .on("change", "refresh_preview"),
                ],
            ),
            ui_v2::divider(false),
            ui_v2::text_variant("导出格式", "section"),
            ui_v2::segmented_stretch(
                vec![
                    json!({ "value": "png", "label": "PNG" }),
                    json!({ "value": "jpg", "label": "JPG" }),
                    json!({ "value": "webp", "label": "WebP" }),
                ],
                "format",
            ),
            ui_v2::flex_row(
                6.0,
                vec![
                    ui_v2::text_variant("当前等宽字体", "caption").grow(1.0),
                    ui_v2::badge("", "neutral").bind("text", PluginUiV2Binding::path("fontLabel")),
                ],
            ),
        ],
    )
    .padding("12")])
    .grow(1.0);

    let export_btn = ui_v2::button("生成卡片", "primary", "export_cards")
        .bind(
            "label",
            PluginUiV2Binding::expr(
                "isBusy ? '正在渲染…' : (fileCount > 1 ? concat('批量生成 ', string(fileCount), ' 张卡片') : '生成卡片')",
            ),
        )
        .bind("enabled", PluginUiV2Binding::path("isBusy").not())
        .local_on(
            "click",
            vec![
                PluginLocalAction::set("isBusy", json!(true)),
                PluginLocalAction::set("statusText", json!("正在渲染高清代码卡片…")),
            ],
        )
        .align_h("stretch");

    let right_pane = ui_v2::pane(vec![ui_v2::flex_col(
        0.0,
        vec![
            controls_scroll,
            ui_v2::pane_footer(vec![export_btn]).padding("12,10"),
        ],
    )]);

    let schema = PluginSurfaceV2Schema::new("code-card-studio", "代码与笔记颜值卡片")
        .subtitle(format!("{} 个文件 · 实时预览", inv.files.len()))
        .icon("code")
        .presentation("dialog")
        .size(1020, 680)
        .min_size(760, 520)
        .resizable(true)
        .footer_keys(Some("statusText"), None, None)
        .data_map(dm)
        .send_data_keys(&[
            "theme",
            "fontSize",
            "maxLines",
            "showLineNumbers",
            "padding",
            "format",
            "previewIndex",
            "isBusy",
        ])
        .root(ui_v2::workspace_split(&["*", "296"], &[380.0, 260.0], vec![preview_pane, right_pane]));

    Ok(PluginPreparation::with_surface_v2(schema))
}

fn handle_surface_event_safe(req: &PluginSurfaceV2EventRequest) -> PluginSurfaceV2Update {
    match handle_surface_event(req) {
        Ok(upd) => upd,
        Err(err) => SurfaceV2Patch::new()
            .set("isBusy", json!(false))
            .set("statusText", json!(format!("渲染失败：{err}")))
            .toast(err, "error")
            .build(),
    }
}

fn handle_surface_event(req: &PluginSurfaceV2EventRequest) -> Result<PluginSurfaceV2Update, String> {
    let mut opts = opts_from_event(req);
    let code_font = resolve_code_font_family();
    match req.action_id.as_str() {
        "prev_file" => {
            opts.preview_index = opts.preview_index.saturating_sub(1);
            let (node, name, w, h) = build_live_canvas_node(&req.invocation, &opts, code_font);
            Ok(SurfaceV2Patch::new()
                .set("previewIndex", json!(opts.preview_index))
                .set("activeFile", json!(name))
                .set("dimText", json!(format!("{w}×{h}")))
                .replace_node(CANVAS_NODE_ID, node)
                .build())
        }
        "next_file" => {
            let max_idx = req.invocation.files.len().saturating_sub(1);
            opts.preview_index = (opts.preview_index + 1).min(max_idx);
            let (node, name, w, h) = build_live_canvas_node(&req.invocation, &opts, code_font);
            Ok(SurfaceV2Patch::new()
                .set("previewIndex", json!(opts.preview_index))
                .set("activeFile", json!(name))
                .set("dimText", json!(format!("{w}×{h}")))
                .replace_node(CANVAS_NODE_ID, node)
                .build())
        }
        "refresh_preview" => {
            let (node, name, w, h) = build_live_canvas_node(&req.invocation, &opts, code_font);
            Ok(SurfaceV2Patch::new()
                .set("activeFile", json!(name))
                .set("dimText", json!(format!("{w}×{h}")))
                .replace_node(CANVAS_NODE_ID, node)
                .build())
        }
        "export_cards" => {
            let res = render_cards(&req.invocation, &opts)?;
            Ok(SurfaceV2Patch::new()
                .set("isBusy", json!(false))
                .set("statusText", json!(format!("已生成 {} 张代码卡片", res.outputs.len())))
                .result(res, true)
                .build())
        }
        _ => Ok(PluginSurfaceV2Update::default()),
    }
}

fn execute(inv: &PluginInvocation) -> Result<PluginResult, String> {
    let opts = CardOptions {
        theme: inv.param_str("theme").unwrap_or("dark").to_string(),
        font_size: inv.param_i64("fontSize").unwrap_or(20).clamp(14, 32) as i32,
        max_lines: inv.param_i64("maxLines").unwrap_or(50).clamp(10, 120) as usize,
        show_ln: inv.param_bool("showLineNumbers").unwrap_or(true),
        padding: inv.param_i64("padding").unwrap_or(72).clamp(24, 160) as i32,
        format: normalize_format(inv.param_str("format").unwrap_or("png")).to_string(),
        preview_index: 0,
    };
    render_cards(inv, &opts)
}

fn render_cards(inv: &PluginInvocation, opts: &CardOptions) -> Result<PluginResult, String> {
    let code_font = resolve_code_font_family();
    let fmt = normalize_format(&opts.format);
    let mut outputs = Vec::new();
    for (idx, file) in inv.files.iter().enumerate() {
        let name = file.display_name();
        let raw = fs::read_to_string(file.effective_path())
            .map_err(|e| format!("无法按 UTF-8 读取 {name}：{e}"))?;
        let (canvas_w, canvas_h, bg_start, layers) = build_card_spec(&name, &raw, opts, code_font);

        let out_path = format!("/work/code_card_{idx}.{fmt}");
        host::canvas_render_typed(&json!({
            "width": canvas_w,
            "height": canvas_h,
            "backgroundColor": bg_start,
            "format": fmt,
            "quality": 95,
            "output": out_path,
            "layers": layers
        }))?;

        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
        outputs.push(PluginOutput {
            path: out_path,
            suggested_name: format!("{stem}_card.{fmt}"),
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

    #[test]
    fn surface_v2_schema_is_valid_and_refreshes_preview() {
        let inv = PluginInvocation {
            invocation_id: "1".into(),
            command_id: "render-code-card".into(),
            files: vec![
                PluginFile {
                    path: "/in/0/demo.rs".into(),
                    source: "local".into(),
                    is_directory: false,
                    virtual_path: Some("/in/0/demo.rs".into()),
                    file_name: Some("demo.rs".into()),
                },
                PluginFile {
                    path: "/in/1/note.md".into(),
                    source: "local".into(),
                    is_directory: false,
                    virtual_path: Some("/in/1/note.md".into()),
                    file_name: Some("note.md".into()),
                },
            ],
            work_directory: "/work".into(),
            parameters: None,
            culture: "zh-CN".into(),
        };
        let prep = prepare(&inv).unwrap();
        let s = prep.surface_v2.expect("surface_v2");
        let issues = validate_surface_v2(&s);
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(s.a2_ui_version, 2);

        let upd = handle_surface_event_safe(&PluginSurfaceV2EventRequest {
            surface_version: A2UI_VERSION,
            invocation: inv,
            surface_id: s.surface_id,
            action_id: "refresh_preview".into(),
            node_id: None,
            event_type: Some("change".into()),
            payload: None,
            data_model: Some(BTreeMap::from([
                ("theme".into(), json!("nord")),
                ("fontSize".into(), json!(24)),
                ("showLineNumbers".into(), json!(false)),
            ])),
            form_values: None,
        });
        assert!(upd.patch_nodes.is_some());
    }
}
