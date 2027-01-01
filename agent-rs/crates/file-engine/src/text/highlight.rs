//! Lightweight regex-free syntax highlighter.
//!
//! Produces byte-range [`Span`]s with a [`TokenStyle`]. The highlighter keeps a
//! small [`HighlightState`] so block comments and multi-line strings continue
//! across lines; the caller owns the buffer and resets the state when opening
//! a new file.

use std::collections::HashSet;

/// Language understood by the highlighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Language {
    Shell,
    Python,
    Js,
    Ts,
    Rust,
    Java,
    Kotlin,
    C,
    Cpp,
    Json,
    Xml,
    Html,
    Css,
    Smali,
    Yaml,
    Markdown,
    Ini,
    Plain,
}

impl Language {
    /// Guess a language from a file name / extension.
    pub fn from_path(path: &str) -> Self {
        let ext = std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_lowercase();
        match ext.as_str() {
            "sh" | "bash" | "zsh" => Language::Shell,
            "py" => Language::Python,
            "js" | "mjs" | "cjs" => Language::Js,
            "ts" => Language::Ts,
            "rs" => Language::Rust,
            "java" => Language::Java,
            "kt" => Language::Kotlin,
            "c" => Language::C,
            "h" => Language::Cpp,
            "cpp" | "cc" | "cxx" | "hpp" => Language::Cpp,
            "json" => Language::Json,
            "xml" => Language::Xml,
            "html" | "htm" => Language::Html,
            "css" => Language::Css,
            "smali" => Language::Smali,
            "yml" | "yaml" => Language::Yaml,
            "md" => Language::Markdown,
            "ini" | "conf" | "properties" => Language::Ini,
            _ => Language::Plain,
        }
    }
}

/// Token classification produced by the highlighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TokenStyle {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    Punctuation,
    Plain,
}

/// A highlighted span over byte ranges of one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: (usize, usize),
    pub style: TokenStyle,
}

/// Continuation state between lines.
#[derive(Debug, Clone, Default)]
pub struct HighlightState {
    /// Currently inside a `/* ... */` block comment.
    pub in_block_comment: bool,
    /// Currently inside a string opened with this quote character.
    pub open_string: Option<char>,
}

fn keywords(lang: Language) -> HashSet<&'static str> {
    let common = [
        "if", "else", "for", "while", "return", "break", "continue", "switch", "case", "default",
        "do", "goto", "void", "int", "char", "long", "short", "unsigned", "const", "static",
        "extern", "struct", "enum", "union", "typedef", "sizeof", "typeof", "new", "delete",
        "this", "null", "true", "false", "nullptr",
    ];
    let mut set: HashSet<&'static str> = common.into_iter().collect();
    match lang {
        Language::Python => {
            for k in [
                "def", "class", "import", "from", "as", "with", "as", "lambda", "pass", "raise",
                "try", "except", "finally", "and", "or", "not", "in", "is", "yield", "global",
                "nonlocal", "assert", "del",
            ] {
                set.insert(k);
            }
        }
        Language::Rust => {
            for k in [
                "fn", "let", "mut", "impl", "trait", "impl", "pub", "crate", "mod", "use", "move",
                "ref", "match", "loop", "ref", "dyn", "where", "self", "Self", "box", "Box", "Vec",
                "String", "Option", "Result",
            ] {
                set.insert(k);
            }
        }
        Language::Java | Language::Kotlin => {
            for k in [
                "public",
                "private",
                "protected",
                "final",
                "abstract",
                "interface",
                "extends",
                "implements",
                "package",
                "import",
                "synchronized",
                "volatile",
                "byte",
                "boolean",
                "float",
                "double",
                "class",
                "enum",
            ] {
                set.insert(k);
            }
        }
        Language::Shell => {
            for k in [
                "if", "then", "else", "elif", "fi", "case", "esac", "for", "while", "until", "do",
                "done", "function", "return", "local", "export", "read", "echo", "cd", "exit",
                "set", "shift", "break", "continue",
            ] {
                set.insert(k);
            }
        }
        Language::Smali => {
            for k in [
                ".class",
                ".method",
                ".end method",
                ".field",
                ".super",
                ".implements",
                ".param",
                ".line",
                ".prologue",
                "move",
                "move-object",
                "move-result",
                "if-eq",
                "if-ne",
                "if-eqz",
                "if-nez",
                "goto",
                "new-instance",
                "invoke",
                "return",
                "sget",
                "sput",
                "iget",
                "iput",
                "const",
                "checkcast",
            ] {
                set.insert(k);
            }
        }
        _ => {}
    }
    set
}

fn line_comment(lang: Language) -> Option<&'static str> {
    match lang {
        Language::Shell | Language::Python | Language::Yaml => Some("#"),
        Language::Smali | Language::Ini => Some("#"),
        Language::Markdown => None,
        _ => Some("//"),
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Highlight one line, advancing `state` for cross-line comments/strings.
pub fn highlight_line(line: &str, lang: Language, state: &mut HighlightState) -> Vec<Span> {
    let kw = keywords(lang);
    let comment_marker = line_comment(lang);
    let mut spans = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0usize;
    let byte = |c: usize| -> usize { chars[..c].iter().map(|c| c.len_utf8()).sum() };

    while i < chars.len() {
        let c = chars[i];

        // Continue an open block comment.
        if state.in_block_comment {
            let start = i;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            if i < chars.len() {
                i += 2; // consume */
                state.in_block_comment = false;
            }
            spans.push(Span {
                range: (byte(start), byte(i)),
                style: TokenStyle::Comment,
            });
            continue;
        }

        // Continue an open string.
        if let Some(quote) = state.open_string {
            let start = i;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            if i >= chars.len() {
                state.open_string = Some(quote);
            } else {
                state.open_string = None;
            }
            spans.push(Span {
                range: (byte(start), byte(i)),
                style: TokenStyle::String,
            });
            continue;
        }

        // Whitespace.
        if c.is_whitespace() {
            i += 1;
            continue;
        }

        // Strings (checked before punctuation so quotes are not tokenized as symbols).
        if c == '"' || c == '\'' || c == '`' {
            state.open_string = Some(c);
            continue;
        }

        // Punctuation.
        if c.is_ascii_punctuation() {
            // Block comment start `/*` for C-like languages.
            if lang != Language::Shell
                && lang != Language::Python
                && lang != Language::Yaml
                && c == '/'
                && chars.get(i + 1) == Some(&'*')
            {
                state.in_block_comment = true;
                continue;
            }
            let start = i;
            i += 1;
            spans.push(Span {
                range: (byte(start), byte(i)),
                style: TokenStyle::Punctuation,
            });
            continue;
        }

        // Line comment.
        if let Some(marker) = comment_marker {
            if line[byte(i)..].starts_with(marker) {
                spans.push(Span {
                    range: (byte(i), byte(chars.len())),
                    style: TokenStyle::Comment,
                });
                break;
            }
        }

        // Number.
        if c.is_ascii_digit()
            || (c == '.'
                && chars
                    .get(i + 1)
                    .map(|x| x.is_ascii_digit())
                    .unwrap_or(false))
        {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric()
                    || chars[i] == '.'
                    || chars[i] == '_'
                    || chars[i] == 'x')
            {
                i += 1;
            }
            spans.push(Span {
                range: (byte(start), byte(i)),
                style: TokenStyle::Number,
            });
            continue;
        }

        // Identifier / keyword.
        if is_ident_start(c) {
            let start = i;
            while i < chars.len() && is_ident_char(chars[i]) {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            let style = if kw.contains(ident.as_str()) {
                TokenStyle::Keyword
            } else if chars.get(i) == Some(&'(') {
                TokenStyle::Function
            } else if ident
                .chars()
                .next()
                .map(|x| x.is_uppercase())
                .unwrap_or(false)
            {
                TokenStyle::Type
            } else {
                TokenStyle::Plain
            };
            spans.push(Span {
                range: (byte(start), byte(i)),
                style,
            });
            continue;
        }

        i += 1;
    }

    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_keywords_and_strings() {
        let mut state = HighlightState::default();
        let spans = highlight_line("fn main() { let x = \"hi\"; }", Language::Rust, &mut state);
        let kinds: Vec<TokenStyle> = spans.iter().map(|s| s.style).collect();
        assert!(kinds.contains(&TokenStyle::Keyword));
        assert!(kinds.contains(&TokenStyle::String));
        assert!(kinds.contains(&TokenStyle::Function));
    }

    #[test]
    fn continues_block_comment() {
        let mut state = HighlightState::default();
        highlight_line("/* one", Language::Cpp, &mut state);
        assert!(state.in_block_comment);
        let spans = highlight_line("two */", Language::Cpp, &mut state);
        assert!(!state.in_block_comment);
        assert!(spans.iter().all(|s| s.style == TokenStyle::Comment));
    }

    #[test]
    fn plain_has_no_keyword_spans() {
        let mut state = HighlightState::default();
        let spans = highlight_line("just some text", Language::Plain, &mut state);
        assert!(spends_plain(&spans));
    }

    fn spends_plain(spans: &[Span]) -> bool {
        spans
            .iter()
            .all(|s| s.style == TokenStyle::Plain || s.style == TokenStyle::Punctuation)
    }
}
