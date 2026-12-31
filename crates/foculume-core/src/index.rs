use crate::{Kind, Platform, Scope, SearchItem};
use nucleo_matcher::{
    Matcher, Utf32String,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    sync::Arc,
};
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
    root: Option<usize>,
}

thread_local! { static MATCHER: RefCell<Matcher> = RefCell::new(Matcher::default()); }
struct Snapshot {
    entries: Vec<Candidate>,
    root_names: Vec<String>,
    by_id: HashMap<PathBuf, usize>,
    order: [Vec<usize>; 4],
}
#[derive(Clone)]
pub struct Index(Arc<std::sync::RwLock<Arc<Snapshot>>>);

fn offer<T: Ord>(heap: &mut BinaryHeap<T>, value: T, limit: usize) {
    if heap.len() < limit {
        heap.push(value);
    } else if let Some(mut worst) = heap.peek_mut()
        && value < *worst
    {
        *worst = value;
    }
}

impl Index {
    pub fn new(items: Vec<SearchItem>) -> Self {
        Self(Arc::new(std::sync::RwLock::new(Self::prepare(items, &[]))))
    }
    fn prepare(mut items: Vec<SearchItem>, roots: &[PathBuf]) -> Arc<Snapshot> {
        // 下标即空查询的稳定顺序，同分时不再逐组件比较路径。
        items.sort_unstable_by(|a, b| {
            (a.kind != Kind::App, &a.title, &a.subtitle).cmp(&(
                b.kind != Kind::App,
                &b.title,
                &b.subtitle,
            ))
        });
        // 外部构造和重建的索引没有 Scope，至少两个文件共享父目录时才推断根。
        let mut files = items.iter().filter(|item| item.kind == Kind::File);
        let common = if roots.is_empty()
            && let (Some(first), Some(second)) = (files.next(), files.next())
        {
            first
                .id
                .ancestors()
                .skip(1)
                .find(|root| {
                    second.id.starts_with(root)
                        && files.clone().all(|file| file.id.starts_with(root))
                })
                .map(PathBuf::from)
        } else {
            None
        };
        let roots: Vec<_> = roots.iter().chain(common.iter()).collect();
        let root_names = roots
            .iter()
            .map(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase()
            })
            .collect();
        let mut order: [Vec<usize>; 4] = Default::default();
        let mut by_id = HashMap::new();
        let entries = items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                by_id.insert(item.id.clone(), i);
                for mode in [Mode::All, Mode::Apps, Mode::Files, Mode::Documents] {
                    if mode.accepts(&item) {
                        order[mode as usize].push(i);
                    }
                }
                let relative = roots
                    .iter()
                    .enumerate()
                    .find_map(|(i, root)| item.id.strip_prefix(root).ok().map(|path| (i, path)));
                let path = relative
                    .map(|(_, p)| Utf32String::from(p.to_string_lossy().as_ref()))
                    .unwrap_or_else(|| item.subtitle.as_str().into());
                Candidate {
                    root: relative.map(|(i, _)| i),
                    title: item.title.as_str().into(),
                    path,
                    item,
                }
            })
            .collect();
        Arc::new(Snapshot {
            root_names,
            entries,
            by_id,
            order,
        })
    }
    pub fn rebuild(&self, build: impl FnOnce() -> Vec<SearchItem>) {
        // 遍历、预处理及旧快照释放都放在写锁之外，读者只需短暂持锁克隆 Arc。
        let next = Self::prepare(build(), &[]);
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
        let order = &snapshot.order[mode as usize];
        let capacity = limit.min(order.len());
        if cancelled() || capacity == 0 {
            return vec![];
        }
        if needle.is_empty() {
            // 只有正分记录能越过预排队列，缺失和已衰减到零的记录不参与提升。
            let mut boosted = BinaryHeap::with_capacity(capacity);
            for (j, id) in usage.ids().enumerate() {
                if j % 128 == 0 && cancelled() {
                    return vec![];
                }
                if let Some(&i) = snapshot.by_id.get(id)
                    && mode.accepts(&snapshot.entries[i].item)
                {
                    let score = usage.score(id, now);
                    if score > 0 {
                        offer(&mut boosted, (Reverse(score), i), capacity);
                    }
                }
            }
            let mut result = Vec::with_capacity(capacity);
            for i in boosted.into_sorted_vec().into_iter().map(|(_, i)| i).chain(
                order
                    .iter()
                    .copied()
                    .filter(|&i| usage.score(&snapshot.entries[i].item.id, now) == 0),
            ) {
                if cancelled() {
                    return vec![];
                }
                result.push((snapshot.entries[i].item.clone(), vec![]));
                if result.len() == capacity {
                    break;
                }
            }
            return result;
        }
        let match_path = needle.chars().nth(1).is_some();
        // 完整根目录名仍可用于查找，短前缀不应命中整个目录。
        let lower = needle.to_lowercase();
        MATCHER.with_borrow_mut(|matcher| {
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
            let mut hits = BinaryHeap::with_capacity(capacity);
            for (j, &i) in order.iter().enumerate() {
                if j % 128 == 0 && cancelled() {
                    return vec![];
                }
                let c = &snapshot.entries[i];
                let title = c.title.slice(..);
                let rank = if let Some(score) = pattern.score(title, matcher) {
                    500 + score + 200 * u32::from(prefix.score(title, matcher).is_some())
                } else if (match_path || c.path.len() == 1)
                    && let Some(score) = pattern.score(c.path.slice(..), matcher)
                {
                    score
                } else if c.root.is_some_and(|i| snapshot.root_names[i] == lower) {
                    1
                } else {
                    continue;
                };
                let weight = (rank, usage.score(&c.item.id, now), c.item.kind == Kind::App);
                offer(
                    &mut hits,
                    (Reverse(weight), &c.item.title, &c.item.subtitle, i),
                    capacity,
                );
            }
            if cancelled() {
                return vec![];
            }
            hits.into_sorted_vec()
                .into_iter()
                .map(|(_, _, _, i)| {
                    let c = &snapshot.entries[i];
                    let mut indices = vec![];
                    // nucleo 按字素计数，GPUI 需要原始字符串上的字节区间。
                    let ranges = if pattern
                        .indices(c.title.slice(..), matcher, &mut indices)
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
        })
    }
}

impl Index {
    pub fn scan(platform: Platform, applications: &[PathBuf], scope: &Scope) -> Self {
        Self::with_files(platform.apps(applications), scope)
    }
    fn with_files(mut items: Vec<SearchItem>, scope: &Scope) -> Self {
        let apps: HashSet<_> = items.iter().map(|i| i.id.clone()).collect();
        items.extend(scope.files().into_iter().filter(|f| !apps.contains(&f.id)));
        Self(Arc::new(std::sync::RwLock::new(Self::prepare(
            items,
            &scope.roots,
        ))))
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

#[test]
fn empty_search_skips_unused_candidates_and_short_terms_ignore_roots() {
    let items = (0..4096)
        .map(|n| {
            SearchItem::new(
                Kind::File,
                format!("x{n}"),
                format!("Documents/team/x{n}").into(),
            )
        })
        .collect();
    let index = Index::new(items);
    let mut usage = crate::Usage::default();
    usage
        .record(std::path::Path::new("Documents/team/x999"), 10)
        .unwrap();
    let mut polls = 0;
    let hits = index.filtered("", 2, &usage, 10, Mode::Files, || {
        polls += 1;
        false
    });
    assert_eq!(hits[0].0.title, "x999");
    assert_eq!(hits[1].0.title, "x0");
    assert!(polls < 10);
    assert!(index.top("d").is_empty());
    assert!(index.top("do").is_empty());
}
