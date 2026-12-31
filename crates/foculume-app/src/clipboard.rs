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
            } else if let Ok(text) = cb.get_text() {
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
