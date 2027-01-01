//! Minimal binary AndroidManifest.xml (AXML) parser.
//!
//! Parses the string pool and XML tag/attribute chunks well enough to extract
//! package, version, SDK levels, permissions and component names. It does not
//! implement the full AXML/resource reference surface; unsupported typed
//! values fall back to their raw representation.

use std::collections::BTreeMap;

/// Parsed manifest metadata extracted from AXML.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedManifest {
    pub package: Option<String>,
    pub version_name: Option<String>,
    pub version_code: Option<u64>,
    pub min_sdk: Option<u32>,
    pub target_sdk: Option<u32>,
    pub permissions: Vec<String>,
    pub activities: Vec<String>,
    pub services: Vec<String>,
    pub receivers: Vec<String>,
    pub providers: Vec<String>,
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.b.len().saturating_sub(self.pos)
    }

    fn u16(&mut self) -> Result<u16, String> {
        let v = self.b.get(self.pos..self.pos + 2).ok_or("short u16")?;
        self.pos += 2;
        Ok(u16::from_le_bytes([v[0], v[1]]))
    }

    fn u32(&mut self) -> Result<u32, String> {
        let v = self.b.get(self.pos..self.pos + 4).ok_or("short u32")?;
        self.pos += 4;
        Ok(u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u32()? as i32)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let v = self.b.get(self.pos..self.pos + n).ok_or("short take")?;
        self.pos += n;
        Ok(v)
    }

    fn u8(&mut self) -> Result<u8, String> {
        let v = self.take(1)?[0];
        Ok(v)
    }
}

const UTF8_FLAG: u32 = 0x100;

fn parse_string_pool(b: &[u8], start: usize) -> Result<Vec<String>, String> {
    let mut r = Reader::new(b);
    r.pos = start;
    let _chunk_type = r.u16()?;
    let _header = r.u16()?;
    let _size = r.u32()?;
    let string_count = r.u32()? as usize;
    let _style_count = r.u32()?;
    let flags = r.u32()?;
    let strings_start = r.u32()? as usize;
    let _styles_start = r.u32()?;

    let offsets: Vec<usize> = (0..string_count)
        .map(|_| r.u32().map(|o| o as usize))
        .collect::<Result<_, _>>()?;

    let is_utf8 = flags & UTF8_FLAG != 0;
    let pool_base = start + strings_start;
    let mut strings = Vec::with_capacity(string_count);

    for off in offsets {
        let at = pool_base + off;
        let mut sr = Reader::new(b);
        sr.pos = at;
        let text = if is_utf8 {
            let first = sr.u8_len()?;
            let second = sr.u8_len()?;
            let byte_len = if first >= 0x80 {
                ((first & 0x7F) << 8) | second
            } else {
                second
            };
            let raw = sr.take(byte_len)?;
            String::from_utf8_lossy(raw).into_owned()
        } else {
            let mut len = sr.u16()? as usize;
            if len >= 0x8000 {
                let high = sr.u16()?;
                len = ((len & 0x7FFF) << 16) | high as usize;
            }
            let raw = sr.take(len * 2)?;
            let mut units = Vec::with_capacity(len);
            for chunk in raw.as_chunks::<2>().0 {
                units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
            }
            String::from_utf16_lossy(&units)
        };
        strings.push(text);
    }
    Ok(strings)
}

impl<'a> Reader<'a> {
    fn u8_len(&mut self) -> Result<usize, String> {
        let v = self.take(1)?[0];
        Ok(v as usize)
    }
}

/// Parse an AXML blob into [`ParsedManifest`].
pub fn parse_axml(bytes: &[u8]) -> Result<ParsedManifest, String> {
    if bytes.len() < 8 {
        return Err("AXML too short".to_string());
    }
    let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if magic != 0x0300_0803 {
        return Err(format!("bad AXML magic: {magic:#x}"));
    }

    // First find the string pool chunk.
    let mut r = Reader::new(bytes);
    r.pos = 8;
    let mut strings: Vec<String> = Vec::new();

    while r.remaining() >= 8 {
        let chunk_start = r.pos;
        let chunk_type = r.u16()?;
        let _header = r.u16()?;
        let chunk_size = r.u32()? as usize;
        if chunk_type == 0x0001 {
            strings = parse_string_pool(bytes, chunk_start)?;
        }
        if chunk_start + chunk_size > bytes.len() {
            break;
        }
        r.pos = chunk_start + chunk_size;
    }

    if strings.is_empty() {
        return Err("AXML has no string pool".to_string());
    }

    let mut manifest = ParsedManifest::default();
    let mut r = Reader::new(bytes);
    r.pos = 8;

    while r.remaining() >= 8 {
        let chunk_start = r.pos;
        let chunk_type = r.u16()?;
        let _header = r.u16()?;
        let chunk_size = r.u32()? as usize;
        if chunk_type == 0x0102 {
            // Start tag.
            let _line = r.u32()?;
            let _comment = r.u32()?;
            let _ns = r.u32()?;
            let name_idx = r.u32()? as usize;
            let _attr_start = r.u16()?;
            let _attr_size = r.u16()?;
            let attr_count = r.u16()? as usize;
            let _id_idx = r.u16()?;
            let _class_idx = r.u16()?;
            let _style_idx = r.u16()?;

            let tag = strings.get(name_idx).cloned().unwrap_default();
            let mut attrs: BTreeMap<String, String> = BTreeMap::new();
            for _ in 0..attr_count {
                let _attr_ns = r.u32()?;
                let attr_name = r.u32()? as usize;
                let raw_idx = r.u32()? as usize;
                let _ = r.u16()?;
                let _res_type = r.u8()?;
                let _reserved = r.u8()?;
                let data = r.i32()?;
                let name = strings.get(attr_name).cloned().unwrap_default();
                let value = if let Some(raw) = strings.get(raw_idx).cloned() {
                    if !raw.is_empty() {
                        raw
                    } else {
                        data.to_string()
                    }
                } else {
                    data.to_string()
                };
                attrs.insert(name, value);
            }
            apply_attribute(&mut manifest, &tag, &attrs);
        }
        if chunk_start + chunk_size > bytes.len() {
            break;
        }
        r.pos = chunk_start + chunk_size;
    }

    Ok(manifest)
}

trait UnwrapDefault {
    fn unwrap_default(self) -> String;
}
impl UnwrapDefault for Option<String> {
    fn unwrap_default(self) -> String {
        self.unwrap_or_default()
    }
}

fn attr<'a>(attrs: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    attrs.get(key).map(|s| s.as_str()).or_else(|| {
        // AXML attribute names are often just the bare local name.
        attrs
            .iter()
            .find_map(|(k, v)| {
                if k.rsplit('/').next() == Some(key) && !v.is_empty() {
                    Some((k, v))
                } else {
                    None
                }
            })
            .map(|(_, v)| v.as_str())
    })
}

fn apply_attribute(manifest: &mut ParsedManifest, tag: &str, attrs: &BTreeMap<String, String>) {
    match tag {
        "manifest" => {
            if let Some(pkg) = attr(attrs, "package") {
                manifest.package = Some(pkg.to_string());
            }
            if let Some(v) = attr(attrs, "versionName") {
                manifest.version_name = Some(v.to_string());
            }
            if let Some(v) = attr(attrs, "versionCode") {
                manifest.version_code = v.parse().ok();
            }
        }
        "uses-sdk" => {
            if let Some(v) = attr(attrs, "minSdkVersion") {
                manifest.min_sdk = v.parse().ok();
            }
            if let Some(v) = attr(attrs, "targetSdkVersion") {
                manifest.target_sdk = v.parse().ok();
            }
        }
        "uses-permission" => {
            if let Some(p) = attr(attrs, "name") {
                manifest.permissions.push(p.to_string());
            }
        }
        "activity" => {
            if let Some(c) = attr(attrs, "name") {
                manifest.activities.push(c.to_string());
            }
        }
        "service" => {
            if let Some(c) = attr(attrs, "name") {
                manifest.services.push(c.to_string());
            }
        }
        "receiver" => {
            if let Some(c) = attr(attrs, "name") {
                manifest.receivers.push(c.to_string());
            }
        }
        "provider" => {
            if let Some(c) = attr(attrs, "name") {
                manifest.providers.push(c.to_string());
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty() {
        assert!(parse_axml(b"").is_err());
    }

    #[test]
    fn rejects_bad_magic() {
        let b = vec![0u8; 32];
        assert!(parse_axml(&b).is_err());
    }
}
