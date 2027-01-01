//! A minimal CommonMark -> styled block model for the message stream.
//!
//! [`pulldown_cmark`](https://crates.io/crates/pulldown-cmark) produces the
//! parser stream; this module reduces it to a list of [`MarkdownBlock`]s with
//! inline [`TextSpan`] styling that `ui-pages` lays out and draws with its own
//! text engine. No markdown widgets are imported from the system.

use crate::text::TextStyle;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

/// Kind of a top-level layout block.
#[derive(Clone, PartialEq, Debug)]
pub enum BlockKind {
    /// Heading level 1..=6.
    Heading(u8),
    /// Plain paragraph.
    Paragraph,
    /// List item at the given nesting depth; `ordered` and `ordinal` apply to
    /// ordered lists.
    ListItem {
        ordered: bool,
        ordinal: u32,
        depth: u32,
    },
    /// Block quote with a leading rule bar.
    BlockQuote,
    /// Fenced / indented code block with an optional language tag and a
    /// "copy marker" affordance rendered by the page layer.
    CodeBlock {
        language: String,
        code: String,
        copy_marker: bool,
    },
    /// Horizontal divider.
    Divider,
}

/// Inline styling carried by a text span.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct SpanStyle {
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    /// Inline code capsule.
    pub code: bool,
    /// Optional link destination.
    pub link: Option<String>,
}

/// A run of text sharing one inline style.
#[derive(Clone, PartialEq, Debug)]
pub struct TextSpan {
    pub text: String,
    pub style: SpanStyle,
}

/// A laid-out block: one kind plus its styled spans.
#[derive(Clone, PartialEq, Debug)]
pub struct MarkdownBlock {
    pub kind: BlockKind,
    pub spans: Vec<TextSpan>,
}

impl MarkdownBlock {
    /// Concatenated plain text of all spans (useful for measurement / search).
    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// A fully parsed Markdown document.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct MarkdownDoc {
    pub blocks: Vec<MarkdownBlock>,
}

impl MarkdownDoc {
    /// Parse a CommonMark source string into the block model.
    pub fn parse(source: &str) -> Self {
        let mut parser = MarkdownParser::default();
        for event in Parser::new(source) {
            parser.handle(event);
        }
        parser.finish();
        MarkdownDoc {
            blocks: parser.blocks,
        }
    }
}

#[derive(Default)]
struct MarkdownParser {
    blocks: Vec<MarkdownBlock>,
    // Current inline style state.
    bold: bool,
    italic: bool,
    strikethrough: bool,
    current_link: Option<String>,
    // Block nesting state.
    in_block: bool,
    in_blockquote: bool,
    in_list: bool,
    ordered: bool,
    list_depth: u32,
    ordinal: u32,
    // Code block accumulation.
    code_lang: String,
    code_buf: String,
    in_code_block: bool,
}

impl MarkdownParser {
    fn current_style(&self) -> SpanStyle {
        SpanStyle {
            bold: self.bold,
            italic: self.italic,
            strikethrough: self.strikethrough,
            code: false,
            link: self.current_link.clone(),
        }
    }

    fn push_span(&mut self, text: &str, style: SpanStyle) {
        if text.is_empty() {
            return;
        }
        // Merge with the previous span when the style matches.
        if let Some(last) = self.blocks.last_mut().and_then(|b| b.spans.last_mut()) {
            if last.style == style {
                last.text.push_str(text);
                return;
            }
        }
        self.blocks
            .last_mut()
            .expect("span must be added inside a block")
            .spans
            .push(TextSpan {
                text: text.to_string(),
                style,
            });
    }

    fn open_block(&mut self, kind: BlockKind) {
        self.blocks.push(MarkdownBlock {
            kind,
            spans: Vec::new(),
        });
        self.in_block = true;
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    self.open_block(BlockKind::Heading(level_as_u8(level)))
                }
                Tag::Paragraph => {
                    if !self.in_block {
                        self.open_block(BlockKind::Paragraph);
                    }
                }
                Tag::BlockQuote(_) => {
                    self.in_blockquote = true;
                    self.open_block(BlockKind::BlockQuote);
                }
                Tag::CodeBlock(kind) => {
                    self.in_code_block = true;
                    self.code_buf.clear();
                    self.code_lang = match kind {
                        pulldown_cmark::CodeBlockKind::Fenced(lang) => lang.trim().to_string(),
                        pulldown_cmark::CodeBlockKind::Indented => String::new(),
                    };
                }
                Tag::List(first) => {
                    self.in_list = true;
                    self.ordered = first.is_some();
                    self.ordinal = first.unwrap_or(1) as u32;
                    self.list_depth += 1;
                }
                Tag::Item => {
                    let ordinal = self.ordinal;
                    self.open_block(BlockKind::ListItem {
                        ordered: self.ordered,
                        ordinal,
                        depth: self.list_depth - 1,
                    });
                    if self.ordered {
                        self.ordinal += 1;
                    }
                }
                Tag::Emphasis => self.italic = true,
                Tag::Strong => self.bold = true,
                Tag::Strikethrough => self.strikethrough = true,
                Tag::Link { dest_url, .. } => {
                    self.current_link = Some(dest_url.to_string());
                }
                Tag::Image { dest_url, .. } => {
                    self.current_link = Some(dest_url.to_string());
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) | TagEnd::Paragraph => self.in_block = false,
                TagEnd::BlockQuote(_) => {
                    self.in_blockquote = false;
                    self.in_block = false;
                }
                TagEnd::CodeBlock => {
                    self.in_code_block = false;
                    let code = std::mem::take(&mut self.code_buf);
                    let language = std::mem::take(&mut self.code_lang);
                    let code = code.trim_end_matches('\n').to_string();
                    self.blocks.push(MarkdownBlock {
                        kind: BlockKind::CodeBlock {
                            language,
                            code,
                            copy_marker: true,
                        },
                        spans: Vec::new(),
                    });
                }
                TagEnd::List(_) => {
                    self.in_list = false;
                    self.list_depth = self.list_depth.saturating_sub(1);
                }
                TagEnd::Item => self.in_block = false,
                TagEnd::Emphasis => self.italic = false,
                TagEnd::Strong => self.bold = false,
                TagEnd::Strikethrough => self.strikethrough = false,
                TagEnd::Link | TagEnd::Image => self.current_link = None,
                _ => {}
            },
            Event::Text(text) => {
                if self.in_code_block {
                    self.code_buf.push_str(&text);
                } else if self.in_block {
                    self.push_span(&text, self.current_style());
                }
            }
            Event::Code(code) => {
                if self.in_block {
                    let mut style = self.current_style();
                    style.code = true;
                    self.push_span(&code, style);
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                if self.in_block {
                    self.push_span(&html, self.current_style());
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if self.in_block {
                    self.push_span(" ", self.current_style());
                }
            }
            Event::Rule => {
                self.blocks.push(MarkdownBlock {
                    kind: BlockKind::Divider,
                    spans: Vec::new(),
                });
            }
            _ => {}
        }
    }

    fn finish(&mut self) {
        // No-op: blocks are emitted as the stream closes.
    }
}

fn level_as_u8(level: pulldown_cmark::HeadingLevel) -> u8 {
    match level {
        pulldown_cmark::HeadingLevel::H1 => 1,
        pulldown_cmark::HeadingLevel::H2 => 2,
        pulldown_cmark::HeadingLevel::H3 => 3,
        pulldown_cmark::HeadingLevel::H4 => 4,
        pulldown_cmark::HeadingLevel::H5 => 5,
        pulldown_cmark::HeadingLevel::H6 => 6,
    }
}

/// Pick a default text style for a block (used by the page layer to set font
/// size / weight).
pub fn block_text_style(block: &MarkdownBlock) -> TextStyle {
    match block.kind {
        BlockKind::Heading(1) => TextStyle {
            font_size: 18.0,
            line_height: 1.5,
            weight: Some(600),
            mono: false,
        },
        BlockKind::Heading(2) => TextStyle {
            font_size: 16.0,
            line_height: 1.5,
            weight: Some(600),
            mono: false,
        },
        BlockKind::Heading(_) => TextStyle {
            font_size: 15.0,
            line_height: 1.5,
            weight: Some(500),
            mono: false,
        },
        BlockKind::CodeBlock { .. } => TextStyle {
            font_size: 13.0,
            line_height: 1.5,
            weight: None,
            mono: true,
        },
        _ => TextStyle {
            font_size: 14.0,
            line_height: 1.5,
            weight: None,
            mono: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paragraph_and_inline_style() {
        let doc = MarkdownDoc::parse("A **bold** and *italic* and `code` text.");
        assert_eq!(doc.blocks.len(), 1);
        let block = &doc.blocks[0];
        let bold = block.spans.iter().find(|s| s.style.bold);
        assert!(bold.is_some());
        let italic = block.spans.iter().find(|s| s.style.italic);
        assert!(italic.is_some());
        let code = block.spans.iter().find(|s| s.style.code);
        assert!(code.is_some());
    }

    #[test]
    fn parses_headings_lists_and_quote() {
        let src = "# Title\n\nSecond paragraph.\n\n- one\n- two\n\n> quoted\n\n```rust\nfn main() {}\n```\n";
        let doc = MarkdownDoc::parse(src);
        let kinds: Vec<&str> = doc
            .blocks
            .iter()
            .map(|b| match b.kind {
                BlockKind::Heading(_) => "heading",
                BlockKind::Paragraph => "paragraph",
                BlockKind::ListItem { .. } => "item",
                BlockKind::BlockQuote => "quote",
                BlockKind::CodeBlock { .. } => "code",
                BlockKind::Divider => "divider",
            })
            .collect();
        assert_eq!(
            kinds,
            vec!["heading", "paragraph", "item", "item", "quote", "code"]
        );
        let code = doc.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::CodeBlock { language, code, .. } => Some((language.as_str(), code.as_str())),
            _ => None,
        });
        assert_eq!(code, Some(("rust", "fn main() {}")));
    }

    #[test]
    fn ordered_list_keeps_ordinal() {
        let doc = MarkdownDoc::parse("1. first\n2. second\n3. third");
        let items: Vec<u32> = doc
            .blocks
            .iter()
            .filter_map(|b| match b.kind {
                BlockKind::ListItem {
                    ordinal, ordered, ..
                } if ordered => Some(ordinal),
                _ => None,
            })
            .collect();
        assert_eq!(items, vec![1, 2, 3]);
    }

    #[test]
    fn rule_becomes_divider() {
        let doc = MarkdownDoc::parse("a\n\n---\n\nb");
        assert!(doc.blocks.iter().any(|b| b.kind == BlockKind::Divider));
    }
}
