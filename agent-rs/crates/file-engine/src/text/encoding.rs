//! Text encoding detection and round-trip encode/decode.

use chardetng::EncodingDetector;

use crate::error::FileEngineResult;

/// Supported text encodings for the built-in editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Gb18030,
    Big5,
}

impl TextEncoding {
    /// Encoding label understood by `encoding_rs`.
    pub fn label(&self) -> &'static str {
        match self {
            TextEncoding::Utf8 | TextEncoding::Utf8Bom => "utf-8",
            TextEncoding::Utf16Le => "utf-16le",
            TextEncoding::Utf16Be => "utf-16be",
            TextEncoding::Gb18030 => "gb18030",
            TextEncoding::Big5 => "big5",
        }
    }

    /// Parse a label (e.g. from the manual encoding picker).
    pub fn from_label(label: &str) -> Option<Self> {
        match label.to_lowercase().replace('-', "").as_str() {
            "utf8" | "utf8bom" => Some(TextEncoding::Utf8),
            "utf16le" => Some(TextEncoding::Utf16Le),
            "utf16be" => Some(TextEncoding::Utf16Be),
            "gb18030" | "gbk" | "gb2312" => Some(TextEncoding::Gb18030),
            "big5" => Some(TextEncoding::Big5),
            _ => None,
        }
    }
}

/// Detected / configured line ending style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
    /// Mixed LF and CRLF in the source.
    Mixed,
}

/// Decoded text ready for the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    pub text: String,
    pub encoding: TextEncoding,
    pub had_bom: bool,
    pub line_ending: LineEnding,
}

/// Result of decoding raw bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodingGuess {
    pub encoding: TextEncoding,
    pub had_bom: bool,
}

fn detect_bom(bytes: &[u8]) -> Option<EncodingGuess> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Some(EncodingGuess {
            encoding: TextEncoding::Utf8Bom,
            had_bom: true,
        })
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        Some(EncodingGuess {
            encoding: TextEncoding::Utf16Le,
            had_bom: true,
        })
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        Some(EncodingGuess {
            encoding: TextEncoding::Utf16Be,
            had_bom: true,
        })
    } else {
        None
    }
}

/// Detect the encoding of `bytes` without decoding.
pub fn detect_encoding(bytes: &[u8]) -> EncodingGuess {
    if let Some(bom) = detect_bom(bytes) {
        return bom;
    }

    if std::str::from_utf8(bytes).is_ok() {
        return EncodingGuess {
            encoding: TextEncoding::Utf8,
            had_bom: false,
        };
    }

    let mut detector = EncodingDetector::new();
    detector.feed(bytes, false);
    let encoding = detector.guess(None, true);
    let label = encoding.name();
    let enc = match label {
        "GB18030" | "GBK" | "GB2312" => TextEncoding::Gb18030,
        "BIG5" => TextEncoding::Big5,
        "UTF-16" | "UTF-16LE" => TextEncoding::Utf16Le,
        "UTF-16BE" => TextEncoding::Utf16Be,
        _ => TextEncoding::Gb18030,
    };
    EncodingGuess {
        encoding: enc,
        had_bom: false,
    }
}

fn encoding_rs(enc: TextEncoding) -> &'static encoding_rs::Encoding {
    match enc {
        TextEncoding::Utf8 | TextEncoding::Utf8Bom => encoding_rs::UTF_8,
        TextEncoding::Utf16Le => encoding_rs::UTF_16LE,
        TextEncoding::Utf16Be => encoding_rs::UTF_16BE,
        TextEncoding::Gb18030 => encoding_rs::GB18030,
        TextEncoding::Big5 => encoding_rs::BIG5,
    }
}

fn detect_line_ending(text: &str) -> LineEnding {
    let crlf = text.matches("\r\n").count();
    let bare_lf = text.matches('\n').count().saturating_sub(crlf);
    match (crlf > 0, bare_lf > 0) {
        (true, true) => LineEnding::Mixed,
        (true, false) => LineEnding::Crlf,
        _ => LineEnding::Lf,
    }
}

/// Decode raw bytes into a [`DecodedText`]. Invalid bytes are replaced with
/// Unicode replacement characters rather than failing the open.
pub fn decode(bytes: &[u8]) -> FileEngineResult<DecodedText> {
    let guess = detect_encoding(bytes);
    let payload = match guess.encoding {
        TextEncoding::Utf8Bom => &bytes[3..],
        TextEncoding::Utf16Le => &bytes[2..],
        TextEncoding::Utf16Be => &bytes[2..],
        _ => bytes,
    };

    let encoding = encoding_rs(guess.encoding);
    let (cow, _, _) = encoding.decode(payload);
    let text = cow.into_owned();
    let line_ending = detect_line_ending(&text);
    Ok(DecodedText {
        text,
        encoding: guess.encoding,
        had_bom: guess.had_bom,
        line_ending,
    })
}

/// Encode `text` to bytes, applying the target encoding and line ending.
///
/// When `bom` is true (or the source encoding already had a BOM), a BOM is
/// prepended for encodings that use one.
pub fn encode(
    text: &str,
    encoding: TextEncoding,
    line_ending: LineEnding,
    bom: bool,
) -> FileEngineResult<Vec<u8>> {
    let normalised = match line_ending {
        LineEnding::Crlf => text.replace("\r\n", "\n").replace('\n', "\r\n"),
        LineEnding::Lf => text.replace("\r\n", "\n"),
        LineEnding::Mixed => text.to_string(),
    };

    let enc = encoding_rs(encoding);
    let (cow, _, _) = enc.encode(&normalised);
    let mut out = cow.into_owned();

    if bom {
        match encoding {
            TextEncoding::Utf8Bom => out = [vec![0xEF, 0xBB, 0xBF], out].concat(),
            TextEncoding::Utf16Le => out = [vec![0xFF, 0xFE], out].concat(),
            TextEncoding::Utf16Be => out = [vec![0xFE, 0xFF], out].concat(),
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_roundtrip() {
        let text = "你好，world\n第二行";
        let bytes = encode(text, TextEncoding::Utf8, LineEnding::Lf, false).unwrap();
        let decoded = decode(&bytes).unwrap();
        assert_eq!(decoded.text, text);
        assert_eq!(decoded.encoding, TextEncoding::Utf8);
    }

    #[test]
    fn gbk_roundtrip() {
        let text = "中文编码测试：ABC 123";
        let bytes = encode(text, TextEncoding::Gb18030, LineEnding::Lf, false).unwrap();
        let decoded = decode(&bytes).unwrap();
        assert_eq!(decoded.text, text);
    }

    #[test]
    fn bom_detected() {
        let bytes = [0xEF, 0xBB, 0xBF, b'h', b'i'];
        let guess = detect_encoding(&bytes);
        assert!(guess.had_bom);
        assert_eq!(guess.encoding, TextEncoding::Utf8Bom);
    }

    #[test]
    fn crlf_detected() {
        let text = "a\r\nb\r\nc";
        assert_eq!(detect_line_ending(text), LineEnding::Crlf);
        let text = "a\nb\nc";
        assert_eq!(detect_line_ending(text), LineEnding::Lf);
        let text = "a\r\nb\nc";
        assert_eq!(detect_line_ending(text), LineEnding::Mixed);
    }
}
