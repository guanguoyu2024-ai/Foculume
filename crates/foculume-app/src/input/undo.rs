use std::{
    collections::VecDeque,
    ops::Range,
    time::{Duration, Instant},
};
pub struct Snapshot {
    pub text: String,
    pub selection: Range<usize>,
    pub reversed: bool,
}
#[derive(PartialEq, Clone, Copy)]
pub enum Kind {
    Insert,
    Delete(bool),
    Atomic,
}
#[derive(Default)]
pub struct History {
    past: VecDeque<Snapshot>,
    future: Vec<Snapshot>,
    last: Option<(Kind, Instant)>,
}
impl History {
    pub fn split(&mut self) {
        self.last = None;
    }
    pub fn record(&mut self, before: Snapshot, kind: Kind, now: Instant) {
        self.future.clear();
        if kind == Kind::Atomic
            || !self.last.is_some_and(|(k, t)| {
                k == kind && now.duration_since(t) < Duration::from_millis(500)
            })
        {
            if self.past.len() == 100 {
                self.past.pop_front();
            }
            self.past.push_back(before);
        }
        self.last = Some((kind, now));
    }
    pub fn undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        self.split();
        let old = self.past.pop_back()?;
        self.future.push(current);
        Some(old)
    }
    pub fn redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        self.split();
        let next = self.future.pop()?;
        self.past.push_back(current);
        Some(next)
    }
}
#[test]
fn capacity_and_exact_merge_deadline() {
    let mut h = History::default();
    let now = Instant::now();
    for i in 0..102 {
        h.record(
            Snapshot {
                text: i.to_string(),
                selection: 0..0,
                reversed: false,
            },
            Kind::Delete(false),
            now + Duration::from_millis(i * 500),
        );
    }
    assert_eq!(h.past.len(), 100);
    assert_eq!(h.past[0].text, "2");
}
