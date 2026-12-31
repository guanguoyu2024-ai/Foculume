use std::{sync::mpsc, time::Duration};

pub type Write = (String, async_channel::Sender<Result<(), String>>);

pub fn start() -> (mpsc::Sender<Write>, async_channel::Receiver<String>) {
    let (tx, rx) = mpsc::channel::<Write>();
    let (events, changes) = async_channel::bounded(8);
    // X11 需要持续持有剪贴板所有权，且系统访问可能阻塞，统一在专用线程串行读写。
    std::thread::spawn(move || {
        let mut clipboard = None;
        let mut last = None;
        loop {
            let request = rx.recv_timeout(Duration::from_millis(500));
            if matches!(request, Err(mpsc::RecvTimeoutError::Disconnected)) {
                break;
            }
            if clipboard.is_none() {
                clipboard = arboard::Clipboard::new().ok();
            }
            let Some(cb) = clipboard.as_mut() else {
                if let Ok((_, reply)) = request {
                    let _ = reply.try_send(Err("剪贴板不可用".into()));
                }
                clipboard = None;
                continue;
            };
            if let Ok((text, reply)) = request {
                let result = cb.set_text(text.clone()).map_err(|e| e.to_string());
                if result.is_ok() {
                    last = Some(text);
                }
                let _ = reply.try_send(result);
            } else if let Some(text) = sample(cb) {
                if text.len() > 65536 {
                    last = None;
                    continue;
                }
                if last.as_ref() != Some(&text) && events.try_send(text.clone()).is_ok() {
                    last = Some(text);
                }
            }
        }
    });
    (tx, changes)
}

#[cfg(not(windows))]
fn sample(cb: &mut arboard::Clipboard) -> Option<String> {
    cb.get_text().ok()
}

#[cfg(windows)]
fn sample(_: &mut arboard::Clipboard) -> Option<String> {
    use clipboard_win::{Clipboard, Unicode, formats::CF_UNICODETEXT, register_format, seq_num};
    use windows::Win32::System::DataExchange::GetPriorityClipboardFormat;
    let excluded = register_format("ExcludeClipboardContentFromMonitorProcessing")?;
    // 保持同一次打开，防止检查与读取之间被替换。延迟渲染也可能改变内容，因此读取后复核。
    let _guard = Clipboard::new().ok()?;
    let sequence = seq_num()?;
    let formats = [excluded.get(), CF_UNICODETEXT];
    checked_sample(
        || {
            if seq_num() != Some(sequence) {
                return 0;
            }
            // 只有明确返回文本格式才放行，排除标记优先，空剪贴板和检查失败都跳过。
            unsafe { GetPriorityClipboardFormat(&formats) }
        },
        || {
            if clipboard_win::size(CF_UNICODETEXT)?.get() > 2 * (65536 + 1) {
                return None;
            }
            clipboard_win::get(Unicode).ok()
        },
    )
}

#[cfg(windows)]
fn checked_sample(
    mut priority: impl FnMut() -> i32,
    read: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let unicode = clipboard_win::formats::CF_UNICODETEXT as i32;
    if priority() != unicode {
        return None;
    }
    let text = read()?;
    (priority() == unicode).then_some(text)
}

#[cfg(all(test, windows))]
#[test]
fn excluded_or_uncertain_samples_never_reach_history() {
    for first in [0, -1, 49152] {
        assert_eq!(checked_sample(|| first, || Some("excluded".into())), None);
    }
    let mut checks = [13, 49152].into_iter();
    assert_eq!(
        checked_sample(|| checks.next().unwrap(), || Some("changed".into())),
        None
    );
    assert_eq!(checked_sample(|| 13, || None), None);
    assert_eq!(
        checked_sample(|| 13, || Some("ok".into())),
        Some("ok".into())
    );
}
