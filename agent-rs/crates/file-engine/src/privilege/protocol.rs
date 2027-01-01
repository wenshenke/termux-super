//! Protocol encoding for the persistent Root/Shizuku shell channels.
//!
//! Every request is wrapped with unique boundary markers so the reader task can
//! correlate output streams back to the caller. Free-form values (paths,
//! names) are base64-encoded before going on the wire, which keeps spaces,
//! newlines, CJK characters and emoji safe across the shell boundary.

use base64::engine::{general_purpose::STANDARD, Engine as _};

/// Begin marker: `FBEG::<request_id>`.
pub fn begin_marker(id: u64) -> String {
    format!("FBEG::<{id}>")
}

/// End marker: `FEND::<request_id>::<exit_code>`.
pub fn end_marker(id: u64, exit_code: i32) -> String {
    format!("FEND::<{id}>::{exit_code}")
}

/// Parse a `FBEG::<id>` line; returns the request id.
pub fn parse_begin(line: &str) -> Option<u64> {
    let rest = line.strip_prefix("FBEG::<")?;
    let end = rest.strip_suffix('>')?;
    end.parse::<u64>().ok()
}

/// Parse a `FEND::<id>::<rc>` line; returns (id, exit_code).
pub fn parse_end(line: &str) -> Option<(u64, i32)> {
    let rest = line.strip_prefix("FEND::<")?;
    let mut parts = rest.split(">::");
    let id = parts.next()?.parse::<u64>().ok()?;
    let rc = parts.next().unwrap_or("0").parse::<i32>().ok()?;
    Some((id, rc))
}

/// Base64-encode a byte slice.
pub fn b64_encode(data: &[u8]) -> String {
    STANDARD.encode(data)
}

/// Base64-decode, lossy on invalid input.
pub fn b64_decode(text: &str) -> Vec<u8> {
    STANDARD.decode(text.trim()).unwrap_or_default()
}

/// Base64-encode a string and return it as an owned string.
pub fn b64_encode_str(text: &str) -> String {
    b64_encode(text.as_bytes())
}

/// Decode a base64 string back to UTF-8 lossy string.
pub fn b64_decode_str(text: &str) -> String {
    String::from_utf8_lossy(&b64_decode(text)).into_owned()
}

/// Shell single-quote a string: wrap in single quotes, escape embedded single
/// quotes as `'\''`.
pub fn shell_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        match ch {
            '\'' => out.push_str("'\\''"),
            _ => out.push(ch),
        }
    }
    out.push('\'');
    out
}

/// Build a shell `chmod` octal mode string from a mode number.
pub fn mode_octal(mode: u32) -> String {
    format!("{:04o}", mode & 0o7777)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_round_trip() {
        let id = 42;
        assert_eq!(parse_begin(&begin_marker(id)), Some(id));
        assert_eq!(parse_end(&end_marker(id, 127)), Some((id, 127)));
        assert!(parse_begin("junk").is_none());
        assert!(parse_end("junk").is_none());
    }

    #[test]
    fn base64_roundtrip_special() {
        let raw = " 中文 空格\n换行 😀 emoji";
        let enc = b64_encode_str(raw);
        assert_eq!(b64_decode_str(&enc), raw);
    }

    #[test]
    fn shell_quote_escapes_single_quote() {
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        assert_eq!(shell_quote("/sdcard/Download"), "'/sdcard/Download'");
    }
}
