#![cfg_attr(windows, windows_subsystem = "windows")]

mod clipboard;
mod input;
mod theme;
use foculume_core::{History, Usage, calculate, preview};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone)]
enum Action {
    Open(SearchItem),
    Copy(String),
}
#[derive(Clone)]
struct Row {
    label: &'static str,
    title: String,
    subtitle: String,
    ranges: Vec<std::ops::Range<usize>>,
    action: Action,
}
impl Row {
    fn copy(label: &'static str, title: String, value: String) -> Self {
        Self {
            label,
            title,
            subtitle: "Enter 复制".into(),
            ranges: vec![],
            action: Action::Copy(value),
        }
    }
}
mod opening;

use foculume_core::{Index, Kind, Launcher, SearchItem, SystemLauncher};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use gpui::{prelude::*, *};

use foculume_core::Mode;
use std::sync::atomic::{AtomicU64, Ordering};
mod tray;
fn clipboard_query(raw: &str, mode: Mode) -> bool {
    (raw == "cb" || raw.starts_with("cb ")) && parse(raw, mode).0 == Mode::All
}
fn calculation(mode: Mode, text: &str) -> Option<String> {
    if mode == Mode::All {
        calculate(text)
    } else {
        None
    }
}

fn parse(text: &str, mode: Mode) -> (Mode, &str) {
    for (prefix, category) in [
        ("app ", Mode::Apps),
        ("doc ", Mode::Documents),
        ("file ", Mode::Files),
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return (category, rest);
        }
    }
    if text == "cb" || text.starts_with("cb ") || text.starts_with('=') {
        (Mode::All, text)
    } else {
        (mode, text)
    }
}
#[derive(Debug, PartialEq, Eq)]
enum Enter {
    Quit,
    Wait,
    Open,
}
fn enter(text: &str, dirty: bool) -> Enter {
    if text == ":quit" {
        Enter::Quit
    } else if dirty {
        Enter::Wait
    } else {
        Enter::Open
    }
}
type Job = (u64, Box<dyn FnOnce() -> Vec<Row> + Send>);
struct Panel {
    focus: FocusHandle,
    input: input::Input,
    results: Vec<Row>,
    usage: Arc<Usage>,
    launches: mpsc::Sender<(std::path::PathBuf, u64)>,
    history: Arc<History>,
    writes: std::sync::mpsc::Sender<clipboard::Write>,
    selected: Option<usize>,
    manual_selection: bool,
    index: Option<Index>,
    jobs: async_channel::Sender<Job>,
    epoch: Arc<AtomicU64>,
    dirty: bool,
    last: String,
    mode: Mode,
    opening: opening::Opening,
    error: Option<String>,
    shortcut: bool,
    hidden: bool,
    caret_visible: bool,
    caret_epoch: u64,
    blink: Option<Task<()>>,
}

fn blink_active(hidden: bool, current: u64, epoch: u64) -> bool {
    !hidden && current == epoch
}
impl Panel {
    fn reset_caret_blink(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        self.caret_visible = true;
        self.caret_epoch = self.caret_epoch.wrapping_add(1);
        let epoch = self.caret_epoch;
        // 替换 Task 会取消上一轮等待，连续输入时只保留一个定时器。
        self.blink = Some(cx.spawn(async move |panel, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(530))
                    .await;
                if !panel
                    .update(cx, |p, cx| {
                        if !blink_active(p.hidden, p.caret_epoch, epoch) {
                            return false;
                        }
                        p.caret_visible = !p.caret_visible;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        }));
        cx.notify();
    }
    fn resume(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            self.hidden = false;
            self.refresh(cx);
        }
        self.reset_caret_blink(cx);
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.reset_caret_blink(cx);
        if !self.input.changed(&self.last) {
            return;
        }
        self.refresh(cx);
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.last.clone_from(&self.input.text);
        self.dirty = true;
        self.opening.invalidate();
        self.selected = Some(0);
        self.manual_selection = false;
        self.error = None;

        self.query(cx);
    }

    fn query(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        let index = self.index.clone();
        let (mode, text) = parse(&self.last, self.mode);
        let query = text.to_owned();
        let usage = self.usage.clone();
        let history = clipboard_query(&self.last, self.mode).then(|| self.history.clone());

        // 单消费者只保留一个待执行请求，运行中的扫描在下一批检查代次。
        let epoch = self.epoch.clone();
        let id = epoch.fetch_add(1, Ordering::Relaxed) + 1;
        let delay = history.is_none() && !query.trim().is_empty() && !query.starts_with('=');
        let job: Job = (
            id,
            Box::new(move || {
                if let Some(history) = history {
                    return history
                        .search(query.strip_prefix("cb").unwrap_or_default().trim_start())
                        .into_iter()
                        .map(|s| Row::copy("剪贴板", preview(s), s.into()))
                        .collect::<Vec<_>>();
                }
                let mut rows = Vec::new();
                if let Some(value) = calculation(mode, &query) {
                    rows.push(Row::copy("计算", format!("= {value}"), value));
                }
                if let Some(index) = index {
                    rows.extend(
                        index
                            .filtered(&query, 20, &usage, now(), mode, || {
                                epoch.load(Ordering::Relaxed) != id
                            })
                            .into_iter()
                            .map(|(item, ranges)| Row {
                                label: if item.kind == Kind::App {
                                    "应用"
                                } else {
                                    "文件"
                                },
                                title: item.title.clone(),
                                subtitle: item.subtitle.clone(),
                                ranges,
                                action: Action::Open(item),
                            }),
                    );
                }
                rows
            }),
        );
        if delay {
            let jobs = self.jobs.clone();
            let generation = self.epoch.clone();
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
                if generation.load(Ordering::Relaxed) == id {
                    let _ = jobs.force_send(job);
                }
            })
            .detach();
        } else {
            let _ = self.jobs.force_send(job);
        }
    }
    fn switch(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let text = parse(&self.input.text, self.mode).1.to_owned();
        self.input.select_all();
        self.input.replace(None, &text, false, None);
        self.mode = mode;
        self.refresh(cx);
    }
    fn hide(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        if !self.shortcut {
            window.minimize_window();
        } else {
            #[cfg(target_os = "macos")]
            _cx.hide();
            #[cfg(windows)]
            if !show_native(window, false) {
                window.minimize_window();
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            window.minimize_window();
        }
        self.hidden = true;
        self.blink = None;
        self.caret_epoch = self.caret_epoch.wrapping_add(1);
        self.epoch.fetch_add(1, Ordering::Relaxed);
        self.opening.invalidate();
        self.input = Default::default();
        self.last.clear();
        self.results.clear();
        self.mode = Mode::All;
        self.error = None;
        self.dirty = false;
    }
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.marked.is_some() {
            return;
        }
        if event.keystroke.key != "escape" {
            self.reset_caret_blink(cx);
        }
        let mods = event.keystroke.modifiers;
        let command = !mods.alt
            && !mods.shift
            && if cfg!(target_os = "macos") {
                mods.platform && !mods.control
            } else {
                mods.control && !mods.platform
            };
        match event.keystroke.key.as_str() {
            "a" if command => self.input.select_all(),
            "c" if command => {
                let value = self.input.selected();
                if !value.is_empty() {
                    let (tx, rx) = async_channel::bounded(1);
                    let _ = self.writes.send((value.to_owned(), tx));
                    cx.spawn(async move |panel, cx| {
                        if !matches!(rx.recv().await, Ok(Ok(()))) {
                            let _ = panel.update(cx, |p, cx| {
                                p.error = Some("复制失败".into());
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                }
            }
            key @ ("1" | "2" | "3" | "4") if command => self.switch(
                match key {
                    "1" => Mode::All,
                    "2" => Mode::Apps,
                    "3" => Mode::Documents,
                    _ => Mode::Files,
                },
                cx,
            ),
            "up" | "down" if self.dirty => return,
            key @ ("up" | "down") => {
                let next = if key == "up" {
                    self.selected.unwrap_or_default().saturating_sub(1)
                } else {
                    self.selected
                        .map_or(0, |i| i + 1)
                        .min(self.results.len().saturating_sub(1))
                };
                self.manual_selection |= self.selected != Some(next);
                self.selected = Some(next);
            }
            key @ ("left" | "right" | "home" | "end") => self.input.navigate(key, mods.shift),
            "delete" => {
                self.input.delete_forward();
                cx.stop_propagation();
                self.search(cx);
                return;
            }
            "backspace" => {
                self.input.backspace();
                cx.stop_propagation();
                self.search(cx);
                return;
            }
            "escape"
                if self.mode != Mode::All || parse(&self.input.text, self.mode).0 != Mode::All =>
            {
                self.switch(Mode::All, cx)
            }
            "escape" => {
                cx.stop_propagation();
                self.hide(window, cx);
                return;
            }
            "enter" if !event.is_held => {
                match enter(&self.input.text, self.dirty) {
                    Enter::Quit => {
                        cx.quit();
                        return;
                    }
                    Enter::Wait => return,
                    Enter::Open => {}
                }
                let Some(item) = selected_row(
                    &self.results,
                    self.selected,
                    clipboard_query(&self.last, self.mode).then_some(self.history.as_ref()),
                )
                .cloned() else {
                    return;
                };
                let reveal = event.keystroke.modifiers.control
                    || (cfg!(target_os = "macos") && event.keystroke.modifiers.platform);
                if reveal && matches!(&item.action, Action::Copy(_)) {
                    return;
                }
                let Some(id) = self.opening.begin() else {
                    return;
                };
                self.error = None;
                let launches = self.launches.clone();
                let writes = self.writes.clone();
                cx.spawn_in(window, async move |panel, cx| {
                    let copying = matches!(item.action, Action::Copy(_));
                    let result = match item.action {
                        Action::Open(item) => {
                            cx.background_executor()
                                .spawn(async move {
                                    if reveal {
                                        return SystemLauncher.reveal(&item);
                                    }
                                    SystemLauncher.launch(&item)?;
                                    if launches.send((item.id, now())).is_err() {
                                        eprintln!("使用记录线程已停止");
                                    }
                                    Ok(())
                                })
                                .await
                        }
                        Action::Copy(value) => {
                            let (tx, rx) = async_channel::bounded(1);
                            let _ = writes.send((value, tx));
                            let result = rx
                                .recv()
                                .await
                                .unwrap_or_else(|_| Err("剪贴板服务不可用".into()))
                                .map_err(std::io::Error::other);
                            if result.is_ok() {
                                let _ = panel.update_in(cx, |panel, _, cx| {
                                    if panel.opening.current(id) {
                                        panel.error = Some("已复制".into());
                                        cx.notify();
                                    }
                                });
                                cx.background_executor()
                                    .timer(Duration::from_millis(350))
                                    .await;
                            }
                            result
                        }
                    };
                    let _ = panel.update_in(cx, |panel, window, cx| {
                        let Some(result) = panel.opening.finish(id, result) else {
                            return;
                        };
                        match result {
                            Ok(()) => return panel.hide(window, cx),
                            Err(e) => {
                                panel.error = Some(format!(
                                    "{} · {e}",
                                    if copying {
                                        "复制失败"
                                    } else if reveal {
                                        "无法定位"
                                    } else {
                                        "无法打开"
                                    }
                                ))
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(target_os = "windows")]
fn native_handle(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    Some(windows::Win32::Foundation::HWND(handle.hwnd.get() as *mut _))
}

fn should_hide(window: &Window) -> bool {
    // Windows 隐藏后 GPUI 的激活标记可能仍为真，下一次快捷键必须能恢复窗口。
    #[cfg(windows)]
    if let Some(hwnd) = native_handle(window) {
        // 在当前窗口所属 UI 线程同步读取可见性，不跨回调保存句柄。
        if !unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) }.as_bool() {
            return false;
        }
    }
    window.is_window_active()
}

#[cfg(windows)]
fn show_native(window: &Window, visible: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindow};
    let Some(hwnd) = native_handle(window) else {
        return false;
    };
    // GPUI 0.2.2 在 Windows 的 App::hide 为空实现，关闭最后一个窗口则会退出消息循环。
    // 返回值只代表先前可见性，已有句柄时不可再回退到最小化。
    unsafe {
        let _ = ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
    }
    true
}

fn hint_text(shortcut: bool, is_macos: bool) -> &'static str {
    match (shortcut, is_macos) {
        (false, false) => "Alt+Space 不可用 · 最小化后从任务栏恢复",
        (false, true) => "⌥+Space 不可用 · 最小化后从任务栏恢复",
        (true, false) => {
            "↑ ↓ 选择    Enter 打开或复制    Ctrl+Enter 定位    cb 剪贴板    Esc 返回或隐藏"
        }
        (true, true) => {
            "↑ ↓ 选择    Enter 打开或复制    ⌘+Enter 定位    cb 剪贴板    Esc 返回或隐藏"
        }
    }
}
fn active_mode_badge(raw: &str, mode: Mode) -> (theme::BadgeKind, &'static str) {
    let (parsed_mode, parsed_query) = parse(raw, mode);
    if clipboard_query(raw, mode) {
        (theme::BadgeKind::Clipboard, "剪贴板")
    } else if parsed_mode == Mode::All
        && (raw.starts_with('=') || calculation(parsed_mode, parsed_query).is_some())
    {
        (theme::BadgeKind::Calculator, "计算器")
    } else {
        (
            theme::badge_kind_for_mode(parsed_mode),
            match parsed_mode {
                Mode::All => "全部",
                Mode::Apps => "仅应用",
                Mode::Documents => "仅文档",
                Mode::Files => "仅文件",
            },
        )
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = hint_text(self.shortcut, cfg!(target_os = "macos"));
        let clipboard = clipboard_query(&self.input.text, self.mode);
        let status = if self.index.is_none() && !clipboard {
            "正在建立索引…"
        } else if self.dirty {
            "搜索中…"
        } else if self.opening.active() {
            "正在打开…"
        } else if self.selected.is_none() {
            "原条目已移除，请用方向键重新选择"
        } else if self.results.is_empty() {
            if !clipboard {
                "未找到匹配项"
            } else if self.history.search("").is_empty() {
                "暂无剪贴板文本记录（复制文本后自动收录）"
            } else {
                "未找到匹配的剪贴板记录"
            }
        } else {
            ""
        };
        let (mode_kind, mode_label) = active_mode_badge(&self.input.text, self.mode);
        let mode_badge = theme::badge_style(mode_kind);
        let start = self.selected.unwrap_or_default().saturating_sub(6);
        // 状态行始终占用固定高度，提示出现或消失时结果列表不会上下跳动；仅按消息类型切换暖金主题配色。
        let feedback = div()
            .flex_none()
            .h(px(24.))
            .px_3()
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(theme::color_alpha(theme::TRANSPARENT))
            .text_xs()
            .truncate();
        let feedback = match &self.error {
            Some(msg) if msg == "已复制" => feedback
                .text_color(theme::color(theme::NOTICE_TEXT))
                .child(msg.clone()),
            Some(msg) => feedback
                .bg(theme::color_alpha(theme::ERROR_BG))
                .border_color(theme::color_alpha(theme::ERROR_BORDER))
                .text_color(theme::color(theme::ERROR_TEXT))
                .child(msg.clone()),
            None => feedback
                .text_color(theme::color(theme::STATUS_TEXT))
                .child(status),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(theme::color(theme::WINDOW_BG))
            .border_1()
            .border_color(theme::color_alpha(theme::BORDER_GLOW))
            .text_color(theme::color(theme::TEXT_PRIMARY))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .relative()
                    .h(px(52.))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded_lg()
                    .bg(theme::color(theme::SURFACE_BG))
                    .border_1()
                    .border_color(theme::color(theme::BORDER_SUBTLE))
                    .text_xl()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_none()
                            .mr_2()
                            .rounded_md()
                            .px_2()
                            .py(px(2.))
                            .bg(theme::color(mode_badge.bg))
                            .border_1()
                            .border_color(theme::color_alpha(mode_badge.border))
                            .text_xs()
                            .text_color(theme::color(mode_badge.text))
                            .child(mode_label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(self.input_element(cx)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(feedback)
                    .children(self.results.iter().enumerate().skip(start).take(7).map(
                        |(i, item)| {
                            let is_selected = Some(i) == self.selected;
                            let row_badge =
                                theme::badge_style(theme::badge_kind_for_label(item.label));
                            let path = item
                                .subtitle
                                .chars()
                                .rev()
                                .take(38)
                                .collect::<Vec<_>>()
                                .into_iter()
                                .rev()
                                .collect::<String>();
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .pl(px(8.))
                                .pr_3()
                                .h(px(44.))
                                .rounded_lg()
                                .border_1()
                                .border_color(if is_selected {
                                    theme::color_alpha(theme::ROW_SELECTED_BORDER)
                                } else {
                                    theme::color_alpha(theme::TRANSPARENT)
                                })
                                .when(is_selected, |d| {
                                    d.bg(theme::color_alpha(theme::ROW_SELECTED_BG))
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(3.))
                                        .h(px(22.))
                                        .rounded_full()
                                        .when(is_selected, |d| {
                                            d.bg(theme::color(theme::ROW_INDICATOR))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .rounded_sm()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .bg(theme::color(row_badge.bg))
                                        .border_1()
                                        .border_color(theme::color_alpha(row_badge.border))
                                        .text_xs()
                                        .text_color(theme::color(row_badge.text))
                                        .child(item.label),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_color(theme::color(if is_selected {
                                            theme::TEXT_SELECTED
                                        } else {
                                            theme::TEXT_PRIMARY
                                        }))
                                        .child(
                                            StyledText::new(item.title.clone()).with_highlights(
                                                item.ranges.iter().cloned().map(|r| {
                                                    (
                                                        r,
                                                        HighlightStyle {
                                                            color: Some(
                                                                theme::color(
                                                                    theme::MATCH_HIGHLIGHT,
                                                                )
                                                                .into(),
                                                            ),
                                                            font_weight: Some(FontWeight::SEMIBOLD),
                                                            ..Default::default()
                                                        },
                                                    )
                                                }),
                                            ),
                                        ),
                                )
                                .child(
                                    div()
                                        .max_w(px(300.))
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::color(theme::TEXT_SECONDARY))
                                        .child(path),
                                )
                        },
                    )),
            )
            .child(
                div()
                    .pt_2()
                    .px_2()
                    .border_t_1()
                    .border_color(theme::color(theme::DIVIDER))
                    .text_xs()
                    .text_color(theme::color(theme::TEXT_MUTED))
                    .child(hint),
            )
    }
}

fn main() {
    Application::new().run(|cx| {
        let key = HotKey::new(Some(Modifiers::ALT), Code::Space);
        // X11 后端在 Wayland 会话可能收不到事件，保留最小化恢复入口。
        let manager = if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some()
        {
            Err("Wayland".to_string())
        } else {
            GlobalHotKeyManager::new()
                .and_then(|m| {
                    m.register(key)?;
                    Ok(m)
                })
                .map_err(|e| e.to_string())
        };
        let shortcut = manager.is_ok();
        if let Err(e) = &manager {
            eprintln!("Alt+Space 注册失败：{e}");
        }
        let bounds = Bounds::centered(None, size(px(660.), px(440.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            kind: if shortcut {
                WindowKind::Floating
            } else {
                WindowKind::Normal
            },
            is_resizable: false,
            ..Default::default()
        };
        let handle = cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                #[cfg(windows)]
                if let Some(hwnd) = native_handle(window) {
                    use windows::Win32::Graphics::Dwm::{
                        DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute,
                    };
                    let disabled = 1u32;
                    if let Err(e) = unsafe {
                        DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_TRANSITIONS_FORCEDISABLED,
                            std::ptr::from_ref(&disabled).cast(),
                            size_of::<u32>() as u32,
                        )
                    } {
                        eprintln!("禁用窗口过渡失败：{e}");
                    }
                }
                cx.observe_window_activation(window, |panel: &mut Panel, window, cx| {
                    if should_hide(window) {
                        panel.resume(cx);
                    }
                })
                .detach();
                let entity = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = entity.update(cx, |p: &mut Panel, cx| p.reset_caret_blink(cx));
                });
                let focus = cx.focus_handle();
                window.focus(&focus);
                let (writes, changes) = clipboard::start();
                cx.spawn(async move |panel, cx| {
                    while let Ok(text) = changes.recv().await {
                        if panel
                            .update(cx, |panel: &mut Panel, cx| {
                                Arc::make_mut(&mut panel.history).push(&text);
                                if clipboard_query(&panel.last, panel.mode) {
                                    panel.query(cx);
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                let (launches, events) = mpsc::channel::<(std::path::PathBuf, u64)>();
                let (updates, snapshots) = async_channel::bounded(1);
                // 文件锁可能由另一个进程长期持有。单独串行写入，启动、隐藏和搜索都不等待锁。
                std::thread::spawn(move || {
                    let mut usage = Usage::system();
                    while updates.send_blocking(Arc::new(usage.snapshot())).is_ok() {
                        let Ok((id, time)) = events.recv() else { break };
                        if let Err(e) = usage.record(&id, time) {
                            eprintln!("无法保存使用记录 {e}");
                        }
                    }
                });
                cx.spawn(async move |panel, cx| {
                    while let Ok(snapshot) = snapshots.recv().await {
                        if panel
                            .update(cx, |panel: &mut Panel, cx| {
                                panel.usage = snapshot;
                                if panel.index.is_some()
                                    && panel.last.is_empty()
                                    && panel.selected == Some(0)
                                    && !panel.opening.active()
                                {
                                    panel.query(cx);
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                cx.spawn(async move |panel, cx| {
                    let index = cx
                        .background_executor()
                        .spawn(async { Index::system() })
                        .await;
                    let _ = panel.update(cx, |panel: &mut Panel, cx| {
                        panel.index = Some(index);
                        if !panel.opening.active() && !clipboard_query(&panel.last, panel.mode) {
                            panel.query(cx);
                        }
                    });
                })
                .detach();
                let (jobs, rx) = async_channel::bounded::<Job>(1);
                cx.spawn(async move |panel, cx| {
                    while let Ok((id, work)) = rx.recv().await {
                        let results = cx.background_executor().spawn(async move { work() }).await;
                        if panel
                            .update(cx, |panel: &mut Panel, cx| {
                                if panel.epoch.load(Ordering::Relaxed) != id {
                                    return;
                                }
                                // 排序期间仍可操作方向键，必须按回调执行时的选择重新定位。
                                panel.selected = if panel.dirty {
                                    Some(0)
                                } else {
                                    selection_after_query(
                                        &panel.results,
                                        panel.selected,
                                        &results,
                                        panel.manual_selection,
                                    )
                                };
                                panel.dirty = false;
                                panel.results = results;
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                Panel {
                    focus,
                    usage: Arc::new(Usage::default()),
                    launches,
                    writes,
                    history: Arc::default(),
                    input: input::Input::default(),
                    results: Vec::new(),
                    selected: Some(0),
                    manual_selection: false,
                    index: None,
                    jobs,
                    epoch: Arc::default(),
                    dirty: false,
                    last: String::new(),
                    mode: Mode::All,
                    opening: opening::Opening::default(),
                    error: None,
                    shortcut,
                    hidden: false,
                    caret_visible: true,
                    caret_epoch: 0,
                    blink: None,
                }
            })
        });
        let handle = match handle {
            Ok(h) => h,
            Err(e) => {
                eprintln!("无法创建搜索窗：{e}");
                cx.quit();
                return;
            }
        };
        cx.activate(true);
        let (tx, rx) = async_channel::unbounded();
        let tray = tray::start(tx.clone());
        if shortcut {
            GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
                if event.id == key.id() && event.state == HotKeyState::Pressed {
                    let _ = tx.try_send(tray::Event::Hotkey);
                }
            }));
        }
        let mut resources = Some((tray, manager));
        cx.on_app_quit(move |_| {
            drop(resources.take());
            async {}
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Ok(event) = rx.recv().await {
                if matches!(event, tray::Event::Quit) {
                    let _ = cx.update(|cx| cx.quit());
                    return;
                }
                if handle
                    .update(cx, |panel, window, cx| {
                        if match event {
                            tray::Event::Toggle => !panel.hidden,
                            _ => should_hide(window),
                        } {
                            panel.hide(window, cx);
                        } else {
                            #[cfg(target_os = "windows")]
                            show_native(window, true);
                            panel.resume(cx);
                            cx.activate(true);
                            window.activate_window();
                            window.focus(&panel.focus);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    });
}

fn selected_row<'a>(
    rows: &'a [Row],
    selected: Option<usize>,
    history: Option<&History>,
) -> Option<&'a Row> {
    let row = rows.get(selected?)?;
    // 刷新结果到达前列表仍显示旧快照，回车时也要阻止已淘汰条目回写。
    if let (Some(history), Action::Copy(text)) = (history, &row.action)
        && !history.contains(text)
    {
        return None;
    }
    Some(row)
}

fn selection_after_query(
    old: &[Row],
    selected: Option<usize>,
    new: &[Row],
    manual: bool,
) -> Option<usize> {
    let i = selected?;
    if old.is_empty() {
        return Some(0);
    }
    // 未操作时跟随新的最高分项。手动选择按路径，剪贴板按完整原文，避免同名或同摘要误选。
    match &old.get(i)?.action {
        Action::Open(_) if !manual => Some(0),
        Action::Open(item) => new
            .iter()
            .position(|row| matches!(&row.action, Action::Open(other) if other.id == item.id)),
        Action::Copy(value) => new
            .iter()
            .position(|row| matches!(&row.action, Action::Copy(text) if text == value)),
    }
}

#[cfg(test)]
mod refresh_tests {
    use super::{
        Action, History, Kind, Row, SearchItem, preview, selected_row, selection_after_query,
    };

    fn file(id: &str) -> Row {
        let item = SearchItem::new(Kind::File, "同名".into(), id.into());
        Row {
            label: "文件",
            title: item.title.clone(),
            subtitle: item.subtitle.clone(),
            ranges: vec![],
            action: Action::Open(item),
        }
    }

    #[test]
    fn late_rerank_follows_the_item_selected_while_waiting() {
        let old = ["A", "B", "C"].map(file);
        let new = ["C", "A", "B"].map(file);
        // 快照到达时仍在默认首行，后台排序期间用户下移到 B。
        let selected = selection_after_query(&old, Some(1), &new, true);
        let Action::Open(item) = &selected_row(&new, selected, None).unwrap().action else {
            panic!()
        };
        assert_eq!(item.id, std::path::Path::new("B"));
        assert_eq!(selection_after_query(&old, Some(0), &new, false), Some(0));
        // 下移再上移也是手动选择，不能把首行下标误当成默认选择。
        assert_eq!(selection_after_query(&old, Some(0), &new, true), Some(1));
    }

    #[test]
    fn late_rerank_disarms_enter_when_selected_item_leaves_top_twenty() {
        let old = ["A", "B", "C"].map(file);
        let new = (0..20).map(|i| file(&i.to_string())).collect::<Vec<_>>();
        let selected = selection_after_query(&old, Some(1), &new, true);
        assert_eq!(selected, None);
        assert!(selected_row(&new, selected, None).is_none());
        assert_eq!(selection_after_query(&new, None, &old, true), None);
    }

    #[test]
    fn clipboard_refresh_preserves_full_value_or_disarms_enter() {
        let mut history = History::default();
        let rows = |h: &History| {
            h.search("match")
                .into_iter()
                .map(|s| Row::copy("剪贴板", preview(s), s.into()))
                .collect::<Vec<_>>()
        };
        let prefix = "match".repeat(20);
        let chosen = format!("{prefix}A");
        history.push(&chosen);
        history.push(&format!("{prefix}B"));
        let old = rows(&history);
        history.push("unrelated");
        assert_eq!(
            selection_after_query(&old, Some(1), &rows(&history), true),
            Some(1)
        );
        history.push("match new");
        assert_eq!(
            selection_after_query(&old, Some(1), &rows(&history), true),
            Some(2)
        );
        history.push(&chosen);
        let reordered = rows(&history);
        assert_eq!(
            selection_after_query(&old, Some(1), &reordered, true),
            Some(0)
        );
        for n in 0..100 {
            history.push(&format!("match {n}"));
        }
        let after = rows(&history);
        assert!(selected_row(&reordered, Some(0), Some(&history)).is_none());
        assert_eq!(
            selection_after_query(&reordered, Some(0), &after, false),
            None
        );
        assert_eq!(selection_after_query(&after, None, &after, false), None);
    }
}

#[::core::prelude::v1::test]
fn prefix_overrides_mode() {
    assert_eq!(parse("doc abc", Mode::Apps), (Mode::Documents, "abc"));
    assert_eq!(parse("file abc", Mode::Apps), (Mode::Files, "abc"));
    assert_eq!(parse("app abc", Mode::All), (Mode::Apps, "abc"));
    assert_eq!(parse("cb abc", Mode::Files), (Mode::All, "cb abc"));
    assert_eq!(parse("=1", Mode::Files), (Mode::All, "=1"));
}

#[::core::prelude::v1::test]
fn enter_only_opens_current_results() {
    assert_eq!(enter(":quit", true), Enter::Quit);
    assert_eq!(enter(":quit ", true), Enter::Wait);
    assert_eq!(enter("app :quit", false), Enter::Open);
    assert_eq!(enter("abc", true), Enter::Wait);
}

#[::core::prelude::v1::test]
fn category_prefix_never_reinterprets_clipboard() {
    assert!(clipboard_query("cb", Mode::Files));
    assert!(!clipboard_query("cba", Mode::All));
    assert_eq!(parse("cb", Mode::Apps).0, Mode::All);
    assert!(!clipboard_query("app cb test", Mode::All));
    assert!(clipboard_query("cb test", Mode::All));
    assert!(clipboard_query("cb test", Mode::Apps));
}
#[::core::prelude::v1::test]
fn category_search_excludes_calculations() {
    for raw in ["1+2", "doc 1+2", "file 1+2"] {
        let (mode, text) = parse(raw, Mode::Apps);
        assert_eq!(calculation(mode, text), None);
    }
    assert_eq!(calculation(Mode::All, "1+2").as_deref(), Some("3"));
}

#[::core::prelude::v1::test]
fn platform_hints() {
    for (mac, enter, space) in [
        (false, "Ctrl+Enter", "Alt+Space"),
        (true, "⌘+Enter", "⌥+Space"),
    ] {
        assert!(hint_text(true, mac).contains(enter));
        assert!(hint_text(false, mac).contains(space));
        assert_eq!(hint_text(true, mac).contains('⌘'), mac);
    }
}

#[::core::prelude::v1::test]
fn hidden_or_superseded_caret_stops() {
    assert!(!blink_active(true, 2, 2));
    assert!(!blink_active(false, 3, 2));
    assert!(blink_active(false, 3, 3));
}

#[::core::prelude::v1::test]
fn active_mode_badge_covers_all_six_modes() {
    assert_eq!(
        active_mode_badge("", Mode::All),
        (theme::BadgeKind::All, "全部")
    );
    assert_eq!(
        active_mode_badge("app code", Mode::All),
        (theme::BadgeKind::Apps, "仅应用")
    );
    assert_eq!(
        active_mode_badge("notes", Mode::Documents),
        (theme::BadgeKind::Documents, "仅文档")
    );
    assert_eq!(
        active_mode_badge("file cargo", Mode::All),
        (theme::BadgeKind::Files, "仅文件")
    );
    assert_eq!(
        active_mode_badge("24*24", Mode::All),
        (theme::BadgeKind::Calculator, "计算器")
    );
    assert_eq!(
        active_mode_badge("=1+2", Mode::Files),
        (theme::BadgeKind::Calculator, "计算器")
    );
    assert_eq!(
        active_mode_badge("cb token", Mode::Apps),
        (theme::BadgeKind::Clipboard, "剪贴板")
    );
}
