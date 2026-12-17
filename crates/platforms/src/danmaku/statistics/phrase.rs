//! Fast linear normalization for short danmaku catchphrases.

use std::borrow::Cow;

/// Normalized catchphrase with a case-folded grouping key and preserved display form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NormalizedPhrase<'a> {
    pub key: Cow<'a, str>,
    pub display: Cow<'a, str>,
}

const MAX_EMOTE_INNER_CHARS: usize = 12;
const MAX_CJK_PHRASE_CHARS: usize = 16;
const MAX_NON_CJK_PHRASE_CHARS: usize = 32;

/// Whether `c` is a CJK ideograph or Japanese kana character.
fn is_cjk(c: char) -> bool {
    matches!(
        c,
        '\u{3040}'..='\u{30FF}'   // hiragana + katakana
        | '\u{3400}'..='\u{4DBF}' // CJK ext. A
        | '\u{4E00}'..='\u{9FFF}' // CJK unified ideographs
        | '\u{F900}'..='\u{FAFF}' // CJK compatibility ideographs
    )
}

/// Map fullwidth ASCII (`'！'..='～'`) to its ASCII counterpart.
fn map_fullwidth_ascii(c: char) -> char {
    let code = c as u32;
    if (0xFF01..=0xFF5E).contains(&code) {
        char::from_u32(code - 0xFEE0).unwrap_or(c)
    } else {
        c
    }
}

/// Decorative punctuation and whitespace trimmed from the outer edges of a phrase.
///
/// `?`, `[`, and `]` are intentionally excluded so question-mark reactions and
/// bracketed emotes stay intact.
fn is_decorative_punct(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '!' | '。'
                | '.'
                | '~'
                | '～'
                | '，'
                | ','
                | '、'
                | '·'
                | '；'
                | ';'
                | '：'
                | ':'
                | '…'
                | '—'
                | '-'
                | '_'
                | '`'
                | '\''
                | '"'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '('
                | ')'
                | '（'
                | '）'
                | '【'
                | '】'
                | '《'
                | '》'
        )
}

/// Try to parse a bracketed emote `[...]` starting at byte offset `start` in `input`.
///
/// Returns `(inner_slice, next_byte_offset)` when the inner span has `1..=12`
/// non-whitespace, non-bracket characters followed immediately by `']'`.
fn parse_emote_at(input: &str, start: usize) -> Option<(&str, usize)> {
    let rest = input.get(start + 1..)?;
    for (inner_chars, (rel_off, c)) in rest.char_indices().enumerate() {
        if c == ']' {
            if inner_chars >= 1 {
                let inner = &rest[..rel_off];
                let next_offset = start + 1 + rel_off + 1;
                return Some((inner, next_offset));
            }
            return None;
        }
        if c.is_whitespace() || c == '[' || inner_chars >= MAX_EMOTE_INNER_CHARS {
            return None;
        }
    }
    None
}

/// Whether `chars` contains at least one valid `[...]` emote span.
fn contains_valid_emote_chars(chars: &[char]) -> bool {
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            let mut j = i + 1;
            let mut inner_len = 0usize;
            while j < chars.len() {
                let c = chars[j];
                if c == ']' {
                    if inner_len >= 1 {
                        return true;
                    }
                    break;
                }
                if c.is_whitespace() || c == '[' || inner_len >= MAX_EMOTE_INNER_CHARS {
                    break;
                }
                inner_len += 1;
                j += 1;
            }
        }
        i += 1;
    }
    false
}

/// Zero-allocation fast path for already-clean ASCII messages (no `[emote]`,
/// outer decorative punctuation, whitespace runs, or >3 char runs).
///
/// Returns `None` when the input needs the general normalizing pass.
fn try_normalize_ascii_fast(trimmed: &str) -> Option<Option<NormalizedPhrase<'_>>> {
    let bytes = trimmed.as_bytes();
    if bytes.len() > MAX_NON_CJK_PHRASE_CHARS {
        return None;
    }

    if is_decorative_punct(bytes[0] as char) || is_decorative_punct(*bytes.last()? as char) {
        return None;
    }

    let mut prev = 0u8;
    let mut run_len = 0usize;
    let mut has_alnum = false;
    let mut has_qmark = false;
    let mut all_qmark = true;
    let mut has_upper = false;

    for &b in bytes {
        if b == b'[' {
            return None;
        }
        if b.is_ascii_whitespace() {
            if b != b' ' || prev == b' ' {
                return None;
            }
            all_qmark = false;
            prev = b;
            run_len = 1;
            continue;
        }
        if b == prev {
            run_len += 1;
            if run_len > 3 {
                return None;
            }
        } else {
            prev = b;
            run_len = 1;
        }
        if b == b'?' {
            has_qmark = true;
        } else {
            all_qmark = false;
            if b.is_ascii_alphanumeric() {
                has_alnum = true;
                if b.is_ascii_uppercase() {
                    has_upper = true;
                }
            }
        }
    }

    if all_qmark {
        return Some(Some(NormalizedPhrase {
            key: Cow::Borrowed("?"),
            display: Cow::Borrowed("?"),
        }));
    }

    let mut slice = trimmed;
    for unit_len in 2..=4 {
        if bytes.len() >= unit_len * 2 && bytes.len().is_multiple_of(unit_len) {
            let unit = &bytes[..unit_len];
            let first = unit[0];
            if unit.iter().any(|&b| b != first)
                && bytes.chunks_exact(unit_len).all(|chunk| chunk == unit)
            {
                slice = &trimmed[..unit_len];
                break;
            }
        }
    }

    if !has_alnum && !has_qmark {
        return Some(None);
    }

    let key = if has_upper {
        Cow::Owned(slice.to_ascii_lowercase())
    } else {
        Cow::Borrowed(slice)
    };
    Some(Some(NormalizedPhrase {
        key,
        display: Cow::Borrowed(slice),
    }))
}

/// Zero-allocation fast path for already-clean non-ASCII messages (no `[emote]`,
/// fullwidth ASCII, outer decorative punctuation, whitespace runs, or >3 char runs).
///
/// Returns `None` when the input needs the general normalizing pass.
fn try_normalize_unicode_fast(trimmed: &str) -> Option<Option<NormalizedPhrase<'_>>> {
    let mut stack = ['\0'; MAX_NON_CJK_PHRASE_CHARS];
    let mut len = 0usize;
    let mut prev = '\0';
    let mut run_len = 0usize;
    let mut has_content = false;
    let mut has_cjk = false;
    let mut all_qmark = true;
    let mut has_upper = false;

    for c in trimmed.chars() {
        let code = c as u32;
        if c == '[' || (0xFF01..=0xFF5E).contains(&code) {
            return None;
        }
        if len >= MAX_NON_CJK_PHRASE_CHARS {
            return None;
        }
        if c.is_whitespace() {
            if c != ' ' || prev == ' ' {
                return None;
            }
            all_qmark = false;
            prev = c;
            run_len = 1;
            stack[len] = c;
            len += 1;
            continue;
        }
        if len > 0 && c == prev {
            run_len += 1;
            if run_len > 3 {
                return None;
            }
        } else {
            prev = c;
            run_len = 1;
        }

        if c == '?' {
            has_content = true;
        } else {
            all_qmark = false;
            if is_cjk(c) {
                has_cjk = true;
                has_content = true;
            } else if c.is_alphanumeric() {
                has_content = true;
                if c.is_uppercase() {
                    has_upper = true;
                }
            }
        }
        stack[len] = c;
        len += 1;
    }

    if len == 0 || is_decorative_punct(stack[0]) || is_decorative_punct(stack[len - 1]) {
        return None;
    }

    if all_qmark {
        return Some(Some(NormalizedPhrase {
            key: Cow::Borrowed("?"),
            display: Cow::Borrowed("?"),
        }));
    }

    let chars = &stack[..len];
    let mut effective_len = len;
    for unit_len in 2..=4 {
        if chars.len() >= unit_len * 2 && chars.len().is_multiple_of(unit_len) {
            let unit = &chars[..unit_len];
            let first = unit[0];
            if unit.iter().any(|&c| c != first)
                && chars.chunks_exact(unit_len).all(|chunk| chunk == unit)
            {
                effective_len = unit_len;
                break;
            }
        }
    }

    if !has_content {
        return Some(None);
    }

    let max_len = if has_cjk {
        MAX_CJK_PHRASE_CHARS
    } else {
        MAX_NON_CJK_PHRASE_CHARS
    };
    if effective_len > max_len {
        return Some(None);
    }

    let slice = if effective_len == len {
        trimmed
    } else {
        let byte_end: usize = chars[..effective_len].iter().map(|c| c.len_utf8()).sum();
        &trimmed[..byte_end]
    };

    let key = if has_upper {
        Cow::Owned(slice.to_lowercase())
    } else {
        Cow::Borrowed(slice)
    };
    Some(Some(NormalizedPhrase {
        key,
        display: Cow::Borrowed(slice),
    }))
}

/// Normalize a chat message into a short catchphrase, or return `None` when
/// the message is a command, mention, pure decoration, or longer than the
/// catchphrase length budget.
pub(super) fn normalize_phrase(content: &str) -> Option<NormalizedPhrase<'_>> {
    let trimmed = content.trim();
    if trimmed.is_empty() || trimmed.starts_with(['@', '!', '/']) {
        return None;
    }

    if trimmed.is_ascii() {
        if let Some(result) = try_normalize_ascii_fast(trimmed) {
            return result;
        }
    } else if let Some(result) = try_normalize_unicode_fast(trimmed) {
        return result;
    }

    normalize_phrase_slow(trimmed)
}

fn normalize_phrase_slow(trimmed: &str) -> Option<NormalizedPhrase<'static>> {
    // Collapse consecutive identical `[emote]` tokens and map fullwidth ASCII.
    let mut mapped = String::with_capacity(trimmed.len());
    let mut last_emote_range: Option<(usize, usize)> = None;
    let mut idx = 0usize;
    while idx < trimmed.len() {
        let rest = &trimmed[idx..];
        if rest.starts_with('[')
            && let Some((raw_inner, next_idx)) = parse_emote_at(trimmed, idx)
        {
            let same_as_prev = last_emote_range.is_some_and(|(s, e)| {
                mapped[s..e]
                    .chars()
                    .eq(raw_inner.chars().map(map_fullwidth_ascii))
            });
            if !same_as_prev {
                mapped.push('[');
                let inner_start = mapped.len();
                for ec in raw_inner.chars() {
                    mapped.push(map_fullwidth_ascii(ec));
                }
                let inner_end = mapped.len();
                mapped.push(']');
                last_emote_range = Some((inner_start, inner_end));
            }
            idx = next_idx;
            continue;
        }

        let ch = rest.chars().next()?;
        mapped.push(map_fullwidth_ascii(ch));
        last_emote_range = None;
        idx += ch.len_utf8();
    }

    // Trim outer decorative punctuation and whitespace (preserving `?`, `[`, `]`).
    let stripped = mapped.trim_matches(is_decorative_punct);
    if stripped.is_empty() {
        return None;
    }

    // Collapse internal whitespace runs to `' '` and runs of >= 3 identical chars to 3.
    let mut chars = Vec::with_capacity(stripped.len().min(64));
    let mut prev: Option<char> = None;
    let mut run_len = 0usize;
    let mut in_ws = false;
    for c in stripped.chars() {
        if c.is_whitespace() {
            if !in_ws {
                chars.push(' ');
                in_ws = true;
                prev = Some(' ');
                run_len = 1;
            }
            continue;
        }
        in_ws = false;
        if prev == Some(c) {
            run_len += 1;
            if run_len <= 3 {
                chars.push(c);
            }
        } else {
            prev = Some(c);
            run_len = 1;
            chars.push(c);
        }
    }

    if chars.is_empty() {
        return None;
    }

    // Unify pure question-mark reactions (`?`, `??`, `？？？？`) to `"?"`.
    if chars.iter().all(|&c| c == '?') {
        return Some(NormalizedPhrase {
            key: Cow::Borrowed("?"),
            display: Cow::Borrowed("?"),
        });
    }

    // Collapse whole-string repetition of a 2..=4 char unit with >= 2 distinct chars.
    for unit_len in 2..=4 {
        if chars.len() >= unit_len * 2 && chars.len().is_multiple_of(unit_len) {
            let unit = &chars[..unit_len];
            let first = unit[0];
            if unit.iter().any(|&c| c != first)
                && chars.chunks_exact(unit_len).all(|chunk| chunk == unit)
            {
                chars.truncate(unit_len);
                break;
            }
        }
    }

    // Require at least one alphanumeric, CJK, `?`, or bracketed emote token.
    let has_content = chars
        .iter()
        .any(|&c| c.is_alphanumeric() || is_cjk(c) || c == '?')
        || contains_valid_emote_chars(&chars);
    if !has_content {
        return None;
    }

    let has_cjk = chars.iter().any(|&c| is_cjk(c));
    let max_len = if has_cjk {
        MAX_CJK_PHRASE_CHARS
    } else {
        MAX_NON_CJK_PHRASE_CHARS
    };
    if chars.len() > max_len {
        return None;
    }

    let display: String = chars.into_iter().collect();
    let key = if display.is_ascii() {
        display.to_ascii_lowercase()
    } else {
        display.to_lowercase()
    };

    Some(NormalizedPhrase {
        key: Cow::Owned(key),
        display: Cow::Owned(display),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(s: &str) -> Option<(String, String)> {
        let fast = normalize_phrase(s).map(|p| (p.key.into_owned(), p.display.into_owned()));
        let trimmed = s.trim();
        let slow = if trimmed.is_empty() || trimmed.starts_with(['@', '!', '/']) {
            None
        } else {
            normalize_phrase_slow(trimmed).map(|p| (p.key.into_owned(), p.display.into_owned()))
        };
        assert_eq!(fast, slow, "fast path diverged from slow path on {s:?}");
        fast
    }

    #[test]
    fn collapses_repeated_bracketed_emotes() {
        assert_eq!(
            norm("[流泪][流泪][流泪]"),
            Some(("[流泪]".into(), "[流泪]".into()))
        );
        assert_eq!(
            norm("老婆[捂脸][捂脸]"),
            Some(("老婆[捂脸]".into(), "老婆[捂脸]".into()))
        );
        assert_eq!(
            norm("[鼓掌][流泪][流泪]"),
            Some(("[鼓掌][流泪]".into(), "[鼓掌][流泪]".into()))
        );
        assert_eq!(norm("[❤][❤]"), Some(("[❤]".into(), "[❤]".into())));
    }

    #[test]
    fn maps_fullwidth_and_unifies_question_marks() {
        assert_eq!(norm("？？？？"), Some(("?".into(), "?".into())));
        assert_eq!(norm("?"), Some(("?".into(), "?".into())));
        assert_eq!(norm("？？？!!!"), Some(("?".into(), "?".into())));
        assert_eq!(norm("６６６６６６"), Some(("666".into(), "666".into())));
        assert_eq!(
            norm("什么？？？？"),
            Some(("什么???".into(), "什么???".into()))
        );
    }

    #[test]
    fn trims_decorative_punct_and_rejects_commands_mentions_and_noise() {
        assert_eq!(norm(""), None);
        assert_eq!(norm("   "), None);
        assert_eq!(norm("@主播 你好"), None);
        assert_eq!(norm("!uptime"), None);
        assert_eq!(norm("/ban user"), None);
        assert_eq!(norm("。。。...~~~"), None);
        assert_eq!(norm("😂😂😂"), None);
        assert_eq!(norm("[]"), None);
        assert_eq!(
            norm("...【加油】！！！"),
            Some(("加油".into(), "加油".into()))
        );
    }

    #[test]
    fn collapses_char_runs_and_whole_string_unit_repetitions() {
        assert_eq!(norm("666666"), Some(("666".into(), "666".into())));
        assert_eq!(norm("哈哈哈哈哈"), Some(("哈哈哈".into(), "哈哈哈".into())));
        assert_eq!(norm("wwwwww"), Some(("www".into(), "www".into())));
        assert_eq!(norm("老婆老婆"), Some(("老婆".into(), "老婆".into())));
        assert_eq!(norm("老婆老婆老婆"), Some(("老婆".into(), "老婆".into())));
        assert_eq!(norm("哈喽哈喽"), Some(("哈喽".into(), "哈喽".into())));
        assert_eq!(norm("233233"), Some(("233".into(), "233".into())));
    }

    #[test]
    fn preserves_single_char_messages_and_enforces_length_gates() {
        for ch in ["草", "寄", "绷", "好", "?"] {
            assert_eq!(norm(ch), Some((ch.into(), ch.into())), "{ch}");
        }

        // Exactly 16 CJK chars passes; 17 drops.
        let cjk16 = "一二三四五六七八九十甲乙丙丁戊己";
        assert_eq!(cjk16.chars().count(), 16);
        assert!(norm(cjk16).is_some());
        let cjk17 = "一二三四五六七八九十甲乙丙丁戊己庚";
        assert_eq!(cjk17.chars().count(), 17);
        assert_eq!(norm(cjk17), None);

        // Exactly 32 ASCII chars passes; 33 drops.
        let ascii32 = "abcdefghijklmnopqrstuvwxyz123456";
        assert_eq!(ascii32.len(), 32);
        assert!(norm(ascii32).is_some());
        let ascii33 = "abcdefghijklmnopqrstuvwxyz1234567";
        assert_eq!(ascii33.len(), 33);
        assert_eq!(norm(ascii33), None);
    }

    #[test]
    fn folds_key_and_preserves_display_casing_and_collapses_spaces() {
        assert_eq!(
            norm("  PogChamp   GG  "),
            Some(("pogchamp gg".into(), "PogChamp GG".into()))
        );
    }
}
