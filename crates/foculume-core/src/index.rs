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
        Self::from_items(items, &[])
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
        let mut by_id = HashMap::with_capacity(items.len());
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
        self.replace(build(), &[]);
    }
    pub fn replace(&self, items: Vec<SearchItem>, roots: &[PathBuf]) {
        // 遍历、预处理及旧快照释放都放在写锁之外，读者只需短暂持锁克隆 Arc。
        let next = Self::prepare(items, roots);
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
        let items = Self::merge_files(platform.apps(applications), scope.files());
        Self::from_items(items, &scope.roots)
    }
    pub fn from_items(items: Vec<SearchItem>, roots: &[PathBuf]) -> Self {
        Self(Arc::new(std::sync::RwLock::new(Self::prepare(
            items, roots,
        ))))
    }
    fn merge_files(mut items: Vec<SearchItem>, files: Vec<SearchItem>) -> Vec<SearchItem> {
        let apps: HashSet<_> = items.iter().map(|i| i.id.clone()).collect();
        items.extend(files.into_iter().filter(|f| !apps.contains(&f.id)));
        items
    }
    fn desktop_apps() -> Vec<SearchItem> {
        let platform = if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::Mac
        } else {
            Platform::Linux
        };
        platform.apps(&platform.roots())
    }
    pub fn system() -> Self {
        let mut items = Self::desktop_apps();
        #[cfg(windows)]
        items.extend(crate::discovery::packages());
        let scope = Scope::default();
        items = Self::merge_files(items, scope.files());
        Self::from_items(items, &scope.roots)
    }
    /// 在后台线程调用。每次发布同一个共享索引，最后一次通知后再写缓存。
    pub fn progressive(publish: impl FnMut(Self)) {
        #[cfg(windows)]
        let packages = crate::discovery::packages;
        #[cfg(not(windows))]
        let packages = Vec::new;
        Self::load_stages(
            crate::cache::path().as_deref(),
            Scope::default,
            Self::desktop_apps,
            packages,
            publish,
        );
    }
    fn load_stages(
        path: Option<&std::path::Path>,
        scope: impl FnOnce() -> Scope,
        desktop: impl FnOnce() -> Vec<SearchItem>,
        packages: impl FnOnce() -> Vec<SearchItem>,
        mut publish: impl FnMut(Self),
    ) {
        let cached = path.and_then(crate::cache::load);
        let warm = cached.is_some();
        let index = if let Some((roots, items)) = cached {
            let index = Self::from_items(items, &roots);
            publish(index.clone());
            index
        } else {
            Self::new(Vec::new())
        };
        let mut apps = desktop();
        if !warm {
            index.replace(apps.clone(), &[]);
            publish(index.clone());
        }
        let scope = scope();
        // 文件扫描与 Shell 枚举并行，热启动期间一直保留完整旧快照。
        let files = std::thread::scope(|threads| {
            let files = threads.spawn(|| scope.files());
            let packages = packages();
            if !packages.is_empty() {
                apps.extend(packages);
                if !warm {
                    index.replace(apps.clone(), &[]);
                    publish(index.clone());
                }
            }
            files.join().unwrap()
        });
        apps = Self::merge_files(apps, files);
        index.replace(apps, &scope.roots);
        publish(index.clone());
        if let Some(path) = path {
            let snapshot = index.0.read().unwrap().clone();
            if let Err(err) =
                crate::cache::save(path, &scope.roots, snapshot.entries.iter().map(|c| &c.item))
            {
                eprintln!("无法保存索引缓存：{err}");
            }
        }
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

#[test]
fn replacement_keeps_exact_root_matching_for_all_readers() {
    let index = Index::new(vec![SearchItem::new(Kind::App, "old".into(), "old".into())]);
    let reader = index.clone();
    index.replace(
        vec![SearchItem::new(
            Kind::File,
            "x".into(),
            "Downloads/x".into(),
        )],
        &["Downloads".into(), "Desktop".into()],
    );
    assert!(reader.top("old").is_empty());
    assert!(reader.top("down").is_empty());
    assert_eq!(reader.top("downloads")[0].title, "x");
}

#[test]
fn warm_refresh_never_publishes_partial_results() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let scope = || Scope {
        roots: vec![],
        depth: 1,
        limit: 10,
    };
    let run = |name: &str| {
        let mut published = Vec::new();
        Index::load_stages(
            Some(&cache),
            scope,
            || vec![SearchItem::new(Kind::App, name.into(), name.into())],
            || vec![SearchItem::new(Kind::App, "package".into(), "pkg".into())],
            |index| {
                published.push(
                    index
                        .top("")
                        .into_iter()
                        .map(|i| i.title)
                        .collect::<Vec<_>>(),
                )
            },
        );
        published
    };
    assert_eq!(
        run("first"),
        [
            vec!["first"],
            vec!["first", "package"],
            vec!["first", "package"]
        ]
    );
    assert_eq!(
        run("next"),
        [vec!["first", "package"], vec!["next", "package"]]
    );
}
