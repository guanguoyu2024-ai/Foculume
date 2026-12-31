use super::{
    undo::{History, Kind, Snapshot},
    word::*,
};
use std::{ops::Range, time::Instant};
#[derive(Default)]
pub struct InputState {
    pub text: String,
    pub marked: Option<Range<usize>>,
    pub selection: Range<usize>,
    pub reversed: bool,
    history: History,
    composition: Option<Snapshot>,
}
impl InputState {
    pub fn changed(&self, last: &str) -> bool {
        self.marked.is_none() && self.text != last
    }
    pub fn head(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }
    pub fn move_to(&mut self, pos: usize, extend: bool) {
        if self.marked.is_some() {
            return;
        }
        self.history.split();
        let anchor = if !extend {
            pos
        } else if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
        self.selection = anchor.min(pos)..anchor.max(pos);
        self.reversed = pos < anchor;
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            selection: self.selection.clone(),
            reversed: self.reversed,
        }
    }
    fn restore(&mut self, s: Snapshot) {
        self.text = s.text;
        self.selection = s.selection;
        self.reversed = s.reversed;
    }
    pub fn undo(&mut self) {
        if self.marked.is_none()
            && let Some(s) = self.history.undo(self.snapshot())
        {
            self.restore(s)
        }
    }
    pub fn redo(&mut self) {
        if self.marked.is_none()
            && let Some(s) = self.history.redo(self.snapshot())
        {
            self.restore(s)
        }
    }
    fn char_target(&self, right: bool) -> usize {
        let pos = self.head();
        let i = byte_index(&self.text, pos);
        if right {
            pos + self.text[i..].chars().next().map_or(0, char::len_utf16)
        } else {
            pos - self.text[..i]
                .chars()
                .next_back()
                .map_or(0, char::len_utf16)
        }
    }
    fn word_target(&self, right: bool) -> usize {
        let i = byte_index(&self.text, self.head());
        units(
            &self.text,
            if right {
                next_word_boundary(&self.text, i)
            } else {
                prev_word_boundary(&self.text, i)
            },
        )
    }
    fn edge(&self, right: bool) -> usize {
        if right {
            self.text.encode_utf16().count()
        } else {
            0
        }
    }
    pub fn move_char(&mut self, right: bool, extend: bool) {
        let target = if extend || self.selection.is_empty() {
            self.char_target(right)
        } else if right {
            self.selection.end
        } else {
            self.selection.start
        };
        self.move_to(target, extend)
    }
    pub fn move_word(&mut self, right: bool, extend: bool) {
        self.move_to(self.word_target(right), extend)
    }
    pub fn move_line_edge(&mut self, right: bool, extend: bool) {
        self.move_to(self.edge(right), extend)
    }
    pub fn delete_char(&mut self, right: bool) {
        self.delete(self.char_target(right), Kind::Delete(right))
    }
    pub fn delete_word(&mut self, right: bool) {
        self.delete(self.word_target(right), Kind::Atomic)
    }
    pub fn delete_to_line_edge(&mut self, right: bool) {
        self.delete(self.edge(right), Kind::Atomic)
    }
    fn delete(&mut self, target: usize, kind: Kind) {
        let pos = self.head();
        if self.selection.is_empty() {
            self.edit(pos.min(target)..pos.max(target), "", kind)
        } else {
            self.edit(self.selection.clone(), "", Kind::Atomic)
        }
    }
    fn edit(&mut self, range: Range<usize>, value: &str, kind: Kind) {
        if self.marked.is_some() || range.is_empty() && value.is_empty() {
            return;
        }
        self.history.record(self.snapshot(), kind, Instant::now());
        self.replace(Some(range), value, false, None)
    }
    pub fn rewrite(&mut self, text: &str) {
        self.edit(0..self.edge(true), text, Kind::Atomic)
    }
    pub fn click(&mut self, pos: usize, count: usize, shift: bool) {
        match count {
            2 => self.select_word_at(pos),
            3.. => self.select_all(),
            _ => self.move_to(pos, shift),
        }
    }
    fn select_word_at(&mut self, pos: usize) {
        let i = byte_index(&self.text, pos).min(self.text.len().saturating_sub(1));
        let r = word_range_at(&self.text, i);
        self.move_to(units(&self.text, r.start), false);
        self.move_to(units(&self.text, r.end), true);
    }
    pub fn copy_text(&self) -> Option<String> {
        (self.marked.is_none() && !self.selection.is_empty()).then(|| self.selected().to_owned())
    }
    pub fn cut_text(&mut self) -> Option<String> {
        let text = self.copy_text()?;
        self.delete_char(false);
        Some(text)
    }
    pub fn paste_sanitized(&mut self, text: &str) {
        let mut clean = String::new();
        let mut space = false;
        for c in text.chars() {
            let separator = matches!(c, '\r' | '\n' | '\t');
            if separator && space {
                continue;
            }
            space = separator;
            let c = if separator { ' ' } else { c };
            if clean.len() + c.len_utf8() > 4096 {
                break;
            }
            clean.push(c);
        }
        if !clean.is_empty() {
            self.edit(self.selection.clone(), &clean, Kind::Atomic)
        }
    }
    pub fn unmark(&mut self) {
        self.marked = None;
        if let Some(before) = self.composition.take()
            && before.text != self.text
        {
            self.history.record(before, Kind::Atomic, Instant::now())
        }
    }
    pub fn replace_ime(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        composing: bool,
        selected: Option<Range<usize>>,
    ) {
        // 预编辑期间仅保存首次快照，取消组合时保留已有的重做链。
        if composing || self.composition.is_some() {
            if self.composition.is_none() {
                self.composition = Some(self.snapshot())
            }
            self.replace(range, text, composing, selected);
            if self.marked.is_none() {
                self.unmark()
            }
        } else {
            let r = range.unwrap_or_else(|| self.selection.clone());
            let kind = if r.is_empty() && r == self.selection && text.chars().count() == 1 {
                Kind::Insert
            } else {
                Kind::Atomic
            };
            self.edit(r, text, kind)
        }
    }
    pub fn select_all(&mut self) {
        if self.marked.is_some() {
            return;
        }
        self.history.split();
        self.reversed = false;
        self.selection = 0..self.text.encode_utf16().count()
    }
    pub fn selected(&self) -> &str {
        &self.text[byte_index(&self.text, self.selection.start)
            ..byte_index(&self.text, self.selection.end)]
    }

    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        composing: bool,
        selected: Option<Range<usize>>,
    ) {
        let range = range
            .or(self.marked.take())
            .unwrap_or_else(|| self.selection.clone());
        let start = byte_index(&self.text, range.start);
        let end = byte_index(&self.text, range.end).max(start);
        let base = self.text[..start].encode_utf16().count();
        // GPUI 单行布局禁止换行，CRLF 也要保留两个 UTF-16 单元，避免移动输入法选区。
        let clean = text.replace(['\r', '\n'], " ");
        self.text.replace_range(start..end, &clean);
        let len = clean.encode_utf16().count();
        self.marked = (composing && len != 0).then_some(base..base + len);
        // 组合选区相对于本次预编辑文本，提交后插入点停在替换内容末尾。
        let relative = selected.unwrap_or(len..len);
        let absolute = |offset| base + clean[..byte_index(&clean, offset)].encode_utf16().count();
        self.selection = absolute(relative.start)..absolute(relative.end.max(relative.start));
        self.reversed = false;
    }
}
