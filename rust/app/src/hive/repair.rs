//! `repairJsonStrings`: undo two narrow, unambiguous lexical faults inside JSON strings
//! (literal CR/LF, and a lone backslash that is not a JSON escape, e.g. a Windows path).
//! Valid escapes are left as written; `serde_json` stays the acceptance gate.

use super::types::{OutboxRepair, RepairResult};

fn is_simple_escape(c: char) -> bool {
    matches!(c, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't')
}

pub fn repair_json_strings(raw: &str) -> RepairResult {
    let chars: Vec<char> = raw.chars().collect();
    let mut text = String::with_capacity(raw.len() + 16);
    let mut in_string = false;
    let mut repairs: Vec<OutboxRepair> = Vec::new();
    let add = |r: OutboxRepair, repairs: &mut Vec<OutboxRepair>| {
        if !repairs.contains(&r) {
            repairs.push(r);
        }
    };

    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if !in_string {
            text.push(ch);
            if ch == '"' {
                in_string = true;
            }
            i += 1;
            continue;
        }
        if ch == '\\' {
            let next = chars.get(i + 1).copied();
            if let Some(n) = next.filter(|n| is_simple_escape(*n)) {
                text.push(ch);
                text.push(n);
                i += 2;
                continue;
            }
            let hex4 =
                chars.len() >= i + 6 && chars[i + 2..i + 6].iter().all(|c| c.is_ascii_hexdigit());
            if next == Some('u') && hex4 {
                text.push(ch);
                text.push('u');
                i += 2;
                continue;
            }
            // Not a JSON escape: the writer meant a literal backslash.
            text.push_str("\\\\");
            add(OutboxRepair::InvalidEscape, &mut repairs);
            i += 1;
            continue;
        }
        match ch {
            '"' => {
                text.push(ch);
                in_string = false;
            }
            '\n' => {
                text.push_str("\\n");
                add(OutboxRepair::LiteralLineBreak, &mut repairs);
            }
            '\r' => {
                text.push_str("\\r");
                add(OutboxRepair::LiteralLineBreak, &mut repairs);
            }
            _ => text.push(ch),
        }
        i += 1;
    }
    RepairResult {
        text,
        changed: !repairs.is_empty(),
        repairs,
    }
}
