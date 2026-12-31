#![cfg_attr(windows, windows_subsystem = "windows")]

mod clipboard;
mod input;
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

struct Panel {
    focus: FocusHandle,
    input: input::Input,
    results: Vec<Row>,
    usage: Arc<Usage>,
    launches: mpsc::Sender<(std::path::PathBuf, u64)>,
    history: History,
    writes: std::sync::mpsc::Sender<clipboard::Write>,
    selected: Option<usize>,
    manual_selection: bool,
    index: Option<Index>,
    pending: Option<Task<()>>,
    opening: opening::Opening,
    error: Option<String>,
    shortcut: bool,
}

impl Panel {
    fn search(&mut self, cx: &mut Context<Self>) {
        self.opening.invalidate();
        self.selected = Some(0);
        self.manual_selection = false;
        self.error = None;
        self.results.clear();
        cx.notify();
        self.query(cx);
    }

    fn query(&mut self, cx: &mut Context<Self>) {
        let index = self.index.clone();
        let query = self.input.text.clone();
        let usage = self.usage.clone();
        let history = query.starts_with("cb ").then(|| self.history.clone());
        // 每次替换任务都会取消旧响应，避免慢查询覆盖新输入。
        self.pending = Some(cx.spawn(async move |panel, cx| {
            let results = cx
                .background_executor()
                .spawn(async move {
                    if let Some(history) = history {
                        return history
                            .search(&query[3..])
                            .into_iter()
                            .map(|s| Row::copy("剪贴板", preview(s), s.into()))
                            .collect::<Vec<_>>();
                    }
                    let mut rows = Vec::new();
                    if let Some(value) = calculate(&query) {
                        rows.push(Row::copy("计算", format!("= {value}"), value));
                    }
                    if let Some(index) = index {
                        rows.extend(index.ranked(&query, 20, &usage, now()).into_iter().map(
                            |(item, ranges)| Row {
                                label: if item.kind == Kind::App {
                                    "应用"
                                } else {
                                    "文件"
                                },
                                title: item.title.clone(),
                                subtitle: item.subtitle.clone(),
                                ranges,
                                action: Action::Open(item),
                            },
                        ));
                    }
                    rows
                })
                .await;
            let _ = panel.update(cx, |panel, cx| {
                // 排序期间仍可操作方向键，必须按回调执行时的选择重新定位。
                panel.selected = selection_after_query(
                    &panel.results,
                    panel.selected,
                    &results,
                    panel.manual_selection,
                );
                panel.results = results;
                cx.notify();
            });
        }));
    }

    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input = Default::default();
        self.search(cx);
        // 热键冲突时保留任务栏恢复入口。
        if !self.shortcut {
            window.minimize_window();
            return;
        }
        #[cfg(target_os = "macos")]
        cx.hide();
        #[cfg(target_os = "windows")]
        if !show_native(window, false) {
            window.minimize_window();
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        window.minimize_window();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.marked.is_some() {
            return;
        }
        match event.keystroke.key.as_str() {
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
            "backspace" => {
                self.input.backspace();
                self.search(cx);
            }
            "escape" if self.input.text.is_empty() => self.hide(window, cx),
            "escape" => {
                self.input = Default::default();
                self.search(cx);
            }
            "enter" if !event.is_held => {
                let Some(item) = selected_row(
                    &self.results,
                    self.selected,
                    self.input.text.starts_with("cb ").then_some(&self.history),
                )
                .cloned() else {
                    return;
                };
                let reveal = event.keystroke.modifiers.control
                    || (cfg!(target_os = "macos") && event.keystroke.modifiers.platform);
                if reveal && matches!(item.action, Action::Copy(_)) {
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
                            Ok(()) => panel.hide(window, cx),
                            Err(e) => {
                                panel.error = Some(format!(
                                    "{} · {e}",
                                    if copying {
                                        "复制失败"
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
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindowAsync};
    let Some(hwnd) = native_handle(window) else {
        return false;
    };
    // GPUI 0.2.2 在 Windows 的 App::hide 为空实现，关闭最后一个窗口则会退出消息循环。
    // HWND 来自当前仍存活的窗口，仅在 UI 线程发出异步显示请求。
    unsafe { ShowWindowAsync(hwnd, if visible { SW_SHOW } else { SW_HIDE }).as_bool() }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = if !self.shortcut {
            "Alt+Space 不可用 · 最小化后从任务栏恢复"
        } else {
            "↑ ↓ 选择    Enter 打开或复制    Ctrl/⌘+Enter 定位    cb 搜索剪贴板    Esc 清空"
        };
        let status = if self.index.is_none() {
            "正在建立索引…"
        } else if self.opening.active() {
            "正在打开…"
        } else if self.selected.is_none() {
            "原条目已移除，请用方向键重新选择"
        } else if self.results.is_empty() {
            "未找到匹配项"
        } else {
            ""
        };
        let start = self.selected.unwrap_or_default().saturating_sub(6);
        div()
            .size_full()
            .flex()
            .flex_col()
            .p_3()
            .bg(rgb(0x171b23))
            .text_color(rgb(0xf5f7fa))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .relative()
                    .h(px(54.))
                    .px_3()
                    .flex()
                    .items_center()
                    .text_xl()
                    .overflow_hidden()
                    .child(self.input_element(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .child(self.error.clone().unwrap_or_else(|| status.into()))
                    .children(self.results.iter().enumerate().skip(start).take(7).map(
                        |(i, item)| {
                            let app = item.label == "应用";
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
                                .px_3()
                                .h(px(44.))
                                .rounded_md()
                                .when(Some(i) == self.selected, |d| d.bg(rgb(0x314769)))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(if app { 0x7fe4cd } else { 0xaac6ff }))
                                        .child(item.label),
                                )
                                .child(div().flex_1().truncate().child(
                                    StyledText::new(item.title.clone()).with_highlights(
                                        item.ranges.iter().cloned().map(|r| {
                                            (
                                                r,
                                                HighlightStyle {
                                                    color: Some(rgb(0xffda83).into()),
                                                    ..Default::default()
                                                },
                                            )
                                        }),
                                    ),
                                ))
                                .child(
                                    div()
                                        .max_w(px(300.))
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(0xb4c0d1))
                                        .child(path),
                                )
                        },
                    )),
            )
            .child(div().px_3().text_xs().text_color(rgb(0xb4c0d1)).child(hint))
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
                let focus = cx.focus_handle();
                window.focus(&focus);
                let (writes, changes) = clipboard::start();
                cx.spawn(async move |panel, cx| {
                    while let Ok(text) = changes.recv().await {
                        if panel
                            .update(cx, |panel: &mut Panel, cx| {
                                panel.history.push(&text);
                                if panel.input.text.starts_with("cb ") {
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
                                    && panel.input.text.is_empty()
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
                        if !panel.opening.active() && !panel.input.text.starts_with("cb ") {
                            panel.query(cx);
                        }
                    });
                })
                .detach();
                Panel {
                    focus,
                    usage: Arc::new(Usage::default()),
                    launches,
                    writes,
                    history: History::default(),
                    input: input::Input::default(),
                    results: Vec::new(),
                    selected: Some(0),
                    manual_selection: false,
                    index: None,
                    pending: None,
                    opening: opening::Opening::default(),
                    error: None,
                    shortcut,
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
        if let Ok(manager) = manager {
            let (tx, rx) = async_channel::unbounded();
            GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
                if event.id == key.id() && event.state == HotKeyState::Pressed {
                    let _ = tx.try_send(());
                }
            }));
            cx.spawn(async move |cx| {
                let _manager = manager;
                while rx.recv().await.is_ok() {
                    if handle
                        .update(cx, |panel, window, cx| {
                            if should_hide(window) {
                                panel.hide(window, cx);
                            } else {
                                #[cfg(target_os = "windows")]
                                show_native(window, true);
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
        }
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
