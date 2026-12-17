use macexplorer_plugin_sdk::*;

/// Compute SHA-256 and copy to clipboard.
pub fn digest_file(file: &PluginFile) -> Result<String, String> {
    let name = file.display_name();
    let hex = host::hash_file("sha256", file.effective_path())?;
    host::clipboard_write_text(&hex)?;
    Ok(format!("{name}: {hex}"))
}
