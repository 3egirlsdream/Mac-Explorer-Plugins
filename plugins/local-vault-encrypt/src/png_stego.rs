const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const CAPSULE_CHUNK: &[u8; 4] = b"meVt";

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

pub fn is_png(data: &[u8]) -> bool {
    data.len() >= 8 && &data[..8] == PNG_SIGNATURE
}

/// Inserts a standards-compliant private ancillary chunk (`meVt`) right before `IEND`.
/// Any PNG viewer (Preview, QuickLook, Safari, Chrome, WeChat) ignores ancillary chunks
/// and displays the cover image identically with zero visual artifacts.
pub fn embed_in_png(png_bytes: &[u8], capsule_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if !is_png(png_bytes) {
        return Err("封面图不是有效的 PNG 格式。".into());
    }
    let mut pos = 8usize;
    let mut iend_offset: Option<usize> = None;
    let mut out = Vec::with_capacity(png_bytes.len() + capsule_bytes.len() + 16);
    out.extend_from_slice(PNG_SIGNATURE);

    while pos + 12 <= png_bytes.len() {
        let len = u32::from_be_bytes(png_bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let chunk_type = &png_bytes[pos + 4..pos + 8];
        let total = 12usize.checked_add(len).ok_or("PNG 块长度溢出。")?;
        if pos + total > png_bytes.len() {
            return Err("PNG 文件结构损坏（块越界）。".into());
        }
        if chunk_type == CAPSULE_CHUNK {
            // Strip any previous embedded capsule chunk before writing a fresh one.
            pos += total;
            continue;
        }
        if chunk_type == b"IEND" {
            iend_offset = Some(pos);
            break;
        }
        out.extend_from_slice(&png_bytes[pos..pos + total]);
        pos += total;
    }

    let iend_pos = iend_offset.ok_or("PNG 缺少 IEND 结束块。")?;

    // Write `meVt` chunk: [len:4][type:4][data:N][crc32(type+data):4]
    let cap_len: u32 = capsule_bytes
        .len()
        .try_into()
        .map_err(|_| "密信体积超出 PNG 单块上限。".to_string())?;
    out.extend_from_slice(&cap_len.to_be_bytes());
    out.extend_from_slice(CAPSULE_CHUNK);
    out.extend_from_slice(capsule_bytes);

    let mut crc_input = Vec::with_capacity(4 + capsule_bytes.len());
    crc_input.extend_from_slice(CAPSULE_CHUNK);
    crc_input.extend_from_slice(capsule_bytes);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());

    // Append original IEND chunk
    out.extend_from_slice(&png_bytes[iend_pos..]);
    Ok(out)
}

/// Extracts and CRC-verifies the embedded `meVt` capsule chunk from a PNG image.
pub fn extract_from_png(png_bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    if !is_png(png_bytes) {
        return Ok(None);
    }
    let mut pos = 8usize;
    while pos + 12 <= png_bytes.len() {
        let len = u32::from_be_bytes(png_bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let chunk_type = &png_bytes[pos + 4..pos + 8];
        let total = 12usize.checked_add(len).ok_or("PNG 块长度溢出。")?;
        if pos + total > png_bytes.len() {
            return Err("PNG 文件损坏（块越界）。".into());
        }
        if chunk_type == CAPSULE_CHUNK {
            let data = &png_bytes[pos + 8..pos + 8 + len];
            let stored_crc =
                u32::from_be_bytes(png_bytes[pos + 8 + len..pos + total].try_into().unwrap());
            let mut crc_input = Vec::with_capacity(4 + len);
            crc_input.extend_from_slice(CAPSULE_CHUNK);
            crc_input.extend_from_slice(data);
            if crc32(&crc_input) != stored_crc {
                return Err("图片中隐藏的密信数据已损坏（CRC 校验未通过），可能经过聊天软件压缩。请使用「原图」方式传输！".into());
            }
            return Ok(Some(data.to_vec()));
        }
        if chunk_type == b"IEND" {
            break;
        }
        pos += total;
    }
    Ok(None)
}
