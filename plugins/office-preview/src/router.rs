use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    WordDocx,
    WordDoc,
    Excel,
    PowerPointPptx,
    PowerPointPpt,
    Unsupported,
}

impl DocumentKind {
    pub fn from_path(path: &str) -> Self {
        let ext = file_extension(path);
        match ext.as_str() {
            "docx" => Self::WordDocx,
            "doc" => Self::WordDoc,
            "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => Self::Excel,
            "pptx" => Self::PowerPointPptx,
            "ppt" => Self::PowerPointPpt,
            _ => Self::Unsupported,
        }
    }

    pub fn format_badge(path: &str) -> String {
        let ext = file_extension(path);
        if ext.is_empty() {
            "FILE".to_string()
        } else {
            ext.to_ascii_uppercase()
        }
    }

    pub fn accent_color(&self) -> &'static str {
        match self {
            Self::WordDocx | Self::WordDoc => crate::canvas_theme::WORD_BLUE,
            Self::Excel => crate::canvas_theme::EXCEL_GREEN,
            Self::PowerPointPptx | Self::PowerPointPpt => crate::canvas_theme::PPT_ORANGE,
            Self::Unsupported => "#64748B",
        }
    }
}

pub fn file_extension(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let file_name = normalized.rsplit('/').next().unwrap_or(&normalized);
    file_name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn file_name_of(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    normalized
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(&normalized)
        .to_string()
}

/// Joins a relative segment onto a POSIX WASI virtual directory cleanly, rejecting traversal.
pub fn join_virtual(base: &str, name: &str) -> Result<String, String> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name == "."
        || name == ".."
    {
        return Err(format!("非法输出文件名：{name}"));
    }
    let clean_base = base.replace('\\', "/");
    let trimmed = clean_base.trim_end_matches('/');
    Ok(format!("{trimmed}/{name}"))
}

pub fn sanitize_session_token(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(48));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
            if out.len() >= 48 {
                break;
            }
        }
    }
    if out.is_empty() {
        "session".to_string()
    } else {
        out
    }
}

pub fn read_file_bounded(path: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("无法读取文件信息：{e}"))?;
    if !meta.is_file() {
        return Err("目标不是有效文件。".to_string());
    }
    if meta.len() > max_bytes {
        return Err(format!(
            "文件过大（{:.1} MB），超过预览限制（{} MB）。",
            meta.len() as f64 / (1024.0 * 1024.0),
            max_bytes / (1024 * 1024)
        ));
    }
    if meta.len() == 0 {
        return Err("文件为空，没有可预览的内容。".to_string());
    }
    std::fs::read(path).map_err(|e| format!("读取文件失败：{e}"))
}

pub fn ensure_parent_dir(path: &str) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建临时目录失败：{e}"))?;
        }
    }
    Ok(())
}

/// Writes bytes safely under WAMR 2.4.6 WASI on Windows, which can write the full buffer to NTFS
/// while falsely returning `nwritten = 0` (triggering `failed to write whole buffer` in Rust `std`).
pub fn write_bytes_chunked(path: &str, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    ensure_parent_dir(path)?;
    let mut file = std::fs::File::create(path).map_err(|e| format!("创建缓存文件失败：{e}"))?;
    let mut written_total = 0usize;
    for chunk in bytes.chunks(64 * 1024) {
        let mut offset = 0usize;
        while offset < chunk.len() {
            match file.write(&chunk[offset..]) {
                Ok(0) => {
                    // Work around WAMR 2.4.6 Windows `fd_write` returning `nwritten = 0` after a real write.
                    let actual_len = std::fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0);
                    let current_pos = written_total + offset;
                    if actual_len > current_pos {
                        let advanced = (actual_len - current_pos).min(chunk.len() - offset);
                        offset += advanced;
                        continue;
                    }
                    return Err(format!(
                        "写入缓存失败：磁盘写入返回 0 字节 (path={path}, total={}, chunk={}, offset={offset}, file_len={actual_len})",
                        bytes.len(),
                        chunk.len()
                    ));
                }
                Ok(n) => offset += n,
                Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("写入缓存失败：{e}")),
            }
        }
        written_total += chunk.len();
    }
    file.flush().map_err(|e| format!("刷新缓存失败：{e}"))
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else if bytes as f64 >= KB {
        format!("{:.0} KB", bytes as f64 / KB)
    } else {
        format!("{bytes} B")
    }
}
