#![cfg_attr(windows, windows_subsystem = "windows")]

mod clipboard;
mod input;
mod theme;
use foculume_core::{History, Usage, calculate, preview};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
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
    display_subtitle: SharedString,
    ranges: Vec<std::ops::Range<usize>>,
    action: Action,
}
impl Row {
    fn copy(label: &'static str, title: String, value: String) -> Self {
        Self {
            label,
            title,
            display_subtitle: "Enter 复制".into(),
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
actions!(
    foculume,
    [
        SwitchModeAll,
        SwitchModeApps,
        SwitchModeDocuments,
        SwitchModeFiles,
        CycleModeNext,
        CycleModePrev
    ]
);

#[derive(Debug, PartialEq, Eq)]
enum SwitchEffect {
    Ignore,
    Refresh,
    ReplaceAndRefresh,
}

fn apply_mode(input: &mut input::InputState, mode: &mut Mode, target: Mode) -> SwitchEffect {
    // 动作和徽标点击会绕过按键处理，预编辑期间必须保留输入法的替换范围。
    if input.marked.is_some() {
        return SwitchEffect::Ignore;
    }
    *mode = target;
    let text = switch_text(&input.text);
    if text == input.text {
        return SwitchEffect::Refresh;
    }
    let text = text.to_owned();
    input.rewrite(&text);
    SwitchEffect::ReplaceAndRefresh
}

fn switch_text(raw: &str) -> &str {
    let mut text = raw;
    // 连续前缀也会覆盖显式模式，直到剩下普通查询。
    loop {
        if text == "cb" {
            return "";
        }
        let rest = parse(text, Mode::All).1;
        if rest != text {
            text = rest;
        } else if let Some(rest) = text.strip_prefix("cb ").or_else(|| text.strip_prefix('=')) {
            text = rest;
        } else {
            return text;
        }
    }
}
fn cycle_mode(mode: Mode, reverse: bool) -> Mode {
    match (mode, reverse) {
        (Mode::All, false) | (Mode::Documents, true) => Mode::Apps,
        (Mode::Apps, false) | (Mode::Files, true) => Mode::Documents,
        (Mode::Documents, false) | (Mode::All, true) => Mode::Files,
        (Mode::Files, false) | (Mode::Apps, true) => Mode::All,
    }
}
fn allow_step(held: bool, elapsed: Duration) -> bool {
    !held || elapsed >= Duration::from_millis(40)
}
fn display_subtitle(text: &str) -> SharedString {
    let start = text.char_indices().rev().nth(37).map_or(0, |(i, _)| i);
    text[start..].to_owned().into()
}
const ROW_HEIGHT: f32 = 44.;
const ROW_GAP: f32 = 2.;
const ROW_PITCH: f32 = ROW_HEIGHT + ROW_GAP;
const VISIBLE_ROWS: usize = 7;
const VIEW_HEIGHT: f32 = VISIBLE_ROWS as f32 * ROW_PITCH - ROW_GAP;

#[derive(Default)]
struct ListMotion {
    target_scroll: usize,
    selected: usize,
    highlight_y: f32,
    scroll_y: f32,
    animating: bool,
}
impl ListMotion {
    fn target(&mut self, selected: usize, count: usize) {
        self.selected = selected;
        self.target_scroll = self
            .target_scroll
            .min(count.saturating_sub(VISIBLE_ROWS))
            .clamp((selected + 1).saturating_sub(VISIBLE_ROWS), selected);
        self.animating = self.highlight_y != selected as f32 * ROW_PITCH
            || self.scroll_y != self.target_scroll as f32 * ROW_PITCH;
    }
    fn snap(&mut self) {
        self.highlight_y = self.selected as f32 * ROW_PITCH;
        self.scroll_y = self.target_scroll as f32 * ROW_PITCH;
        self.animating = false;
    }
    fn advance(&mut self, elapsed: f32) {
        const TAU: f32 = 0.028;
        let dt = elapsed.clamp(0., 0.05);
        let alpha = 1. - (-dt / TAU).exp();
        self.animating = false;
        for (position, index) in [
            (&mut self.highlight_y, self.selected),
            (&mut self.scroll_y, self.target_scroll),
        ] {
            let goal = index as f32 * ROW_PITCH;
            *position += (goal - *position) * alpha;
            let remaining = (goal - *position).abs();
            // 单行按公式需约 127ms 才到半像素，末段按固定 20ms 预判，避免高刷新率下停帧较晚。
            if remaining < 0.5 || (remaining < 1. && remaining * (-0.020 / TAU).exp() < 0.5) {
                *position = goal;
            } else {
                self.animating = true;
            }
        }
    }
}

struct Panel {
    motion: ListMotion,
    last_frame: Instant,
    last_step: Option<Instant>,
    focus: FocusHandle,
    input: Entity<input::TextInput>,
    list: Entity<ResultList>,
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
    search_debounce: Option<Task<()>>,
}
enum QueryTiming {
    Immediate,
    Debounced,
}
fn index_query(first: bool, input: &str, mode: Mode, opening: bool) -> Option<QueryTiming> {
    if opening || clipboard_query(input, mode) {
        return None;
    }
    Some(if first {
        QueryTiming::Immediate
    } else {
        QueryTiming::Debounced
    })
}
fn schedule_query<T, F: FnOnce()>(
    pending: &mut Option<T>,
    timing: QueryTiming,
    deliver: F,
    delay: impl FnOnce(F) -> T,
) {
    match timing {
        QueryTiming::Immediate => {
            *pending = None;
            deliver();
        }
        QueryTiming::Debounced => restart_debounce(pending, || delay(deliver)),
    }
}
fn restart_debounce<T>(pending: &mut Option<T>, spawn: impl FnOnce() -> T) {
    // 先丢弃旧 Task，避免新计时器开始时旧任务仍在等待。
    *pending = None;
    *pending = Some(spawn());
}
fn deliver_current<T>(generation: &AtomicU64, id: u64, jobs: &async_channel::Sender<T>, job: T) {
    if generation.load(Ordering::Relaxed) == id {
        let _ = jobs.force_send(job);
    }
}
impl Panel {
    fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hidden {
            self.hidden = false;
            self.refresh(cx);
        }
        self.input
            .update(cx, |s, cx| s.activate(window.is_window_active(), cx));
    }
    fn search(&mut self, cx: &mut Context<Self>) {
        if !self.input.read(cx).state.changed(&self.last) {
            return;
        }
        self.refresh(cx);
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.last.clone_from(&self.input.read(cx).state.text);
        self.dirty = true;
        self.opening.invalidate();
        self.selected = Some(0);
        self.motion.target(0, 0);
        self.motion.snap();
        self.last_step = None;
        self.manual_selection = false;
        self.error = None;

        self.query(cx);
    }

    fn query(&mut self, cx: &mut Context<Self>) {
        self.dispatch(QueryTiming::Debounced, cx);
    }
    fn dispatch(&mut self, timing: QueryTiming, cx: &mut Context<Self>) {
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
                                display_subtitle: crate::display_subtitle(&item.subtitle),
                                ranges,
                                action: Action::Open(item),
                            }),
                    );
                }
                rows
            }),
        );
        let jobs = self.jobs.clone();
        let generation = self.epoch.clone();
        // 连续编辑（包括删空）只保留最后一次计时，代次同时拦截已在执行的旧查询。
        schedule_query(
            &mut self.search_debounce,
            timing,
            move || deliver_current(&generation, id, &jobs, job),
            |deliver| {
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(40))
                        .await;
                    deliver();
                })
            },
        );
    }
    fn cycle(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.switch(
            cycle_mode(parse(&self.input.read(cx).state.text, self.mode).0, reverse),
            window,
            cx,
        );
    }
    fn switch(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        let effect = self.input.update(cx, |s, cx| {
            let effect = apply_mode(&mut s.state, &mut self.mode, mode);
            if effect != SwitchEffect::Ignore {
                s.activate(!self.hidden && window.is_window_active(), cx);
            }
            effect
        });
        if effect != SwitchEffect::Ignore {
            self.refresh(cx);
            cx.notify();
        }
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
        self.search_debounce = None;
        self.epoch.fetch_add(1, Ordering::Relaxed);
        self.opening.invalidate();
        self.input.update(_cx, |s, cx| s.clear(cx));
        self.last.clear();
        self.results.clear();
        self.motion.target(0, 0);
        self.motion.snap();
        self.mode = Mode::All;
        self.error = None;
        self.dirty = false;
    }
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).state.marked.is_some() {
            return;
        }
        match event.keystroke.key.as_str() {
            key @ ("up" | "down") => {
                cx.stop_propagation();
                let now = Instant::now();
                if self.results.is_empty()
                    || self
                        .last_step
                        .is_some_and(|last| !allow_step(event.is_held, now.duration_since(last)))
                {
                    return;
                }
                self.last_step = Some(now);
                let next = if key == "up" {
                    self.selected.unwrap_or_default().saturating_sub(1)
                } else {
                    self.selected
                        .map_or(0, |i| i + 1)
                        .min(self.results.len().saturating_sub(1))
                };
                if self.selected != Some(next) {
                    self.manual_selection = true;
                    self.selected = Some(next);
                    if !self.motion.animating {
                        self.last_frame = now;
                    }
                    self.motion.target(next, self.results.len());
                    cx.notify();
                }
                return;
            }
            "escape"
                if self.mode != Mode::All
                    || parse(&self.input.read(cx).state.text, self.mode).0 != Mode::All =>
            {
                cx.stop_propagation();
                self.switch(Mode::All, window, cx);
                return;
            }
            "escape" => {
                cx.stop_propagation();
                self.hide(window, cx);
                return;
            }
            "enter" if !event.is_held => {
                match enter(&self.input.read(cx).state.text, self.dirty) {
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
        if event.keystroke.key == "enter" {
            cx.notify();
        }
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
        (false, false) => "Alt+Space 不可用 · 任务栏恢复 · Ctrl+1~4 / Tab 切模式",
        (false, true) => "⌥+Space 不可用 · 任务栏恢复 · ⌘+1~4 / Tab 切模式",
        (true, false) => {
            "↑↓ 选择   Enter 打开/复制   Ctrl+Enter 定位   Ctrl+1~4 / Tab 切模式   cb 剪贴板   Esc 返回"
        }
        (true, true) => {
            "↑↓ 选择   Enter 打开/复制   ⌘+Enter 定位   ⌘+1~4 / Tab 切模式   cb 剪贴板   Esc 返回"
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

struct ResultList(WeakEntity<Panel>);
impl Render for ResultList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(panel) = self.0.upgrade() else {
            return div();
        };
        panel.update(cx, |p, _| {
            if p.motion.animating && !p.hidden {
                let now = Instant::now();
                p.motion
                    .advance(now.duration_since(p.last_frame).as_secs_f32());
                p.last_frame = now;
                if p.motion.animating {
                    window.request_animation_frame();
                }
            }
            let scroll = p.motion.scroll_y;
            let start = (scroll / ROW_PITCH).floor() as usize;
            let end = ((scroll + VIEW_HEIGHT) / ROW_PITCH).ceil() as usize;
            div()
                .relative()
                .flex_none()
                .w_full()
                .h(px(VIEW_HEIGHT))
                .overflow_hidden()
                .when(p.selected.is_some() && !p.results.is_empty(), |d| {
                    d.child(
                        div()
                            .absolute()
                            .w_full()
                            .top(px(p.motion.highlight_y - scroll))
                            .h(px(ROW_HEIGHT))
                            .rounded_lg()
                            .border_1()
                            .border_color(theme::color_alpha(theme::ROW_SELECTED_BORDER))
                            .bg(theme::color_alpha(theme::ROW_SELECTED_BG))
                            .flex()
                            .items_center()
                            .pl(px(8.))
                            .child(
                                div()
                                    .w(px(3.))
                                    .h(px(22.))
                                    .rounded_full()
                                    .bg(theme::color(theme::ROW_INDICATOR)),
                            ),
                    )
                })
                .children(
                    p.results
                        .iter()
                        .enumerate()
                        .skip(start)
                        .take(end - start)
                        .map(|(i, item)| {
                            let is_selected = Some(i) == p.selected;
                            let row_badge =
                                theme::badge_style(theme::badge_kind_for_label(item.label));
                            div()
                                .absolute()
                                .w_full()
                                .top(px(i as f32 * ROW_PITCH - scroll))
                                .flex()
                                .items_center()
                                .gap_3()
                                .pl(px(8.))
                                .pr_3()
                                .h(px(ROW_HEIGHT))
                                .border_1()
                                .border_color(theme::color_alpha(theme::TRANSPARENT))
                                .child(div().flex_none().w(px(3.)))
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
                                        .child(item.display_subtitle.clone()),
                                )
                        }),
                )
        })
    }
}
impl Render for Panel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = hint_text(self.shortcut, cfg!(target_os = "macos"));
        let clipboard = clipboard_query(&self.input.read(cx).state.text, self.mode);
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
        let (mode_kind, mode_label) = active_mode_badge(&self.input.read(cx).state.text, self.mode);
        let mode_badge = theme::badge_style(mode_kind);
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
            .key_context("FoculumePanel")
            .on_action(
                cx.listener(|p, _: &SwitchModeAll, window, cx| p.switch(Mode::All, window, cx)),
            )
            .on_action(
                cx.listener(|p, _: &SwitchModeApps, window, cx| p.switch(Mode::Apps, window, cx)),
            )
            .on_action(cx.listener(|p, _: &SwitchModeDocuments, window, cx| {
                p.switch(Mode::Documents, window, cx)
            }))
            .on_action(
                cx.listener(|p, _: &SwitchModeFiles, window, cx| p.switch(Mode::Files, window, cx)),
            )
            .on_action(cx.listener(|p, _: &CycleModeNext, window, cx| p.cycle(false, window, cx)))
            .on_action(cx.listener(|p, _: &CycleModePrev, window, cx| p.cycle(true, window, cx)))
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(px(52.))
                    .min_h(px(52.))
                    .max_h(px(52.))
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
                            .id("mode")
                            .cursor_pointer()
                            .on_click(cx.listener(|p, _, window, cx| {
                                p.cycle(false, window, cx);
                            }))
                            .mr_2()
                            .rounded_md()
                            .px_2()
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .line_height(px(16.))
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
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .overflow_hidden()
                            .child(self.input.clone()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .gap(px(2.))
                    .overflow_hidden()
                    .child(feedback)
                    .child(
                        AnyView::from(self.list.clone()).cached(
                            StyleRefinement::default()
                                .w_full()
                                .h(px(VIEW_HEIGHT))
                                .flex_none(),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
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
        input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("secondary-1", SwitchModeAll, Some("FoculumePanel")),
            KeyBinding::new("secondary-2", SwitchModeApps, Some("FoculumePanel")),
            KeyBinding::new("secondary-3", SwitchModeDocuments, Some("FoculumePanel")),
            KeyBinding::new("secondary-4", SwitchModeFiles, Some("FoculumePanel")),
            KeyBinding::new("tab", CycleModeNext, Some("FoculumePanel")),
            KeyBinding::new("shift-tab", CycleModePrev, Some("FoculumePanel")),
        ]);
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
        let bounds = Bounds::centered(None, size(px(680.), px(480.)), cx);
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
                        window.focus(&panel.focus);
                        panel.resume(window, cx);
                    } else {
                        panel.input.update(cx, |s, cx| s.activate(false, cx));
                    }
                })
                .detach();
                let focus = cx.focus_handle();
                window.focus(&focus);
                let (writes, changes) = clipboard::start();
                let input = cx.new(|cx| input::TextInput::new(focus.clone(), window, cx));
                cx.subscribe(&input, |p: &mut Panel, _, event, cx| match event {
                    input::InputEvent::Changed => p.search(cx),
                    #[cfg(target_os = "linux")]
                    input::InputEvent::Copy(value) => {
                        let (tx, rx) = async_channel::bounded(1);
                        let _ = p.writes.send((value.clone(), tx));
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
                })
                .detach();
                // GPUI 默认逐帧重新布局子树。仅面板通知和列表自身动画需要使结果缓存失效。
                let parent = cx.entity();
                let list = cx.new(|cx| {
                    cx.observe(&parent, |_: &mut ResultList, _, cx| cx.notify())
                        .detach();
                    ResultList(parent.downgrade())
                });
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
                let (updates, indices) = async_channel::unbounded();
                std::thread::spawn(move || {
                    Index::progressive(|index| {
                        let _ = updates.send_blocking(index);
                    })
                });
                cx.spawn(async move |panel, cx| {
                    while let Ok(index) = indices.recv().await {
                        if panel
                            .update(cx, |panel: &mut Panel, cx| {
                                let first = panel.index.replace(index).is_none();
                                // 只重查当前输入，不调用会重置选择、动画和输入状态的 refresh。
                                if let Some(timing) = index_query(
                                    first,
                                    &panel.last,
                                    panel.mode,
                                    panel.opening.active(),
                                ) {
                                    panel.dispatch(timing, cx);
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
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
                                panel.selected = if panel.dirty && !panel.manual_selection {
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
                                let previous = (panel.motion.selected, panel.motion.target_scroll);
                                panel.motion.target(
                                    panel.selected.unwrap_or_default(),
                                    panel.results.len(),
                                );
                                if panel.results.is_empty()
                                    || previous
                                        != (panel.motion.selected, panel.motion.target_scroll)
                                {
                                    panel.motion.snap();
                                }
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
                    motion: ListMotion::default(),
                    last_frame: Instant::now(),
                    last_step: None,
                    focus,
                    usage: Arc::new(Usage::default()),
                    launches,
                    writes,
                    history: Arc::default(),
                    input,
                    list,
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
                    search_debounce: None,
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
                            cx.activate(true);
                            window.activate_window();
                            window.focus(&panel.focus);
                            panel.resume(window, cx);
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
            display_subtitle: crate::display_subtitle(&item.subtitle),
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
        for available in [true, false] {
            assert!(hint_text(available, mac).contains(if mac {
                "⌘+1~4 / Tab 切模式"
            } else {
                "Ctrl+1~4 / Tab 切模式"
            }));
        }
        assert!(hint_text(false, mac).contains(space));
        assert_eq!(hint_text(true, mac).contains('⌘'), mac);
    }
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

#[::core::prelude::v1::test]
fn mode_shortcuts_and_badge_ignore_ime_preedit() {
    for prefix in ["", "cb ", "app ", "="] {
        let mut input = input::InputState::default();
        input.replace_ime(None, prefix, false, None);
        input.replace_ime(None, "zhong", true, Some(1..4));
        let marked = input.marked.clone();
        let mut mode = Mode::All;
        let current = parse(&input.text, mode).0;
        // 数字键直达、Tab 和徽标正向循环、Shift+Tab 反向循环共用切换入口。
        for target in [
            Mode::Files,
            cycle_mode(current, false),
            cycle_mode(current, true),
        ] {
            assert_eq!(
                apply_mode(&mut input, &mut mode, target),
                SwitchEffect::Ignore
            );
            assert_eq!(mode, Mode::All);
            assert_eq!(input.text, format!("{prefix}zhong"));
            assert_eq!(input.marked, marked);
            assert_eq!(input.selected(), "hon");
        }
        input.replace_ime(None, "中", false, None);
        assert_eq!(input.text, format!("{prefix}中"));
        assert_ne!(
            apply_mode(&mut input, &mut mode, Mode::Files),
            SwitchEffect::Ignore
        );
        assert_eq!(mode, Mode::Files);
        assert_eq!(input.text, "中");
    }
}

#[::core::prelude::v1::test]
fn explicit_mode_removes_overrides() {
    for (raw, want) in [
        ("cb", ""),
        ("cb 中文", "中文"),
        ("=2+3", "2+3"),
        ("doc hello", "hello"),
        ("cba", "cba"),
    ] {
        assert_eq!(switch_text(raw), want);
    }
    let mut mode = Mode::All;
    for next in [Mode::Apps, Mode::Documents, Mode::Files, Mode::All] {
        assert_eq!(cycle_mode(mode, false), next);
        assert_eq!(cycle_mode(next, true), mode);
        mode = next;
    }
}

#[::core::prelude::v1::test]
fn navigation_throttles_only_repeats() {
    assert!(allow_step(false, Duration::ZERO));
    assert!(!allow_step(true, Duration::from_millis(20)));
    assert!(allow_step(true, Duration::from_millis(40)));
}

#[::core::prelude::v1::test]
fn sticky_motion_retargets_and_stops() {
    let mut m = ListMotion::default();
    m.target(6, 20);
    m.snap();
    m.target(7, 20);
    assert_eq!(m.target_scroll, 1);
    m.advance(0.016);
    let y = m.highlight_y;
    assert!(y > 276. && y < 322.);
    m.target(6, 20);
    assert_eq!(m.highlight_y, y);
    assert_eq!(m.target_scroll, 1);
    m.advance(0.016);
    assert!(m.highlight_y < y);
    for _ in 0..5 {
        m.advance(0.016);
    }
    assert!(!m.animating);
    assert_eq!(m.scroll_y, 46.);
    m.target(0, 0);
    m.snap();
    assert_eq!((m.highlight_y, m.scroll_y, m.animating), (0., 0., false));
}

#[::core::prelude::v1::test]
fn single_step_stops_within_120ms() {
    for hz in [60, 90, 120, 144, 240] {
        let mut m = ListMotion::default();
        m.target(6, 20);
        m.snap();
        m.target(7, 20);
        for _ in 0..hz * 120 / 1000 {
            m.advance(1. / hz as f32);
        }
        assert!(!m.animating, "{hz}Hz");
        assert_eq!((m.highlight_y, m.scroll_y), (322., 46.));
    }
}

#[::core::prelude::v1::test]
fn debounce_releases_previous_task_before_spawning() {
    let mut pending = None;
    let mut previous = std::sync::Weak::new();
    for _ in 0..10 {
        restart_debounce(&mut pending, || {
            assert!(previous.upgrade().is_none());
            let token = Arc::new(());
            previous = Arc::downgrade(&token);
            Task::ready(token)
        });
    }
}
#[::core::prelude::v1::test]
fn debounce_only_delivers_latest() {
    let (tx, rx) = async_channel::bounded(4);
    let generation = AtomicU64::new(3);
    for id in 1..=3 {
        deliver_current(&generation, id, &tx, id);
    }
    assert_eq!(rx.try_recv(), Ok(3));
    assert!(rx.is_empty());
}

#[::core::prelude::v1::test]
fn first_index_bypasses_debounce() {
    let (tx, rx) = async_channel::bounded(1);
    let mut timer = Some(1);
    schedule_query(
        &mut timer,
        QueryTiming::Immediate,
        || deliver_current(&AtomicU64::new(1), 1, &tx, 42),
        |_| panic!("unexpected delay"),
    );
    assert!(timer.is_none());
    assert_eq!(rx.try_recv(), Ok(42));
}

#[::core::prelude::v1::test]
fn snapshot_refresh_uses_current_input_and_skips_clipboard() {
    let input = String::from("file report");
    assert!(matches!(
        index_query(false, &input, Mode::All, false),
        Some(QueryTiming::Debounced)
    ));
    assert_eq!(parse(&input, Mode::All), (Mode::Files, "report"));
    assert!(index_query(true, "cb hello", Mode::All, false).is_none());
    assert!(index_query(false, &input, Mode::All, true).is_none());
    assert!(matches!(
        index_query(true, &input, Mode::All, false),
        Some(QueryTiming::Immediate)
    ));
}
