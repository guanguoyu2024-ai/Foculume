mod state;
mod undo;
mod word;
use super::theme;
use gpui::{prelude::*, *};
pub(super) use state::InputState;
use std::{
    ops::Range,
    time::{Duration, Instant},
};
use word::byte_index;

const INPUT_BOX_HEIGHT: Pixels = px(30.);
#[derive(Clone, Copy)]
struct FixedLineMetrics {
    ascent: Pixels,
    descent: Pixels,
}
impl FixedLineMetrics {
    fn baseline(self) -> Pixels {
        (INPUT_BOX_HEIGHT - self.ascent - self.descent) / 2. + self.ascent
    }
    fn origin(self, ascent: Pixels) -> Pixels {
        self.baseline() - ascent
    }
}
#[derive(Default)]
struct FrameGate {
    pending: bool,
    dirty: bool,
}
impl FrameGate {
    fn request(&mut self, held: bool) -> bool {
        self.dirty |= held || self.pending;
        !std::mem::replace(&mut self.pending, true)
    }
    fn finish(&mut self) -> bool {
        self.pending = false;
        std::mem::take(&mut self.dirty)
    }
}
const BLINK: Duration = Duration::from_millis(530);
fn blink_due(elapsed: Duration) -> bool {
    elapsed >= BLINK
}
fn sync_blink<T>(timer: &mut Option<T>, active: bool, spawn: impl FnOnce() -> T) {
    if active {
        timer.get_or_insert_with(spawn);
    } else {
        *timer = None;
    }
}
pub(super) enum InputEvent {
    Changed,
    #[cfg(target_os = "linux")]
    Copy(String),
}
impl EventEmitter<InputEvent> for TextInput {}
pub(super) struct TextInput {
    pub state: InputState,
    focus: FocusHandle,
    layout: Option<(ShapedLine, Bounds<Pixels>, LayoutKey)>,
    metrics: Option<(Font, Pixels, FixedLineMetrics)>,
    dragging: bool,
    frame: FrameGate,
    held: bool,
    caret_visible: bool,
    last_activity: Instant,
    blink: Option<Task<()>>,
}
impl TextInput {
    pub fn new(focus: FocusHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.on_blur(&focus, window, |s, _, cx| s.activate(false, cx))
            .detach();
        cx.on_focus(&focus, window, |s, w, cx| {
            s.activate(w.is_window_active(), cx)
        })
        .detach();
        let mut s = Self {
            state: InputState::default(),
            focus,
            layout: None,
            metrics: None,
            dragging: false,
            frame: FrameGate::default(),
            held: false,
            caret_visible: true,
            last_activity: Instant::now(),
            blink: None,
        };
        s.activate(window.is_window_active() && s.focus.is_focused(window), cx);
        s
    }
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.activate(false, cx);
        self.state = InputState::default();
        self.layout = None;
        self.dragging = false;
    }
    pub fn activate(&mut self, active: bool, cx: &mut Context<Self>) {
        if active {
            self.activity()
        } else {
            self.held = false;
            self.caret_visible = false;
        }
        cx.notify();
        sync_blink(&mut self.blink, active, || {
            cx.spawn(async move |entity, cx| {
                loop {
                    cx.background_executor().timer(BLINK).await;
                    if entity
                        .update(cx, |s, cx| {
                            if blink_due(s.last_activity.elapsed()) {
                                s.caret_visible = !s.caret_visible;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
    }
    fn activity(&mut self) {
        self.caret_visible = true;
        self.last_activity = Instant::now();
    }
    fn redraw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activity();
        // Action 不携带 is_held，按键释放前的重复事件只更新状态，避免连续触发同步 draw。
        if self.frame.request(self.held) {
            if !self.held {
                cx.notify()
            }
            cx.on_next_frame(window, |s, _, cx| {
                if s.frame.finish() {
                    cx.notify()
                }
            });
        }
    }
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.layout = None;
        if self.state.marked.is_none() {
            cx.emit(InputEvent::Changed)
        }
        self.redraw(window, cx);
    }
    fn edit(
        &mut self,
        op: impl FnOnce(&mut InputState),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.marked.is_some() {
            return;
        }
        let before = self.state.text.clone();
        op(&mut self.state);
        if before == self.state.text {
            self.redraw(window, cx)
        } else {
            self.changed(window, cx)
        }
        self.held = true;
    }
    fn clipboard(&mut self, cut: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = (if cut {
            self.state.cut_text()
        } else {
            self.state.copy_text()
        }) else {
            return;
        };
        #[cfg(target_os = "linux")]
        cx.emit(InputEvent::Copy(text));
        #[cfg(not(target_os = "linux"))]
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut {
            self.changed(w, cx)
        }
    }
}
const MAC: bool = cfg!(target_os = "macos");
actions!(
    foculume_input,
    [
        Copy,
        Cut,
        Paste,
        SelectAll,
        Undo,
        Redo,
        RedoShift,
        MoveLeft,
        MoveRight,
        MoveHome,
        MoveEnd,
        SelectLeft,
        SelectRight,
        SelectHome,
        SelectEnd,
        MoveWordLeft,
        MoveWordRight,
        SelectWordLeft,
        SelectWordRight,
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToLineStart,
        DeleteToLineEnd
    ]
);
pub(super) fn bind_keys(cx: &mut App) {
    let context = Some("FoculumeInput");
    cx.bind_keys([
        KeyBinding::new("secondary-c", Copy, context),
        KeyBinding::new("secondary-x", Cut, context),
        KeyBinding::new("secondary-v", Paste, context),
        KeyBinding::new("secondary-a", SelectAll, context),
        KeyBinding::new("secondary-z", Undo, context),
        KeyBinding::new("secondary-y", Redo, context),
        KeyBinding::new("secondary-shift-z", RedoShift, context),
        KeyBinding::new("left", MoveLeft, context),
        KeyBinding::new("right", MoveRight, context),
        KeyBinding::new("home", MoveHome, context),
        KeyBinding::new("end", MoveEnd, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new(
            if MAC { "alt-left" } else { "ctrl-left" },
            MoveWordLeft,
            context,
        ),
        KeyBinding::new(
            if MAC { "alt-right" } else { "ctrl-right" },
            MoveWordRight,
            context,
        ),
        KeyBinding::new(
            if MAC {
                "alt-shift-left"
            } else {
                "ctrl-shift-left"
            },
            SelectWordLeft,
            context,
        ),
        KeyBinding::new(
            if MAC {
                "alt-shift-right"
            } else {
                "ctrl-shift-right"
            },
            SelectWordRight,
            context,
        ),
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new(
            if MAC {
                "alt-backspace"
            } else {
                "ctrl-backspace"
            },
            DeleteWordLeft,
            context,
        ),
        KeyBinding::new(
            if MAC { "alt-delete" } else { "ctrl-delete" },
            DeleteWordRight,
            context,
        ),
        KeyBinding::new(
            if MAC {
                "cmd-backspace"
            } else {
                "ctrl-shift-backspace"
            },
            DeleteToLineStart,
            context,
        ),
        KeyBinding::new(
            if MAC {
                "cmd-delete"
            } else {
                "ctrl-shift-delete"
            },
            DeleteToLineEnd,
            context,
        ),
    ]);
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-left", MoveHome, context),
            KeyBinding::new("cmd-right", MoveEnd, context),
            KeyBinding::new("ctrl-e", MoveEnd, context),
            KeyBinding::new("ctrl-k", DeleteToLineEnd, context),
            KeyBinding::new("cmd-shift-left", SelectHome, context),
            KeyBinding::new("cmd-shift-right", SelectEnd, context),
        ]);
    }
}
impl TextInput {
    fn controls(&self, cx: &Context<Self>) -> Div {
        div()
            .key_context("FoculumeInput")
            .track_focus(&self.focus)
            .on_key_up(cx.listener(|s, _, _, _| s.held = false))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, _, _| s.held = e.is_held))
            .on_action(cx.listener(|s, _: &Copy, w, cx| s.clipboard(false, w, cx)))
            .on_action(cx.listener(|s, _: &Cut, w, cx| s.clipboard(true, w, cx)))
            .on_action(cx.listener(|s, _: &Paste, w, cx| {
                if s.state.marked.is_none()
                    && let Some(t) = cx.read_from_clipboard().and_then(|i| i.text())
                {
                    s.edit(|state| state.paste_sanitized(&t), w, cx)
                }
            }))
            .on_action(cx.listener(|s, _: &SelectAll, w, cx| s.edit(InputState::select_all, w, cx)))
            .on_action(cx.listener(|s, _: &Undo, w, cx| s.edit(InputState::undo, w, cx)))
            .on_action(cx.listener(|s, _: &Redo, w, cx| s.edit(InputState::redo, w, cx)))
            .on_action(cx.listener(|s, _: &RedoShift, w, cx| s.edit(InputState::redo, w, cx)))
            .on_action(
                cx.listener(|s, _: &MoveLeft, w, cx| s.edit(|s| s.move_char(false, false), w, cx)),
            )
            .on_action(
                cx.listener(|s, _: &MoveRight, w, cx| s.edit(|s| s.move_char(true, false), w, cx)),
            )
            .on_action(cx.listener(|s, _: &MoveHome, w, cx| {
                s.edit(|s| s.move_line_edge(false, false), w, cx)
            }))
            .on_action(
                cx.listener(|s, _: &MoveEnd, w, cx| {
                    s.edit(|s| s.move_line_edge(true, false), w, cx)
                }),
            )
            .on_action(
                cx.listener(|s, _: &SelectLeft, w, cx| s.edit(|s| s.move_char(false, true), w, cx)),
            )
            .on_action(
                cx.listener(|s, _: &SelectRight, w, cx| s.edit(|s| s.move_char(true, true), w, cx)),
            )
            .on_action(cx.listener(|s, _: &SelectHome, w, cx| {
                s.edit(|s| s.move_line_edge(false, true), w, cx)
            }))
            .on_action(cx.listener(|s, _: &SelectEnd, w, cx| {
                s.edit(|s| s.move_line_edge(true, true), w, cx)
            }))
            .on_action(cx.listener(|s, _: &MoveWordLeft, w, cx| {
                s.edit(|s| s.move_word(false, false), w, cx)
            }))
            .on_action(cx.listener(|s, _: &MoveWordRight, w, cx| {
                s.edit(|s| s.move_word(true, false), w, cx)
            }))
            .on_action(cx.listener(|s, _: &SelectWordLeft, w, cx| {
                s.edit(|s| s.move_word(false, true), w, cx)
            }))
            .on_action(cx.listener(|s, _: &SelectWordRight, w, cx| {
                s.edit(|s| s.move_word(true, true), w, cx)
            }))
            .on_action(
                cx.listener(|s, _: &Backspace, w, cx| s.edit(|s| s.delete_char(false), w, cx)),
            )
            .on_action(cx.listener(|s, _: &Delete, w, cx| s.edit(|s| s.delete_char(true), w, cx)))
            .on_action(
                cx.listener(|s, _: &DeleteWordLeft, w, cx| s.edit(|s| s.delete_word(false), w, cx)),
            )
            .on_action(
                cx.listener(|s, _: &DeleteWordRight, w, cx| s.edit(|s| s.delete_word(true), w, cx)),
            )
            .on_action(cx.listener(|s, _: &DeleteToLineStart, w, cx| {
                s.edit(|s| s.delete_to_line_edge(false), w, cx)
            }))
            .on_action(cx.listener(|s, _: &DeleteToLineEnd, w, cx| {
                s.edit(|s| s.delete_to_line_edge(true), w, cx)
            }))
    }
}
struct LayoutKey {
    font: Font,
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

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let panel = cx.entity();
        let text = self.state.text.clone();
        let selected = self.state.selection.clone();
        let head = self.state.head();
        let marked = self.state.marked.clone();
        let visible = self.caret_visible;
        self.controls(cx)
            .w_full()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, event: &MouseDownEvent, window, cx| {
                    window.focus(&p.focus);
                    if p.state.marked.is_some() {
                        return;
                    }
                    p.dragging = event.click_count == 1;
                    if let Some(pos) = p.character_index_for_point(event.position, window, cx) {
                        let pos = if event.click_count == 2
                            && let Some((line, bounds, _)) = &p.layout
                        {
                            word::units(
                                &p.state.text,
                                line.index_for_x(event.position.x - bounds.left())
                                    .unwrap_or(p.state.text.len()),
                            )
                        } else {
                            pos
                        };
                        p.state.click(pos, event.click_count, event.modifiers.shift);
                    }
                    p.redraw(window, cx);
                }),
            )
            .on_mouse_move(cx.listener(|p, event: &MouseMoveEvent, window, cx| {
                if p.dragging
                    && let Some(pos) = p.character_index_for_point(event.position, window, cx)
                {
                    p.state.move_to(pos, true);
                    p.redraw(window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|p, _, _, _| p.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|p, _, _, _| p.dragging = false),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |mut bounds, _, window, cx| {
                        let style = window.text_style();
                        let font_size = style.font_size.to_pixels(window.rem_size());
                        let width = bounds.size.width;
                        let font = style.font();
                        let fixed = if let Some((_, _, fixed)) = panel
                            .read(cx)
                            .metrics
                            .as_ref()
                            .filter(|(f, size, _)| *f == font && *size == font_size)
                        {
                            *fixed
                        } else {
                            let sample = "Ag中文";
                            let run = TextRun {
                                len: sample.len(),
                                font: font.clone(),
                                color: style.color,
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let reference = window.text_system().shape_line(
                                sample.into(),
                                font_size,
                                &[run],
                                None,
                            );
                            let fixed = FixedLineMetrics {
                                ascent: reference.ascent,
                                descent: reference.descent,
                            };
                            panel.update(cx, |p, _| {
                                p.metrics = Some((font.clone(), font_size, fixed))
                            });
                            fixed
                        };
                        let cached = panel.read(cx).layout.as_ref().filter(|(_, _, key)| {
                            key.font == font && key.matches(&text, &marked, font_size, width)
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
                        rect.size.height =
                            (fixed.ascent + fixed.descent).min(INPUT_BOX_HEIGHT - px(4.));
                        rect.origin.y += (INPUT_BOX_HEIGHT - rect.size.height) / 2.;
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
                                point(mark.left(), bounds.top() + fixed.baseline() + px(2.)),
                                mark.size.width,
                                &UnderlineStyle {
                                    thickness: px(1.),
                                    // 预编辑下划线与光标同用暖金色，和普通正文区分开。
                                    color: Some(theme::color(theme::INPUT_CARET).into()),
                                    wavy: false,
                                },
                            );
                        }
                        if let Err(e) = line.paint(
                            point(bounds.left(), bounds.top() + fixed.origin(line.ascent)),
                            line.ascent + line.descent,
                            window,
                            cx,
                        ) {
                            eprintln!("绘制输入文本失败：{e}");
                        }
                        if previous != Some(bounds) {
                            panel.update(cx, |panel, _| {
                                panel.layout = Some((
                                    line,
                                    bounds,
                                    LayoutKey {
                                        font,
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

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = &self.state.text;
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
            range: self.state.selection.clone(),
            reversed: self.state.reversed,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.state.marked.clone()
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.marked.is_some() {
            self.state.unmark();
            self.changed(window, cx);
        }
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.replace_ime(range, text, false, None);
        self.changed(window, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.replace_ime(range, text, true, selected);
        self.changed(window, cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, bounds, _) = self.layout.as_ref()?;
        Some(range_bounds(&self.state.text, range, *bounds, |n| {
            line.x_for_index(n)
        }))
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (line, bounds, _) = self.layout.as_ref()?;
        let index = line
            .closest_index_for_x(point.x - bounds.left())
            .min(self.state.text.len());
        Some(self.state.text.get(..index)?.encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::{InputState, range_bounds};
    #[test]
    fn directional_selection_and_forward_delete() {
        let mut s = InputState::default();
        s.replace_ime(None, "中😀A", false, None);
        s.move_char(false, false);
        s.move_char(false, true);
        assert_eq!(s.selected(), "😀");
        assert!(s.reversed);
        s.move_char(true, true);
        assert!(s.selected().is_empty());
        s.move_line_edge(false, true);
        assert_eq!(s.selected(), "中😀");
        s.move_char(false, false);
        s.move_char(true, false);
        s.delete_char(true);
        assert_eq!(s.text, "中A");
        s.move_line_edge(true, true);
        assert_eq!(s.selected(), "A");
        s.move_to(0, true);
        assert_eq!(s.selected(), "中");
    }

    use gpui::{Bounds, point, px, size};
    #[test]
    fn composition_selection_is_relative_to_mark_and_tracks_commit() {
        let mut input = InputState::default();
        input.replace_ime(None, "😀尾", false, None);
        input.replace_ime(Some(2..2), "你😀好", true, Some(1..3));
        assert_eq!(input.marked, Some(2..6));
        assert_eq!(input.selection, 3..5);
        input.replace_ime(None, "你好", true, Some(1..1));
        assert_eq!(input.selection, 3..3);
        input.replace_ime(None, "中", false, None);
        assert_eq!(input.text, "😀中尾");
        assert_eq!(input.selection, 3..3);
        assert!(input.marked.is_none());
        input.delete_char(false);
        assert_eq!(input.text, "😀尾");
        input.delete_char(false);
        assert_eq!(input.text, "尾");
    }
    #[test]
    fn multiline_preedit_preserves_utf16_selection() {
        let mut input = InputState::default();
        input.replace_ime(None, "😀尾", false, None);
        input.replace_ime(Some(2..2), "\r甲\r\n😀\n乙\n", true, Some(4..6));
        assert_eq!(input.text, "😀 甲  😀 乙 尾");
        assert_eq!(input.marked, Some(2..11));
        assert_eq!(input.selection, 6..8);
    }

    #[test]
    fn multiline_commit_replaces_mark_and_preserves_caret() {
        let mut input = InputState::default();
        input.replace_ime(None, "前尾", false, None);
        input.replace_ime(Some(1..1), "拼音", true, None);
        input.replace_ime(None, "\n甲\r乙\n丙\r\n😀\r", false, None);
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
    let mut input = InputState::default();
    input.replace_ime(None, "A中😀", false, None);
    input.select_all();
    assert_eq!(input.selected(), "A中😀");
    input.replace_ime(None, "pin", true, None);
    assert!(!input.changed("A中😀"));
    input.replace_ime(None, "拼😀", false, None);
    assert!(input.changed("A中😀"));
    assert!(!input.changed("拼😀"));
    input.delete_char(false);
    assert_eq!(input.text, "拼");
    input.select_all();
    input.delete_char(false);
    assert!(input.text.is_empty());
}

#[::core::prelude::v1::test]
fn layout_reuses_only_matching_text_mark_and_metrics() {
    let key = LayoutKey {
        font: font("test"),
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

#[cfg(test)]
mod regressions {
    use super::{FixedLineMetrics, FrameGate, blink_due, state::InputState, word::*};
    use gpui::px;
    #[test]
    fn fixed_baseline_for_latin_cjk_emoji_placeholder() {
        let fixed = FixedLineMetrics {
            ascent: px(18.),
            descent: px(6.),
        };
        for a in [15., 18., 22., 17.] {
            assert_eq!(fixed.origin(px(a)) + px(a), px(21.));
        }
    }
    #[test]
    fn single_timer_stops_on_blur() {
        let mut timer = None;
        let mut starts = 0;
        for active in [true, true, true, false, false, true] {
            super::sync_blink(&mut timer, active, || {
                starts += 1;
                starts
            });
            assert_eq!(timer.is_some(), active);
        }
        assert_eq!(starts, 2);
    }
    #[test]
    fn held_deletions_merge_without_dropping_characters() {
        let mut s = InputState::default();
        s.paste_sanitized(&"😀".repeat(20));
        let mut f = FrameGate::default();
        for n in 0..20 {
            s.delete_char(false);
            assert_eq!(f.request(n != 0), n == 0);
        }
        assert!(s.text.is_empty());
        assert!(f.finish());
        s.undo();
        assert_eq!(s.head(), 40);
        s.move_line_edge(false, false);
        s.delete_to_line_edge(true);
        assert!(s.text.is_empty());
        s.undo();
        assert_eq!(s.head(), 0);
        s.rewrite("app test");
        s.undo();
        assert_eq!(s.head(), 0);
    }
    #[test]
    fn burst_has_one_callback_and_idle_only_blink() {
        let mut f = FrameGate::default();
        assert!(f.request(false));
        for _ in 0..20 {
            assert!(!f.request(true));
        }
        assert!(f.finish());
        assert!(f.request(true));
        assert!(f.finish());
        assert!(!blink_due(std::time::Duration::from_millis(529)));
        assert!(blink_due(std::time::Duration::from_millis(530)));
    }
    #[test]
    fn mixed_words_and_surrogates() {
        let t = "foo_bar 中文😀 hi-world";
        assert_eq!(next_word_boundary(t, 0), 7);
        assert_eq!(prev_word_boundary(t, 14), 8);
        assert_eq!(word_range_at(t, 10), 8..14);
        assert_eq!(byte_index(t, 11), 14);
        assert_eq!(word_range_at(t, 14), 14..18);
        assert_eq!(word_range_at(t, 21), 21..22);
    }
    #[test]
    fn paste_cut_selection_and_clicks() {
        let mut s = InputState::default();
        s.paste_sanitized("a\r\n中文\t😀");
        assert_eq!(s.text, "a 中文 😀");
        assert_eq!(s.copy_text(), None);
        assert_eq!(s.cut_text(), None);
        s.click(3, 2, false);
        assert_eq!(s.cut_text().as_deref(), Some("中文"));
        s.undo();
        assert_eq!(s.selected(), "中文");
        s.click(0, 3, false);
        assert_eq!(s.selected(), s.text);
        s.paste_sanitized(&("a".repeat(4095) + "😀"));
        assert_eq!(s.text.len(), 4095);
    }
    #[test]
    fn history_and_direction() {
        let mut s = InputState::default();
        for c in ["a", "b", "中", "😀"] {
            s.replace_ime(None, c, false, None);
        }
        s.undo();
        assert_eq!(s.text, "");
        s.redo();
        assert_eq!(s.text, "ab中😀");
        s.move_word(false, true);
        assert_eq!(s.selected(), "😀");
        s.move_char(true, true);
        assert_eq!(s.selected(), "");
        s.delete_word(false);
        assert_eq!(s.text, "ab中");
        s.undo();
        assert_eq!(s.head(), 5);
        s.move_line_edge(false, true);
        s.paste_sanitized("ok");
        s.undo();
        assert!(s.reversed);
        assert_eq!(s.selected(), "ab中😀");
        s.paste_sanitized("new");
        s.redo();
        assert_eq!(s.text, "new");
    }
    #[test]
    fn preedit_is_one_protected_transaction() {
        let mut s = InputState::default();
        s.replace_ime(None, "pin", true, None);
        s.select_all();
        s.delete_char(false);
        s.paste_sanitized("x");
        s.undo();
        assert_eq!(s.marked, Some(0..3));
        assert_eq!(s.text, "pin");
        s.replace_ime(None, "拼", false, None);
        s.undo();
        assert!(s.text.is_empty());
    }
}
