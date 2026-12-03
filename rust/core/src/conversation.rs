//! Port of `src/main/conversation.ts`: incremental read of a Claude Code JSONL transcript.
//!
//! API publique :
//! - `ConversationChunk` { items, offset, reset, truncated }
//! - `read_conversation(file, offset) -> Option<ConversationChunk>` (`offset < 0`: first read)

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};

const INITIAL_TAIL_BYTES: i64 = 3 * 1024 * 1024;
const MAX_READ_BYTES: i64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationChunk {
    /// `RawConversationItem[]` from `shared/conversation`.
    pub items: Vec<Value>,
    pub offset: i64,
    pub reset: bool,
    pub truncated: bool,
}

fn chunk(items: Vec<Value>, offset: i64, reset: bool, truncated: bool) -> ConversationChunk {
    ConversationChunk {
        items,
        offset,
        reset,
        truncated,
    }
}

/// Incrementally read a transcript from `offset`. `None` when the file can't be read.
pub fn read_conversation(file: &str, offset: i64) -> Option<ConversationChunk> {
    let mut f = std::fs::File::open(file).ok()?;
    let size = f.metadata().ok()?.len() as i64;
    let mut start = offset;
    let mut reset = false;
    let mut truncated = false;
    if start < 0 || start > size {
        reset = true;
        start = (size - INITIAL_TAIL_BYTES).max(0);
        truncated = start > 0;
    }
    if start >= size {
        return Some(chunk(vec![], size, reset, truncated));
    }
    let len = (size - start).min(MAX_READ_BYTES);
    f.seek(SeekFrom::Start(start as u64)).ok()?;
    let mut buf = Vec::with_capacity(len as usize);
    f.take(len as u64).read_to_end(&mut buf).ok()?;
    let read = buf.len() as i64;
    // Work on bytes: `\n` never appears inside a UTF-8 sequence, so line positions
    // match the original's decoded-text arithmetic.
    let mut text: &[u8] = &buf;
    let mut consumed = read;
    if truncated {
        let Some(nl) = text.iter().position(|b| *b == b'\n') else {
            return Some(chunk(vec![], start, reset, truncated));
        };
        text = &text[nl + 1..];
    }
    let Some(last_nl) = text.iter().rposition(|b| *b == b'\n') else {
        // Original: `truncated ? start + (buf.indexOf(10) + 1) : start`.
        let off = if truncated {
            start
                + buf
                    .iter()
                    .position(|b| *b == 10)
                    .map_or(0, |i| i as i64 + 1)
        } else {
            start
        };
        return Some(chunk(vec![], off, reset, truncated));
    };
    // Original bug kept: `Buffer.byteLength` of the DECODED tail. A last line cut
    // mid-character decodes to U+FFFD (3 bytes) for 1-2 partial bytes, so the offset
    // can land 1-2 bytes before the line boundary.
    let tail = String::from_utf8_lossy(&text[last_nl + 1..]).len() as i64;
    consumed -= tail;
    let body = String::from_utf8_lossy(&text[..last_nl]).into_owned();
    // A throw in the parser is caught by the original: `null`, offset untouched.
    let items: Vec<_> = shared_core::port::parse_transcript_chunk(body)
        .ok()?
        .into_iter()
        .map(crate::js_value::strip_undefined)
        .collect();
    Some(chunk(items, start + consumed, reset, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_none() {
        assert_eq!(read_conversation("/nonexistent/x.jsonl", -1), None);
    }

    #[test]
    fn empty_and_torn_lines() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let ps = p.to_string_lossy().into_owned();
        std::fs::write(&p, "").unwrap();
        assert_eq!(
            read_conversation(&ps, -1),
            Some(chunk(vec![], 0, true, false))
        );
        std::fs::write(&p, "{\"torn\":").unwrap();
        assert_eq!(
            read_conversation(&ps, 0),
            Some(chunk(vec![], 0, false, false))
        );
        // offset past the end: reset
        assert_eq!(
            read_conversation(&ps, 999),
            Some(chunk(vec![], 0, true, false))
        );
    }

    #[test]
    fn reads_complete_lines_only() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let ps = p.to_string_lossy().into_owned();
        std::fs::write(&p, "{\"type\":\"user\"}\n{\"torn\"").unwrap();
        let c = read_conversation(&ps, 0).unwrap();
        assert_eq!(c.offset, 16);
    }

    // ── conversation-view.test.cjs ──
    #[test]
    fn reads_incrementally_and_holds_back_a_torn_line() {
        let user = |uuid: &str, content: &str| {
            serde_json::json!({ "type": "user", "uuid": uuid, "message": { "role": "user", "content": content } })
                .to_string()
        };
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let ps = p.to_string_lossy().into_owned();
        assert_eq!(read_conversation(&ps, -1), None);
        std::fs::write(&p, user("u1", "hello") + "\n").unwrap();
        let a = read_conversation(&ps, -1).unwrap();
        assert!(a.reset);
        assert!(!a.truncated);
        assert_eq!(a.items.len(), 1);
        let torn = user("u2", "world");
        let append = |s: &str| {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
            f.write_all(s.as_bytes()).unwrap();
        };
        append(&torn[..10]);
        let b = read_conversation(&ps, a.offset).unwrap();
        assert!(b.items.is_empty());
        assert_eq!(b.offset, a.offset);
        append(&(torn[10..].to_string() + "\n"));
        let c = read_conversation(&ps, b.offset).unwrap();
        assert_eq!(c.items.len(), 1);
        assert_eq!(c.items[0]["text"], "world");
        assert!(!c.reset);
        std::fs::write(&p, user("u3", "new") + "\n").unwrap();
        let d = read_conversation(&ps, c.offset).unwrap();
        assert!(d.reset);
        assert_eq!(d.items[0]["text"], "new");
    }

    #[test]
    fn torn_multibyte_tail_moves_offset_back() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let ps = p.to_string_lossy().into_owned();
        let mut bytes = b"{}\n".to_vec();
        bytes.extend_from_slice(&"é".as_bytes()[..1]);
        std::fs::write(&p, &bytes).unwrap();
        // 4 bytes read, tail = 1 partial byte decoded as U+FFFD (3 bytes): 4 - 3.
        assert_eq!(read_conversation(&ps, 0).unwrap().offset, 1);
    }
}
