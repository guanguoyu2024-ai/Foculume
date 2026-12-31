use std::{sync::mpsc, time::Duration};

pub type Write = (String, async_channel::Sender<Result<(), String>>);

pub fn start() -> (mpsc::Sender<Write>, async_channel::Receiver<String>) {
    let (tx, rx) = mpsc::channel::<Write>();
    let (events, changes) = async_channel::bounded(8);
    // X11 需要持续持有剪贴板所有权，且系统访问可能阻塞，统一在专用线程串行读写。
    std::thread::spawn(move || {
        let mut clipboard: Option<arboard::Clipboard> = None;
        let mut last = None;
        loop {
            #[cfg(not(windows))]
            if clipboard.is_none() {
                clipboard = arboard::Clipboard::new().ok();
            }
            // Windows 读取直接使用系统接口，不受写入端初始化失败影响。
            if let Some(text) = sample(clipboard.as_mut()) {
                if text.len() > 65536 {
                    last = None;
                } else if last.as_ref() != Some(&text) && events.try_send(text.clone()).is_ok() {
                    last = Some(text);
                }
            }
            match rx.recv_timeout(Duration::from_millis(500)) {
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Ok((text, reply)) => {
                    if clipboard.is_none() {
                        clipboard = arboard::Clipboard::new().ok();
                    }
                    let result = clipboard
                        .as_mut()
                        .ok_or_else(|| "剪贴板不可用".to_string())
                        .and_then(|cb| cb.set_text(text.clone()).map_err(|e| e.to_string()));
                    if result.is_ok()
                        && text.len() <= 65536
                        && events.try_send(text.clone()).is_ok()
                    {
                        last = Some(text);
                    }
                    let _ = reply.try_send(result);
                }
            }
        }
    });
    (tx, changes)
}

#[cfg(not(windows))]
fn sample(cb: Option<&mut arboard::Clipboard>) -> Option<String> {
    cb?.get_text().ok()
}

#[cfg(windows)]
fn sample(_: Option<&mut arboard::Clipboard>) -> Option<String> {
    use clipboard_win::{Clipboard, Unicode, formats::CF_UNICODETEXT, register_format, seq_num};
    use windows::Win32::System::DataExchange::GetPriorityClipboardFormat;
    let excluded = register_format("ExcludeClipboardContentFromMonitorProcessing")?;
    // 保持同一次打开，防止检查与读取之间被替换。延迟渲染也可能改变内容，因此读取后复核。
    let _guard = Clipboard::new_attempts(5).ok()?;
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
