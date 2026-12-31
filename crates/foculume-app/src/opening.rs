use std::io;

#[derive(Default)]
pub(super) struct Opening {
    generation: u64,
    active: bool,
}
impl Opening {
    pub fn current(&self, id: u64) -> bool {
        self.active && self.generation == id
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn invalidate(&mut self) {
        // 操作系统可能仍在处理旧启动请求，新查询无需等待它结束。
        self.generation = self.generation.wrapping_add(1);
        self.active = false;
    }
    pub fn begin(&mut self) -> Option<u64> {
        if self.active {
            return None;
        }
        self.active = true;
        Some(self.generation)
    }
    pub fn finish(&mut self, id: u64, result: io::Result<()>) -> Option<io::Result<()>> {
        if !self.current(id) {
            return None;
        }
        self.invalidate();
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::Opening;
    use foculume_core::{Kind, Launcher, SearchItem};
    use std::{io, sync::mpsc};

    struct Delayed(mpsc::Receiver<io::Result<()>>);
    impl Launcher for Delayed {
        fn launch(&self, _: &SearchItem) -> io::Result<()> {
            self.0.recv().unwrap()
        }
    }

    fn check_stale(result: io::Result<()>) {
        let mut state = Opening::default();
        let old = state.begin().unwrap();
        assert!(state.begin().is_none());
        let (tx, rx) = mpsc::channel();
        let delayed = Delayed(rx);
        let task = std::thread::spawn(move || {
            delayed.launch(&SearchItem::new(Kind::App, "A".into(), "A".into()))
        });
        state.invalidate();
        let current = state.begin().expect("新会话可以直接启动 B");
        tx.send(result).unwrap();
        assert!(state.finish(old, task.join().unwrap()).is_none());
        assert!(state.active());
        assert!(state.finish(current, Ok(())).unwrap().is_ok());
        assert!(!state.active());
    }
    #[test]
    fn stale_success_cannot_hide_new_search() {
        check_stale(Ok(()));
    }
    #[test]
    fn stale_error_cannot_pollute_new_search() {
        check_stale(Err(io::Error::other("A")));
    }

    #[test]
    fn current_failure_allows_retry() {
        let mut state = Opening::default();
        let id = state.begin().unwrap();
        assert!(
            state
                .finish(id, Err(io::Error::other("B")))
                .unwrap()
                .is_err()
        );
        assert!(state.begin().is_some());
    }
}
