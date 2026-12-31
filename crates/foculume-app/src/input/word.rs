use std::ops::Range;
#[derive(PartialEq)]
enum Class {
    Whitespace,
    AsciiWord,
    Cjk,
    Punctuation,
}
fn class(c: char) -> Class {
    match c {
        c if c.is_whitespace() => Class::Whitespace,
        c if c.is_ascii_alphanumeric() || c == '_' => Class::AsciiWord,
        '\u{3400}'..='\u{9fff}'
        | '\u{3040}'..='\u{30ff}'
        | '\u{ac00}'..='\u{d7af}'
        | '\u{20000}'..='\u{323af}' => Class::Cjk,
        _ => Class::Punctuation,
    }
}
pub fn word_range_at(t: &str, i: usize) -> Range<usize> {
    let i = t.floor_char_boundary(i);
    let Some(ch) = t[i..].chars().next() else {
        return i..i;
    };
    let kind = class(ch);
    let left = t[..i]
        .char_indices()
        .rev()
        .take_while(|(_, c)| class(*c) == kind)
        .last()
        .map_or(i, |(i, _)| i);
    let right = t[i..].find(|c| class(c) != kind).map_or(t.len(), |n| i + n);
    left..right
}
pub fn prev_word_boundary(t: &str, i: usize) -> usize {
    let prefix = t[..t.floor_char_boundary(i)].trim_end();
    prefix
        .char_indices()
        .next_back()
        .map_or(0, |(n, _)| word_range_at(t, n).start)
}
pub fn next_word_boundary(t: &str, i: usize) -> usize {
    let start = t.len() - t[t.floor_char_boundary(i)..].trim_start().len();
    word_range_at(t, start).end
}
pub fn units(t: &str, i: usize) -> usize {
    t[..t.floor_char_boundary(i)].encode_utf16().count()
}
// 输入法可能返回代理对中间的位置，向前收齐以免截断字符。
pub fn byte_index(t: &str, offset: usize) -> usize {
    let mut n = 0;
    for (i, c) in t.char_indices() {
        n += c.len_utf16();
        if n > offset {
            return i;
        }
    }
    t.len()
}
