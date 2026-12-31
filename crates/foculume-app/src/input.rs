use super::{Panel, theme};
use gpui::*;
use std::ops::Range;

struct LayoutKey {
    text: String,
    marked: Option<Range<usize>>,
    font_size: Pixels,
    width: Pixels,
}
impl LayoutKey {
    fn matches(
        &self,
        text: &str,
        marked: &Option<Range<usize>>,
        font_size: Pixels,
        width: Pixels,
    ) -> bool {
        self.text == text
            && &self.marked == marked
            && self.font_size == font_size
            && self.width == width
    }
}
#[derive(Default)]
pub(super) struct Input {
    pub text: String,
    pub marked: Option<Range<usize>>,
    selection: Range<usize>,
    reversed: bool,
    dragging: bool,
    layout: Option<(ShapedLine, Bounds<Pixels>, LayoutKey)>,
}

// 输入法以 UTF-16 计数，GPUI 字形定位使用 UTF-8 字节偏移。越界或落在代理对中间时收回到完整字符边界。
fn byte_index(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > offset {
            return byte;
        }
    }
    text.len()
}
fn range_bounds(
    text: &str,
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    x: impl Fn(usize) -> Pixels,
) -> Bounds<Pixels> {
    let left = bounds.left() + x(byte_index(text, range.start));
    let right = bounds.left() + x(byte_index(text, range.end));
    Bounds::from_corners(
        point(left.min(right), bounds.top()),
        point(left.max(right), bounds.bottom()),
    )
}

impl Input {
    pub fn changed(&self, last: &str) -> bool {
        self.marked.is_none() && self.text != last
    }
    fn head(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }
    fn move_to(&mut self, pos: usize, extend: bool) {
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
    pub fn navigate(&mut self, key: &str, extend: bool) {
        let pos = self.head();
        let byte = byte_index(&self.text, pos);
        let next = match key {
            "home" => 0,
            "end" => self.text.encode_utf16().count(),
            "left" if !extend && !self.selection.is_empty() => self.selection.start,
            "right" if !extend && !self.selection.is_empty() => self.selection.end,
            "left" => {
                pos - self.text[..byte]
                    .chars()
                    .next_back()
                    .map_or(0, char::len_utf16)
            }
            "right" => pos + self.text[byte..].chars().next().map_or(0, char::len_utf16),
            _ => return,
        };
        self.move_to(next, extend);
    }
    pub fn delete_forward(&mut self) {
        if self.selection.is_empty() {
            self.navigate("right", true);
        }
        self.replace(None, "", false, None);
    }
    pub fn select_all(&mut self) {
        self.reversed = false;
        self.selection = 0..self.text.encode_utf16().count()
    }
    pub fn selected(&self) -> &str {
        &self.text[byte_index(&self.text, self.selection.start)
            ..byte_index(&self.text, self.selection.end)]
    }

    pub fn replace(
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
        self.layout = None;
    }
    pub fn backspace(&mut self) {
        if self.selection.is_empty() {
            let pos = byte_index(&self.text, self.selection.start);
            if let Some(ch) = self.text[..pos].chars().next_back() {
                self.selection.start -= ch.len_utf16();
            }
        }
        self.replace(None, "", false, None);
    }
}

impl Panel {
    pub(super) fn input_element(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let focus = self.focus.clone();
        let panel = cx.entity();
        let text = self.input.text.clone();
        let selected = self.input.selection.clone();
        let head = self.input.head();
        let marked = self.input.marked.clone();
        let visible = self.caret_visible;
        div()
            .w_full()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, event: &MouseDownEvent, window, cx| {
                    window.focus(&p.focus);
                    if p.input.marked.is_some() {
                        return;
                    }
                    p.input.dragging = event.click_count == 1;
                    if event.click_count >= 2 {
                        p.input.select_all();
                    } else if let Some(pos) =
                        p.character_index_for_point(event.position, window, cx)
                    {
                        p.input.move_to(pos, event.modifiers.shift);
                    }
                    p.reset_caret_blink(cx);
                }),
            )
            .on_mouse_move(cx.listener(|p, event: &MouseMoveEvent, window, cx| {
                if p.input.dragging
                    && let Some(pos) = p.character_index_for_point(event.position, window, cx)
                {
                    p.input.move_to(pos, true);
                    p.reset_caret_blink(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|p, _, _, _| p.input.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|p, _, _, _| p.input.dragging = false),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |mut bounds, _, window, cx| {
                        let style = window.text_style();
                        let font_size = style.font_size.to_pixels(window.rem_size());
                        let width = bounds.size.width;
                        let cached =
                            panel.read(cx).input.layout.as_ref().filter(|(_, _, key)| {
                                key.matches(&text, &marked, font_size, width)
                            });
                        let previous = cached.map(|(_, bounds, _)| *bounds);
                        let line = if let Some((line, _, _)) = cached {
                            line.clone()
                        } else {
                            let display: SharedString = if text.is_empty() {
                                "搜索应用与文件".into()
                            } else {
                                text.clone().into()
                            };
                            let run = TextRun {
                                len: display.len(),
                                font: style.font(),
                                color: if text.is_empty() {
                                    theme::color(theme::TEXT_MUTED).into()
                                } else {
                                    style.color
                                },
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            window
                                .text_system()
                                .shape_line(display, font_size, &[run], None)
                        };
                        // 渲染与输入法共享行原点，长查询横向移动时仍对齐候选窗。
                        let scroll = (line.x_for_index(byte_index(&text, head))
                            - bounds.size.width
                            + px(2.))
                        .max(px(0.));
                        bounds.origin.x -= scroll;
                        let mut rect =
                            range_bounds(&text, selected, bounds, |n| line.x_for_index(n));
                        if focus.is_focused(window) && (visible || rect.size.width > px(0.)) {
                            let color = if rect.size.width == px(0.) {
                                rect.size.width = px(2.);
                                theme::color(theme::INPUT_CARET)
                            } else {
                                theme::color_alpha(theme::INPUT_SELECTION_BG)
                            };
                            window.paint_quad(fill(rect, color).corner_radii(px(1.)));
                        }
                        if let Some(range) = marked.clone() {
                            let mark = range_bounds(&text, range, bounds, |n| line.x_for_index(n));
                            window.paint_underline(
                                point(mark.left(), mark.bottom() - px(2.)),
                                mark.size.width,
                                &UnderlineStyle {
                                    thickness: px(1.),
                                    // 预编辑下划线与光标同用暖金色，和普通正文区分开。
                                    color: Some(theme::color(theme::INPUT_CARET).into()),
                                    wavy: false,
                                },
                            );
                        }
                        if let Err(e) = line.paint(bounds.origin, bounds.size.height, window, cx) {
                            eprintln!("绘制输入文本失败：{e}");
                        }
                        if previous != Some(bounds) {
                            panel.update(cx, |panel, _| {
                                panel.input.layout = Some((
                                    line,
                                    bounds,
                                    LayoutKey {
                                        text,
                                        marked,
                                        font_size,
                                        width,
                                    },
                                ))
                            });
                        }
                        window.handle_input(&focus, ElementInputHandler::new(bounds, panel), cx);
                    },
                )
                .w_full()
                .h(px(30.)),
            )
    }
}

impl EntityInputHandler for Panel {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = &self.input.text;
        let start = byte_index(text, range.start);
        let end = byte_index(text, range.end);
        *actual = Some(text[..start].encode_utf16().count()..text[..end].encode_utf16().count());
        text.get(start..end).map(str::to_owned)
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.input.selection.clone(),
            reversed: self.input.reversed,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.input.marked.clone()
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.input.marked.take().is_some() {
            self.search(cx);
        }
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input.replace(range, text, false, None);
        self.search(cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input.replace(range, text, true, selected);
        self.search(cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, bounds, _) = self.input.layout.as_ref()?;
        Some(range_bounds(&self.input.text, range, *bounds, |n| {
            line.x_for_index(n)
        }))
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (line, bounds, _) = self.input.layout.as_ref()?;
        let index = line
            .closest_index_for_x(point.x - bounds.left())
            .min(self.input.text.len());
        Some(self.input.text.get(..index)?.encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::{Input, range_bounds};
    #[test]
    fn directional_selection_and_forward_delete() {
        let mut s = Input::default();
        s.replace(None, "中😀A", false, None);
        s.navigate("left", false);
        s.navigate("left", true);
        assert_eq!(s.selected(), "😀");
        assert!(s.reversed);
        s.navigate("right", true);
        assert!(s.selected().is_empty());
        s.navigate("home", true);
        assert_eq!(s.selected(), "中😀");
        s.navigate("left", false);
        s.navigate("right", false);
        s.delete_forward();
        assert_eq!(s.text, "中A");
        s.navigate("end", true);
        assert_eq!(s.selected(), "A");
        s.move_to(0, true);
        assert_eq!(s.selected(), "中");
    }

    use gpui::{Bounds, point, px, size};
    #[test]
    fn composition_selection_is_relative_to_mark_and_tracks_commit() {
        let mut input = Input::default();
        input.replace(None, "😀尾", false, None);
        input.replace(Some(2..2), "你😀好", true, Some(1..3));
        assert_eq!(input.marked, Some(2..6));
        assert_eq!(input.selection, 3..5);
        input.replace(None, "你好", true, Some(1..1));
        assert_eq!(input.selection, 3..3);
        input.replace(None, "中", false, None);
        assert_eq!(input.text, "😀中尾");
        assert_eq!(input.selection, 3..3);
        assert!(input.marked.is_none());
        input.backspace();
        assert_eq!(input.text, "😀尾");
        input.backspace();
        assert_eq!(input.text, "尾");
    }
    #[test]
    fn multiline_preedit_preserves_utf16_selection() {
        let mut input = Input::default();
        input.replace(None, "😀尾", false, None);
        input.replace(Some(2..2), "\r甲\r\n😀\n乙\n", true, Some(4..6));
        assert_eq!(input.text, "😀 甲  😀 乙 尾");
        assert_eq!(input.marked, Some(2..11));
        assert_eq!(input.selection, 6..8);
    }

    #[test]
    fn multiline_commit_replaces_mark_and_preserves_caret() {
        let mut input = Input::default();
        input.replace(None, "前尾", false, None);
        input.replace(Some(1..1), "拼音", true, None);
        input.replace(None, "\n甲\r乙\n丙\r\n😀\r", false, None);
        assert_eq!(input.text, "前 甲 乙 丙  😀 尾");
        assert_eq!(input.selection, 12..12);
        assert!(input.marked.is_none());
    }

    #[test]
    fn range_geometry_uses_utf8_glyph_offsets_and_canvas_origin() {
        let bounds = Bounds::new(point(px(15.), px(8.)), size(px(300.), px(24.)));
        let glyph = |i| match i {
            0 => px(0.),
            1 => px(7.),
            5 => px(28.),
            8 => px(48.),
            _ => panic!(),
        };
        let selected = range_bounds("a😀中", 1..3, bounds, glyph);
        assert_eq!(selected.origin, point(px(22.), px(8.)));
        assert_eq!(selected.size, size(px(21.), px(24.)));
        let caret = range_bounds("a😀中", 3..3, bounds, glyph);
        assert_eq!(caret.left(), px(43.));
        assert_eq!(caret.size.width, px(0.));
    }
}

#[::core::prelude::v1::test]
fn select_replace_compose_and_delete() {
    let mut input = Input::default();
    input.replace(None, "A中😀", false, None);
    input.select_all();
    assert_eq!(input.selected(), "A中😀");
    input.replace(None, "pin", true, None);
    assert!(!input.changed("A中😀"));
    input.replace(None, "拼😀", false, None);
    assert!(input.changed("A中😀"));
    assert!(!input.changed("拼😀"));
    input.backspace();
    assert_eq!(input.text, "拼");
    input.select_all();
    input.backspace();
    assert!(input.text.is_empty());
}

#[::core::prelude::v1::test]
fn layout_reuses_only_matching_text_mark_and_metrics() {
    let key = LayoutKey {
        text: "abc".into(),
        marked: None,
        font_size: px(20.),
        width: px(200.),
    };
    assert!(key.matches("abc", &None, px(20.), px(200.)));
    assert!(!key.matches("abd", &None, px(20.), px(200.)));
    assert!(!key.matches("abc", &Some(0..1), px(20.), px(200.)));
    assert!(!key.matches("abc", &None, px(21.), px(200.)));
    assert!(!key.matches("abc", &None, px(20.), px(201.)));
}
