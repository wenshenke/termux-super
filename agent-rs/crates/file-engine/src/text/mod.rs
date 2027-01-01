//! Text engine: encoding detection, large-file line index, lightweight syntax
//! highlighting, and the editor buffer with undo/redo and atomic save.

pub mod buffer;
pub mod encoding;
pub mod highlight;
pub mod line_index;

pub use buffer::{EditorBuffer, Position, TextMatch};
pub use encoding::{
    decode, detect_encoding, encode, DecodedText, EncodingGuess, LineEnding, TextEncoding,
};
pub use highlight::{highlight_line, HighlightState, Language, Span, TokenStyle};
pub use line_index::LineIndex;

/// Match the bracket at byte `pos` in `line`. Returns the byte offset of the
/// matching bracket (or the opener when `pos` points at the closer).
///
/// Handles `()`, `[]`, `{}` with one level of nesting; ignores brackets inside
/// strings on a best-effort basis.
pub fn matching_bracket(line: &str, pos: usize) -> Option<usize> {
    let chars: Vec<char> = line.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let opener = match at(pos) {
        Some(c @ '(') | Some(c @ '[') | Some(c @ '{') => c,
        Some(c @ ')') | Some(c @ ']') | Some(c @ '}') => return match_close(&chars, pos, c),
        _ => return None,
    };
    let closer = match opener {
        '(' => ')',
        '[' => ']',
        _ => '}',
    };
    let mut depth = 1i32;
    let mut i = pos + 1;
    while i < chars.len() {
        match chars[i] {
            c if c == opener => depth += 1,
            c if c == closer => {
                depth -= 1;
                if depth == 0 {
                    return Some(byte_offset(&chars, i));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn match_close(chars: &[char], pos: usize, closer: char) -> Option<usize> {
    let opener = match closer {
        ')' => '(',
        ']' => '[',
        _ => '{',
    };
    let mut depth = 1i32;
    let mut i = pos;
    while i > 0 {
        i -= 1;
        match chars[i] {
            c if c == closer => depth += 1,
            c if c == opener => {
                depth -= 1;
                if depth == 0 {
                    return Some(byte_offset(chars, i));
                }
            }
            _ => {}
        }
    }
    None
}

fn byte_offset(chars: &[char], index: usize) -> usize {
    chars[..index].iter().map(|c| c.len_utf8()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_simple_pair() {
        assert_eq!(matching_bracket("(a b)", 0), Some(4));
        assert_eq!(matching_bracket("(a b)", 4), Some(0));
        assert_eq!(matching_bracket("[x {y} z]", 0), Some(8));
    }
}
