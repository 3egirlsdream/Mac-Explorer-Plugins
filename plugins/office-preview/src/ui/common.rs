use macexplorer_plugin_sdk::*;
use serde_json::json;

/// Compact colored format badge (e.g. `DOCX`, `XLSX`, `PPTX`).
pub fn format_badge(label: &str, color_hex: &str) -> PluginUiV2Node {
    ui_v2::box_node(vec![
        ui_v2::text(label)
            .color("#FFFFFF")
            .font_weight("bold")
            .font_size(10.5)
            .align_h("center")
            .align_v("center"),
    ])
    .bg(color_hex)
    .radius(5.0)
    .padding("7,2.5")
    .align_v("center")
}

/// Subtle muted metadata text shown in header/footer bars.
pub fn meta_text(text: &str) -> PluginUiV2Node {
    ui_v2::text(text)
        .font_size(12.0)
        .color("TextMutedBrush")
        .align_v("center")
}

pub fn meta_text_bound(binding: PluginUiV2Binding) -> PluginUiV2Node {
    ui_v2::text_bind(binding)
        .font_size(12.0)
        .color("TextMutedBrush")
        .align_v("center")
}

/// Builds a graceful full-tab error or empty state schema.
pub fn error_surface(title: &str, message: &str, hint: &str) -> PluginSurfaceV2Schema {
    let root = ui_v2::pane(vec![ui_v2::box_node(vec![
        ui_v2::card("24,20", vec![ui_v2::column(
            10.0,
            vec![
                ui_v2::empty_state("document", title, message),
                ui_v2::text(hint)
                    .font_size(12.0)
                    .color("TextMutedBrush")
                    .text_align("center")
                    .wrap_text(true),
            ],
        )])
        .max_width(480.0)
        .shadow("surface")
        .radius(12.0)
        .align_h("center")
        .align_v("center"),
    ])
    .bg("SurfaceMutedBrush")
    .padding("24")]);

    PluginSurfaceV2Schema::new("office-error", "office预览拓展")
        .presentation("tab")
        .size(960, 660)
        .root(root)
}

/// Compact pill button for pagination or sheet switching.
pub fn pill_tab(label: &str, action_id: &str, value: serde_json::Value) -> PluginUiV2Node {
    PluginUiV2Node::new("button")
        .prop("label", json!(label))
        .prop("variant", json!("ghost"))
        .prop("size", json!("compact"))
        .prop("payload", value)
        .on("click", action_id)
}
