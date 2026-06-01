use anyhow::{bail, Result};
use std::path::Path;

#[derive(Debug, Clone)]
pub enum MotionPhotoFormat {
    /// Camera:MotionPhoto="1" — MP4 starts right after JPEG EOI
    NewFormat,
    /// GCamera:MicroVideo="1" — MP4 starts at (file_size - offset) bytes from start
    OldFormat { micro_video_offset: u64 },
}

#[derive(Debug, Clone)]
pub struct MotionPhotoFile {
    pub jpeg_bytes: Vec<u8>,
    pub mp4_bytes: Vec<u8>,
    pub format: MotionPhotoFormat,
}

pub fn load_motion_photo(path: &Path) -> Result<MotionPhotoFile> {
    let data = std::fs::read(path)?;

    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        bail!("Not a JPEG file");
    }

    let xmp = find_xmp_segment(&data);
    let format = match xmp {
        Some(xmp_data) => detect_format(xmp_data)?,
        None => bail!("No XMP metadata found — not a Motion Photo"),
    };

    let eoi_offset = find_jpeg_eoi(&data).unwrap_or(data.len());

    let mp4_bytes = match &format {
        MotionPhotoFormat::NewFormat => data[eoi_offset..].to_vec(),
        MotionPhotoFormat::OldFormat { micro_video_offset } => {
            let start = data.len().saturating_sub(*micro_video_offset as usize);
            data[start..].to_vec()
        }
    };

    if mp4_bytes.is_empty() {
        bail!("No embedded video found");
    }

    Ok(MotionPhotoFile {
        jpeg_bytes: data,
        mp4_bytes,
        format,
    })
}

/// Walk JPEG markers to find the true EOI (0xFF 0xD9).
/// Returns byte offset immediately after the EOI marker.
fn find_jpeg_eoi(data: &[u8]) -> Option<usize> {
    let mut pos = 2; // skip SOI
    while pos + 1 < data.len() {
        if data[pos] != 0xFF {
            pos += 1;
            continue;
        }
        let marker = data[pos + 1];
        if marker == 0xD9 {
            return Some(pos + 2);
        }
        // SOI / RST0-RST7 have no length field
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) {
            pos += 2;
            continue;
        }
        // SOS: variable-length, scan for next marker instead
        if marker == 0xDA {
            pos += 2;
            while pos + 1 < data.len() {
                if data[pos] == 0xFF && data[pos + 1] != 0x00 && !(0xD0..=0xD7).contains(&data[pos + 1]) {
                    break;
                }
                pos += 1;
            }
            continue;
        }
        if pos + 3 >= data.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        if seg_len < 2 {
            break;
        }
        pos += 2 + seg_len;
    }
    None
}

/// Find the XMP APP1 segment and return its XML payload (after the namespace prefix).
fn find_xmp_segment(data: &[u8]) -> Option<&[u8]> {
    const XMP_NS: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    let mut pos = 2;
    while pos + 3 < data.len() {
        if data[pos] != 0xFF {
            pos += 1;
            continue;
        }
        let marker = data[pos + 1];
        if marker == 0xD9 {
            break;
        }
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) {
            pos += 2;
            continue;
        }
        if marker == 0xDA {
            // Start of scan — stop searching
            break;
        }
        if pos + 3 >= data.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        if seg_len < 2 {
            break;
        }
        if marker == 0xE1 {
            let payload_start = pos + 4;
            let payload_end = pos + 2 + seg_len;
            if payload_end <= data.len() {
                let payload = &data[payload_start..payload_end];
                if payload.starts_with(XMP_NS) {
                    return Some(&payload[XMP_NS.len()..]);
                }
            }
        }
        pos += 2 + seg_len;
    }
    None
}

fn detect_format(xmp: &[u8]) -> Result<MotionPhotoFormat> {
    let xml = std::str::from_utf8(xmp).unwrap_or("");

    // New format
    if xml.contains("Camera:MotionPhoto=\"1\"") || xml.contains("MotionPhoto=\"1\"") {
        return Ok(MotionPhotoFormat::NewFormat);
    }

    // Old format
    if xml.contains("MicroVideo=\"1\"") {
        let offset = extract_micro_video_offset(xml);
        return Ok(MotionPhotoFormat::OldFormat {
            micro_video_offset: offset,
        });
    }

    bail!("XMP metadata present but no Motion Photo markers found");
}

fn extract_micro_video_offset(xml: &str) -> u64 {
    // Look for MicroVideoOffset="N"
    for prefix in ["MicroVideoOffset=\"", "GCamera:MicroVideoOffset=\""] {
        if let Some(start) = xml.find(prefix) {
            let rest = &xml[start + prefix.len()..];
            if let Some(end) = rest.find('"') {
                if let Ok(n) = rest[..end].parse::<u64>() {
                    return n;
                }
            }
        }
    }
    0
}
