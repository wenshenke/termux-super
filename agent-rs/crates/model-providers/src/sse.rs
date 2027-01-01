//! Minimal, dependency-free Server-Sent Events (SSE) byte-stream parser.
//!
//! Unlike a parser that decodes each TCP chunk in isolation, this parser keeps
//! an internal byte buffer across chunks, so:
//!
//! * a half line split across two chunks is reassembled before decoding;
//! * a multi-byte UTF-8 character split across two chunks is decoded by an
//!   incremental UTF-8 decoder that retains the trailing partial sequence in
//!   state — Chinese characters never turn into replacement characters;
//! * both `LF` and `CRLF` line endings are accepted;
//! * multiple `data:` lines belonging to the same event are merged with `\n`;
//! * a blank line dispatches the accumulated event;
//! * the sentinel `data: [DONE]` closes the stream;
//! * comment lines (`:` prefix) and unknown fields are ignored, so providers
//!   can add new SSE fields without breaking us.

use serde_json::Value;

/// One dispatched SSE event. The `event` field is kept for future use; the
/// three adapters distinguish event kinds from the JSON payload in `data`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// SSE `event:` field (empty when the provider did not send one).
    pub event: String,
    /// Merged `data:` payload.
    pub data: String,
}

impl SseEvent {
    /// Parse the payload as JSON, treating a parse failure as a provider
    /// protocol error.
    pub fn parse_json(&self) -> Result<Value, String> {
        serde_json::from_str::<Value>(&self.data).map_err(|e| format!("invalid SSE JSON: {e}"))
    }
}

/// Incremental UTF-8 decoder: retains the trailing incomplete byte sequence
/// between calls so a multi-byte character split across chunks decodes once,
/// never as a replacement character.
#[derive(Debug, Default)]
struct Utf8Tail {
    pending: Vec<u8>,
}

fn seq_len(first: u8) -> usize {
    match first {
        b if b < 0x80 => 1,
        b if b >> 5 == 0b110 => 2,
        b if b >> 4 == 0b1110 => 3,
        b if b >> 3 == 0b11110 => 4,
        // Continuation byte or invalid lead byte: treat as one invalid unit.
        _ => 1,
    }
}

impl Utf8Tail {
    /// Decode `input`, prepending whatever incomplete sequence was left over
    /// from the previous chunk.
    fn decode(&mut self, input: &[u8]) -> String {
        let mut combined = Vec::with_capacity(self.pending.len() + input.len());
        combined.extend_from_slice(&self.pending);
        combined.extend_from_slice(input);
        self.pending.clear();

        let mut out = String::new();
        let mut i = 0;
        while i < combined.len() {
            let first = combined[i];
            let len = seq_len(first);
            if len == 1 {
                if first < 0x80 {
                    out.push(first as char);
                } else {
                    out.push('\u{FFFD}');
                }
                i += 1;
                continue;
            }
            if i + len > combined.len() {
                // Incomplete sequence: carry it into the next call.
                self.pending.extend_from_slice(&combined[i..]);
                break;
            }
            match std::str::from_utf8(&combined[i..i + len]) {
                Ok(s) => {
                    out.push_str(s);
                    i += len;
                }
                Err(_) => {
                    out.push('\u{FFFD}');
                    i += 1;
                }
            }
        }
        out
    }
}

/// Streaming SSE parser. Feed arbitrary byte slices via [`push_bytes`](Self::push_bytes);
/// call [`finish`](Self::finish) once the response body ends.
#[derive(Debug, Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    data_lines: Vec<String>,
    decoder: Utf8Tail,
    /// Set once `[DONE]` has been seen.
    closed: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a chunk of bytes and return every events dispatched by it.
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let mut events = Vec::new();
        self.buffer.extend_from_slice(chunk);

        while let Some(idx) = self.buffer.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = self.buffer.drain(..=idx).collect();
            let line = self.decoder.decode(&line_bytes);
            let line = line.trim_end_matches(['\r', '\n']);

            if line.is_empty() {
                self.dispatch(&mut events);
                continue;
            }
            // Comment line: ignore.
            if line.starts_with(':') {
                continue;
            }

            let (field, value) = match line.split_once(':') {
                Some((f, v)) => (f, v.trim_start_matches(' ')),
                None => (line, ""),
            };
            if field == "data" {
                self.data_lines.push(value.to_string());
            }
            // All other fields (event:, id:, retry:, unknown) are ignored.
        }

        events
    }

    /// Flush a final unterminated line (provider may close the connection
    /// without a trailing blank line).
    pub fn finish(&mut self) -> Vec<SseEvent> {
        let mut events = Vec::new();
        if !self.buffer.is_empty() {
            let line = self.decoder.decode(&self.buffer);
            self.buffer.clear();
            let line = line.trim_end_matches(['\r', '\n']);
            if !line.is_empty() {
                let (field, value) = match line.split_once(':') {
                    Some((f, v)) => (f, v.trim_start_matches(' ')),
                    None => (line, ""),
                };
                if field == "data" {
                    self.data_lines.push(value.to_string());
                }
            }
        }
        self.dispatch(&mut events);
        events
    }

    /// Whether the sentinel `[DONE]` was received.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    fn dispatch(&mut self, events: &mut Vec<SseEvent>) {
        if self.data_lines.is_empty() {
            return;
        }
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        if data.trim() == "[DONE]" {
            self.closed = true;
            return;
        }
        events.push(SseEvent {
            event: String::new(),
            data,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic PRNG (xorshift) so chunk slicing is reproducible.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn size(&mut self) -> usize {
            1 + (self.next() % 7) as usize
        }
    }

    fn feed_in_chunks(parser: &mut SseParser, bytes: &[u8], seed: u64) -> Vec<SseEvent> {
        let mut events = Vec::new();
        let mut rng = Rng(seed);
        let mut i = 0;
        while i < bytes.len() {
            let take = rng.size().min(bytes.len() - i);
            events.extend(parser.push_bytes(&bytes[i..i + take]));
            i += take;
        }
        events.extend(parser.finish());
        events
    }

    #[test]
    fn merges_multiple_data_lines_and_dispatches_on_blank_line() {
        let body = "data: first\n\
                    data: second\n\
                    \n";
        let mut parser = SseParser::new();
        let events = feed_in_chunks(&mut parser, body.as_bytes(), 42);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "first\nsecond");
    }

    #[test]
    fn ignores_comments_and_unknown_fields() {
        let body = ": keepalive\n\
                    event: ping\n\
                    retry: 5000\n\
                    data: {\"ok\":1}\n\
                    \n";
        let mut parser = SseParser::new();
        let events = feed_in_chunks(&mut parser, body.as_bytes(), 7);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "{\"ok\":1}");
    }

    #[test]
    fn recognizes_done_sentinel() {
        let body = "data: {\"a\":1}\n\n\
                    data: [DONE]\n\n";
        let mut parser = SseParser::new();
        let events = feed_in_chunks(&mut parser, body.as_bytes(), 99);
        assert_eq!(events.len(), 1);
        assert!(parser.is_closed());
    }

    #[test]
    fn handles_crlf_line_endings() {
        let body = "data: a\r\n\r\ndata: b\r\n\r\n";
        let mut parser = SseParser::new();
        let events = feed_in_chunks(&mut parser, body.as_bytes(), 5);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].data, "a");
        assert_eq!(events[1].data, "b");
    }

    #[test]
    fn multibyte_chinese_characters_survive_chunk_boundaries() {
        let text = "你好，世界，这是一个跨分片的中文字符串，包含 emoji 🚀 与标点。";
        let body = format!("data: {text}\n\n");
        let mut parser = SseParser::new();
        let events = feed_in_chunks(&mut parser, body.as_bytes(), 20270101);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, text);
    }

    #[test]
    fn finish_flushes_unterminated_last_line() {
        let body = "data: orphan\n";
        let mut parser = SseParser::new();
        let events = feed_in_chunks(&mut parser, body.as_bytes(), 11);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "orphan");
    }
}
