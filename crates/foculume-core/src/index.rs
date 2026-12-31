use crate::{Kind, Platform, Scope, SearchItem};
use nucleo_matcher::{
    Matcher, Utf32String,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{cmp::Reverse, sync::Arc};
use std::{collections::HashSet, path::PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    All,
    Apps,
    Documents,
    Files,
}
impl Mode {
    fn accepts(self, item: &SearchItem) -> bool {
        match self {
            Self::All => true,
            Self::Apps => item.kind == Kind::App,
            Self::Files => item.kind == Kind::File,
            Self::Documents => {
                item.kind == Kind::File
                    && item
                        .id
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| {
                            matches!(
                                e.to_ascii_lowercase().as_str(),
                                "pdf"
                                    | "doc"
                                    | "docx"
                                    | "xls"
                                    | "xlsx"
                                    | "ppt"
                                    | "pptx"
                                    | "md"
                                    | "txt"
                                    | "rtf"
                                    | "csv"
                                    | "odt"
                                    | "ods"
                                    | "odp"
                            )
                        })
            }
        }
    }
}
struct Candidate {
    item: SearchItem,
    title: Utf32String,
    path: Utf32String,
}

#[derive(Clone)]
pub struct Index(Arc<std::sync::RwLock<Arc<Vec<Candidate>>>>);

impl Index {
    pub fn new(items: Vec<SearchItem>) -> Self {
        Self(Arc::new(std::sync::RwLock::new(Self::prepare(items))))
    }
    fn prepare(items: Vec<SearchItem>) -> Arc<Vec<Candidate>> {
        Arc::new(
            items
                .into_iter()
                .map(|item| Candidate {
                    title: item.title.as_str().into(),
                    path: item.subtitle.as_str().into(),
                    item,
                })
                .collect(),
        )
    }
    pub fn rebuild(&self, build: impl FnOnce() -> Vec<SearchItem>) {
        // 遍历、预处理及旧快照释放都放在写锁之外，读者只需短暂持锁克隆 Arc。
        let next = Self::prepare(build());
        let old = std::mem::replace(&mut *self.0.write().unwrap(), next);
        drop(old);
    }
    pub fn top(&self, query: &str) -> Vec<SearchItem> {
        self.search(query, 20)
    }
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchItem> {
        self.ranked(query, limit, &crate::Usage::default(), 0)
            .into_iter()
            .map(|r| r.0)
            .collect()
    }
    pub fn ranked(
        &self,
        query: &str,
        limit: usize,
        usage: &crate::Usage,
        now: u64,
    ) -> Vec<(SearchItem, Vec<std::ops::Range<usize>>)> {
        self.filtered(query, limit, usage, now, Mode::All, || false)
    }
    pub fn filtered(
        &self,
        query: &str,
        limit: usize,
        usage: &crate::Usage,
        now: u64,
        mode: Mode,
        mut cancelled: impl FnMut() -> bool,
    ) -> Vec<(SearchItem, Vec<std::ops::Range<usize>>)> {
        use unicode_segmentation::UnicodeSegmentation;
        if limit == 0 {
            return Vec::new();
        }
        let snapshot = self.0.read().unwrap().clone();
        let needle = query.trim();
        let pattern = Pattern::new(
            needle,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let prefix = Pattern::new(
            needle,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Prefix,
        );
        let mut matcher = Matcher::default();
        let mut hits = Vec::new();
        for (i, c) in snapshot.iter().enumerate() {
            if i % 128 == 0 && cancelled() {
                return vec![];
            }
            if !mode.accepts(&c.item) {
                continue;
            }
            let title = c.title.slice(..);
            let rank = if needle.is_empty() {
                0
            } else if let Some(score) = pattern.score(title, &mut matcher) {
                500 + score + 200 * u32::from(prefix.score(title, &mut matcher).is_some())
            } else if let Some(score) = pattern.score(c.path.slice(..), &mut matcher) {
                score
            } else {
                continue;
            };
            let weight = (rank, usage.score(&c.item.id, now), c.item.kind == Kind::App);
            hits.push((Reverse(weight), &c.item.title, &c.item.id, i));
        }
        // 只对前 N 项排序，路径作同分决胜项，避免目录遍历顺序改变高亮结果。
        if hits.len() > limit {
            hits.select_nth_unstable(limit);
            hits.truncate(limit);
        }
        hits.sort_unstable();
        hits.into_iter()
            .map(|(_, _, _, i)| {
                let c = &snapshot[i];
                let mut indices = vec![];
                // nucleo 按字素计数，GPUI 需要原始字符串上的字节区间。
                let ranges = if !needle.is_empty()
                    && pattern
                        .indices(c.title.slice(..), &mut matcher, &mut indices)
                        .is_some()
                {
                    indices.sort_unstable();
                    indices.dedup();
                    c.item
                        .title
                        .grapheme_indices(true)
                        .enumerate()
                        .filter_map(|(j, (start, g))| {
                            indices
                                .binary_search(&(j as u32))
                                .is_ok()
                                .then_some(start..start + g.len())
                        })
                        .collect()
                } else {
                    vec![]
                };
                (c.item.clone(), ranges)
            })
            .collect()
    }
}

impl Index {
    pub fn scan(platform: Platform, applications: &[PathBuf], scope: &Scope) -> Self {
        Self::with_files(platform.apps(applications), scope)
    }
    fn with_files(mut items: Vec<SearchItem>, scope: &Scope) -> Self {
        let index = Self::new(Vec::new());
        index.rebuild(|| {
            let apps: HashSet<_> = items.iter().map(|i| i.id.clone()).collect();
            items.extend(scope.files().into_iter().filter(|f| !apps.contains(&f.id)));
            items
        });
        index
    }
    pub fn system() -> Self {
        let platform = if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::Mac
        } else {
            Platform::Linux
        };
        let items = platform.apps(&platform.roots());
        #[cfg(windows)]
        let items = crate::discovery::packages(items);
        Self::with_files(items, &Scope::default())
    }
}

#[test]
fn categories_and_cancellation() {
    let app = SearchItem::new(Kind::App, "a".into(), "a.pdf".into());
    let doc = SearchItem::new(Kind::File, "b".into(), "b.PDF".into());
    let mut items = vec![app; 300];
    items.push(doc);
    let index = Index::new(items);
    let run = |mode| index.filtered("", 1, &crate::Usage::default(), 0, mode, || false);
    assert_eq!(run(Mode::Documents)[0].0.title, "b");
    assert_eq!(run(Mode::Files)[0].0.title, "b");
    assert_eq!(run(Mode::Apps)[0].0.title, "a");
    let mut polls = 0;
    assert!(
        index
            .filtered("", 1, &crate::Usage::default(), 0, Mode::All, || {
                polls += 1;
                polls == 2
            })
            .is_empty()
    );
    assert_eq!(polls, 2);
}
