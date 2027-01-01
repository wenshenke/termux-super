//! Pure-Rust APK inspection: ZIP directory + binary AndroidManifest (AXML) +
//! v1 JAR signature certificate fingerprints + v2/v3 signing block detection.
//!
//! This module intentionally avoids Android SDK / aapt2. Structured deep parsing
//! of X.509 issuer/validity is best-effort: fields that cannot be decoded are
//! left `None` rather than failing the whole inspection.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;

use sha1::{Digest, Sha1};
use sha2::Sha256;
use zip::ZipArchive;

use super::axml::parse_axml;
use crate::error::{FileEngineError, FileEngineResult};

/// v1 (JAR) signature summary.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SignInfo {
    pub sha1: String,
    pub sha256: String,
    pub issuer: Option<String>,
    pub valid_from: Option<String>,
    pub valid_until: Option<String>,
}

/// Structured APK inspection result.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ApkInfo {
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
    /// Supported ABIs inferred from `lib/<abi>/` entries.
    pub abi_dependencies: Vec<String>,
    /// v1 JAR signature (if present).
    pub sign_v1: Option<SignInfo>,
    /// Whether an APK Signing Block (v2/v3) was detected.
    pub sign_v2v3: bool,
    /// Basic zipalign check result; `None` when not evaluated.
    pub aligned: Option<bool>,
    /// All bundled native libraries (`lib/<abi>/lib*.so`).
    pub native_libs: Vec<String>,
}

const APK_SIG_MAGIC: &[u8; 16] = b"APK Sig Block 42";

/// Parse an APK file and extract the structured summary above.
pub fn parse_apk(path: &str) -> FileEngineResult<ApkInfo> {
    let file = File::open(path).map_err(|e| FileEngineError::from_io_path(e, path))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| FileEngineError::InvalidArgument(format!("打开 APK 失败: {e}")))?;

    let mut manifest_bytes = Vec::new();
    let mut abi_dependencies: Vec<String> = Vec::new();
    let mut native_libs: Vec<String> = Vec::new();
    let mut sign_entry: Option<Vec<u8>> = None;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| FileEngineError::InvalidArgument(format!("读取 APK 条目失败: {e}")))?;
        let name = entry.name().to_string();

        if name == "AndroidManifest.xml" {
            let _ = entry.read_to_end(&mut manifest_bytes);
        } else if let Some(rest) = name.strip_prefix("lib/") {
            if let Some(abi) = rest.split('/').next() {
                if !abi_dependencies.iter().any(|a| a == abi) {
                    abi_dependencies.push(abi.to_string());
                }
            }
            if name.ends_with(".so") {
                native_libs.push(name.clone());
            }
        } else if name.starts_with("META-INF/") {
            let lower = name.to_ascii_uppercase();
            if (lower.ends_with(".RSA") || lower.ends_with(".DSA") || lower.ends_with(".EC"))
                && sign_entry.is_none()
            {
                let mut buf = Vec::new();
                let _ = entry.read_to_end(&mut buf);
                sign_entry = Some(buf);
            }
        }
    }

    let manifest = if manifest_bytes.is_empty() {
        None
    } else {
        parse_axml(&manifest_bytes)
            .map_err(|e| FileEngineError::InvalidArgument(format!("解析 AXML 失败: {e}")))
            .ok()
    };

    let sign_v1 = sign_entry.and_then(|der| parse_v1_signature(&der));
    let sign_v2v3 = detect_v2v3_block(path)?;

    let m = manifest.unwrap_or_default();
    Ok(ApkInfo {
        package: m.package,
        version_name: m.version_name,
        version_code: m.version_code,
        min_sdk: m.min_sdk,
        target_sdk: m.target_sdk,
        permissions: m.permissions,
        activities: m.activities,
        services: m.services,
        receivers: m.receivers,
        providers: m.providers,
        abi_dependencies,
        sign_v1,
        sign_v2v3,
        aligned: None,
        native_libs,
    })
}

// ---------------------------------------------------------------------------
// v2/v3 signing block detection
// ---------------------------------------------------------------------------

fn detect_v2v3_block(path: &str) -> FileEngineResult<bool> {
    let file = File::open(path).map_err(|e| FileEngineError::from_io_path(e, path))?;
    let len = file
        .metadata()
        .map_err(|e| FileEngineError::from_io_path(e, path))?
        .len();
    if len < 22 {
        return Ok(false);
    }
    // Locate EOCD record signature PK\x05\x06.
    let tail_start = len.saturating_sub(65536);
    let mut buf = vec![0u8; (len - tail_start) as usize];
    file.read_exact_at(&mut buf, tail_start)
        .map_err(|e| FileEngineError::from_io_path(e, path))?;

    let eocd = (0..buf.len().saturating_sub(4)).rfind(|&i| &buf[i..i + 4] == b"PK\x05\x06");
    let Some(eocd) = eocd else { return Ok(false) };
    let cd_off = u32::from_le_bytes([
        buf[eocd + 16],
        buf[eocd + 17],
        buf[eocd + 18],
        buf[eocd + 19],
    ]) as u64;

    // Signing block sits directly before the central directory; its last 16
    // bytes are the magic.
    if cd_off < 24 {
        return Ok(false);
    }
    let mut magic = [0u8; 16];
    file.read_exact_at(&mut magic, cd_off - 16)
        .map_err(|e| FileEngineError::from_io_path(e, path))?;
    Ok(&magic == APK_SIG_MAGIC)
}

// ---------------------------------------------------------------------------
// v1 PKCS#7 / X.509 best-effort parsing
// ---------------------------------------------------------------------------

struct Tlv<'a> {
    tag: u8,
    content: &'a [u8],
    rest: &'a [u8],
}

fn tlv(b: &'_ [u8]) -> Option<Tlv<'_>> {
    if b.len() < 2 {
        return None;
    }
    let tag = b[0];
    let mut len = b[1] as usize;
    let mut i = 2;
    if len & 0x80 != 0 {
        let n = len & 0x7f;
        if n == 0 || n > 3 || b.len() < 2 + n {
            return None;
        }
        len = 0;
        for k in 0..n {
            len = (len << 8) | b[2 + k] as usize;
        }
        i += n;
    }
    if i + len > b.len() {
        return None;
    }
    Some(Tlv {
        tag,
        content: &b[i..i + len],
        rest: &b[i + len..],
    })
}

fn extract_first_cert(der: &[u8]) -> Option<Vec<u8>> {
    let outer = tlv(der)?; // ContentInfo SEQUENCE
    let mut body = outer.content;
    // Skip OID, then [0] EXPLICIT SignedData.
    let oid = tlv(body)?;
    body = oid.rest;
    let signed_data = tlv(body)?;
    let mut sd = signed_data.content;
    // Skip version, digestAlgorithms SET, contentInfo SEQUENCE.
    let _version = tlv(sd)?;
    sd = _version.rest;
    let _digests = tlv(sd)?;
    sd = _digests.rest;
    let _inner_ci = tlv(sd)?;
    sd = _inner_ci.rest;
    // certificates [0] EXPLICIT SET OF Certificate.
    let certs = tlv(sd)?;
    let cert_set = certs.content;
    let cert = tlv(cert_set)?;
    Some(cert.content.to_vec())
}

fn decode_string_tag(tag: u8, content: &[u8]) -> Option<String> {
    match tag {
        0x0C | 0x13 | 0x16 | 0x1A | 0x1B => Some(String::from_utf8_lossy(content).into_owned()),
        _ => None,
    }
}

fn parse_cert_issuer(cert: &[u8]) -> Option<String> {
    let outer = tlv(cert)?;
    let mut tbs = outer.content;
    // Optional version [0].
    let first = tlv(tbs)?;
    if first.tag == 0xA0 {
        tbs = first.rest;
    }
    let _serial = tlv(tbs)?;
    tbs = _serial.rest;
    let _sigalg = tlv(tbs)?;
    tbs = _sigalg.rest;
    let issuer = tlv(tbs)?;
    // Walk RDN sequence for a string attribute.
    let mut rdns = issuer.content;
    while let Some(rdn) = tlv(rdns) {
        let mut attrs = rdn.content;
        while let Some(attr) = tlv(attrs) {
            let mut values = attr.content;
            while let Some(v) = tlv(values) {
                if let Some(s) = decode_string_tag(v.tag, v.content) {
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
                values = v.rest;
            }
            attrs = attr.rest;
        }
        rdns = rdn.rest;
    }
    None
}

fn parse_cert_validity(cert: &[u8]) -> (Option<String>, Option<String>) {
    let Some(outer) = tlv(cert) else {
        return (None, None);
    };
    let mut tbs = outer.content;
    let first = tlv(tbs);
    if let Some(f) = first {
        if f.tag == 0xA0 {
            tbs = f.rest;
        }
    }
    let skip = (|| -> Option<()> {
        let s = tlv(tbs)?;
        tbs = s.rest;
        let a = tlv(tbs)?;
        tbs = a.rest;
        let i = tlv(tbs)?;
        tbs = i.rest;
        Some(())
    })();
    if skip.is_none() {
        return (None, None);
    }
    let validity = tlv(tbs);
    let Some(validity) = validity else {
        return (None, None);
    };
    let mut v = validity.content;
    let not_before = tlv(v);
    let Some(nb) = not_before else {
        return (None, None);
    };
    v = nb.rest;
    let not_after = tlv(v);
    let na = not_after.map(|x| x.content);
    (
        decode_string_tag(nb.tag, nb.content),
        na.and_then(|c| decode_string_tag(0x17, c)),
    )
}

fn parse_v1_signature(der: &[u8]) -> Option<SignInfo> {
    let cert = extract_first_cert(der)?;
    let sha1 = to_hex(Sha1::digest(&cert));
    let sha256 = to_hex(Sha256::digest(&cert));
    let issuer = parse_cert_issuer(&cert);
    let (valid_from, valid_until) = parse_cert_validity(&cert);
    Some(SignInfo {
        sha1,
        sha256,
        issuer,
        valid_from,
        valid_until,
    })
}

fn to_hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Parse `aapt2 dump badging` text into an [`ApkInfo`] (cross-validation path).
pub fn parse_badging(text: &str) -> ApkInfo {
    let mut info = ApkInfo::default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("package:") {
            info.package = capture_quote(rest, "name");
            info.version_name = capture_quote(rest, "versionName");
            info.version_code = capture_quote(rest, "versionCode").and_then(|v| v.parse().ok());
        } else if let Some(rest) = line.strip_prefix("uses-permission:") {
            if let Some(p) = capture_quote(rest, "name") {
                info.permissions.push(p);
            }
        } else if let Some(rest) = line.strip_prefix("sdkVersion:") {
            info.min_sdk = rest.trim_matches('\'').parse().ok();
        } else if let Some(rest) = line.strip_prefix("targetSdkVersion:") {
            info.target_sdk = rest.trim_matches('\'').parse().ok();
        }
    }
    info
}

fn capture_quote(text: &str, key: &str) -> Option<String> {
    let pattern = format!("{key}='");
    let at = text.find(&pattern)? + pattern.len();
    let end = text[at..].find('\'')? + at;
    Some(text[at..end].to_string())
}

/// Cross-validate the APK with `aapt2 dump badging` when the tool is present.
pub async fn apk_info_via_aapt2(
    runner: &super::runner::ToolchainRunner,
    path: &str,
) -> FileEngineResult<ApkInfo> {
    let command = runner
        .resolve_command(super::runner::ToolKind::Aapt2)
        .await?
        .ok_or_else(|| FileEngineError::tool_unavailable("aapt2", "pkg install -y aapt2"))?;
    let outcome = runner
        .run(
            &command,
            &["dump".to_string(), "badging".to_string(), path.to_string()],
            None,
            Some(60),
        )
        .await?;
    if !outcome.success {
        return Err(FileEngineError::InvalidArgument(format!(
            "aapt2 解析失败: {}",
            outcome.stdout.lines().next().unwrap_or_default()
        )));
    }
    Ok(parse_badging(&outcome.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    #[test]
    fn missing_apk_errors() {
        assert!(parse_apk("/nonexistent/does-not-exist.apk").is_err());
    }

    #[test]
    fn tlv_roundtrip() {
        let der = [0x30, 0x03, 0x01, 0x02, 0x03];
        let t = tlv(&der).unwrap();
        assert_eq!(t.tag, 0x30);
        assert_eq!(t.content, &[1, 2, 3]);
    }

    #[test]
    fn constructed_zip_extracts_abi_and_native_libs() {
        let tmp = tempfile::tempdir().unwrap();
        let apk = tmp.path().join("app.apk");
        let file = File::create(&apk).unwrap();
        let mut zw = ZipWriter::new(file);
        zw.start_file("lib/arm64-v8a/libfoo.so", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"so-bytes").unwrap();
        zw.finish().unwrap();

        let info = parse_apk(apk.to_str().unwrap()).unwrap();
        assert_eq!(info.abi_dependencies, vec!["arm64-v8a".to_string()]);
        assert_eq!(
            info.native_libs,
            vec!["lib/arm64-v8a/libfoo.so".to_string()]
        );
        assert!(info.package.is_none());
        assert!(!info.sign_v2v3);
    }
}
