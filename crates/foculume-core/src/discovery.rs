use crate::{Kind, SearchItem};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

pub struct Scope {
    pub roots: Vec<PathBuf>,
    pub depth: usize,
    pub limit: usize,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            roots: [
                dirs::desktop_dir(),
                dirs::download_dir(),
                dirs::document_dir(),
            ]
            .into_iter()
            .flatten()
            .collect(),
            depth: 6,
            limit: 50_000,
        }
    }
}

impl Scope {
    pub fn files(&self) -> Vec<SearchItem> {
        let mut seen = HashSet::new();
        let mut walks: Vec<_> = self
            .roots
            .iter()
            .map(|root| {
                WalkDir::new(root)
                    .follow_root_links(false)
                    .max_depth(self.depth)
                    .into_iter()
                    .filter_entry(|e| {
                        !e.file_type().is_dir()
                            || !matches!(
                                e.file_name().to_str(),
                                Some(
                                    ".git"
                                        | "node_modules"
                                        | "target"
                                        | ".svn"
                                        | ".hg"
                                        | ".cache"
                                        | "__pycache__"
                                        | ".venv"
                                        | "venv"
                                        | "dist"
                                        | "build"
                                        | ".next"
                                        | ".nuxt"
                                        | "coverage"
                                )
                            )
                    })
                    .filter_map(Result::ok)
                    .filter(|e| e.file_type().is_file())
            })
            .collect();
        let mut files = Vec::new();
        // 保留每个迭代器的进度，第二轮只把空闲名额分给仍有文件的根目录。
        let quota = self.limit / walks.len().max(1);
        for budget in [quota, self.limit] {
            for walk in &mut walks {
                let remaining = budget.min(self.limit - files.len());
                files.extend(
                    walk.filter(|e| seen.insert(e.path().to_owned()))
                        .take(remaining)
                        .map(|e| {
                            SearchItem::new(
                                Kind::File,
                                e.file_name().to_string_lossy().into_owned(),
                                e.into_path(),
                            )
                        }),
                );
            }
        }
        files
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Mac,
    Linux,
}
impl Platform {
    pub fn apps(self, roots: &[PathBuf]) -> Vec<SearchItem> {
        let mut seen = HashSet::new();
        let mut apps = Vec::new();
        for root in roots {
            let mut entries = WalkDir::new(root).min_depth(1).into_iter();
            while let Some(Ok(entry)) = entries.by_ref().find(Result::is_ok) {
                let path = entry.path();
                let ext = path
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                let mut title = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                match self {
                    Self::Windows
                        if entry.file_type().is_file() && matches!(ext.as_str(), "lnk" | "exe") =>
                    {
                        // 按用户、公共目录的优先顺序覆盖同一菜单入口，保留不同厂商的同名程序。
                        let Ok(relative) = path.strip_prefix(root) else {
                            continue;
                        };
                        if !seen.insert(relative.to_string_lossy().to_lowercase()) {
                            continue;
                        }
                    }
                    Self::Mac if entry.file_type().is_dir() && ext == "app" => {
                        entries.skip_current_dir()
                    }
                    Self::Linux if entry.file_type().is_file() && ext == "desktop" => {
                        // XDG 按桌面文件 ID 覆盖，用户的 Hidden 条目也必须屏蔽系统同名项。
                        let Ok(relative) = path.strip_prefix(root) else {
                            continue;
                        };
                        if !seen.insert(relative.to_string_lossy().replace(['/', '\\'], "-")) {
                            continue;
                        }
                        let Some(name) = desktop_name(path) else {
                            continue;
                        };
                        title = name;
                    }
                    _ => continue,
                }
                if self != Self::Mac || seen.insert(title.to_lowercase()) {
                    apps.push(SearchItem::new(Kind::App, title, path.into()));
                }
            }
        }
        apps
    }
}

fn desktop_name(path: &Path) -> Option<String> {
    let data = std::fs::read_to_string(path).ok()?;
    let mut fields = std::collections::HashMap::new();
    for line in data
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
    {
        if let Some((k, v)) = line.split_once('=') {
            fields.insert(k.trim(), v.trim());
        }
    }
    if fields.get("Type") != Some(&"Application")
        || ["Hidden", "NoDisplay"]
            .iter()
            .any(|k| fields.get(k) == Some(&"true"))
        || (fields.get("Exec").is_none_or(|v| v.is_empty())
            && fields.get("DBusActivatable") != Some(&"true"))
    {
        return None;
    }
    fields
        .get("Name")
        .filter(|name| !name.is_empty())
        .map(|name| name.to_string())
}

impl Platform {
    pub fn roots(self) -> Vec<PathBuf> {
        match self {
            Self::Windows => ["APPDATA", "ProgramData"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(|root| {
                    PathBuf::from(root)
                        .join("Microsoft")
                        .join("Windows")
                        .join("Start Menu")
                        .join("Programs")
                })
                .collect(),
            Self::Mac => dirs::home_dir()
                .map(|p| p.join("Applications"))
                .into_iter()
                .chain([
                    PathBuf::from("/Applications"),
                    PathBuf::from("/System/Applications"),
                ])
                .collect(),
            Self::Linux => {
                let data = std::env::var_os("XDG_DATA_DIRS")
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
                dirs::data_dir()
                    .into_iter()
                    .chain(std::env::split_paths(&data).filter(|p| p.is_absolute()))
                    .map(|p| p.join("applications"))
                    .collect()
            }
        }
    }
}

#[test]
fn packages_merge_by_id() {
    let mut apps = vec![SearchItem::new(Kind::App, "Tool".into(), "Tool.lnk".into())];
    merge_packages(
        &mut apps,
        [
            ("Tool", "Vendor_123!App"),
            ("Tool", "vendor_123!app"),
            ("Tool", "Vendor_123!Other"),
            ("Tool", "desktop"),
        ],
    );
    assert_eq!(apps.len(), 3);
    assert_ne!(apps[1].id, apps[2].id);
    crate::launch_with(&apps[1], |a| {
        assert_eq!(a, crate::OpenAction::Package("Vendor_123!App".into()));
        Ok(())
    })
    .unwrap();
    assert_eq!(
        crate::Launcher::reveal(&crate::SystemLauncher, &apps[1])
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::Unsupported
    );
}

#[cfg(any(windows, test))]
fn merge_packages<'a>(
    apps: &mut Vec<SearchItem>,
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) {
    let mut seen = HashSet::new();
    for (name, id) in entries {
        if name.trim().is_empty()
            || !crate::launch::is_valid_aumid(id)
            || !seen.insert(id.to_ascii_lowercase())
        {
            continue;
        }
        // 虚拟标识使用 Windows 实体文件名无法包含的命名空间，沿用使用记录的路径键。
        apps.push(SearchItem {
            id: format!("aumid:{}", id.to_ascii_lowercase()).into(),
            title: name.into(),
            subtitle: id.into(),
            kind: Kind::App,
            launch_target: crate::LaunchTarget::Package(id.into()),
        });
    }
}

#[cfg(any(windows, test))]
fn bounded_packages(
    timeout: std::time::Duration,
    enumerate: impl FnOnce() -> Vec<SearchItem> + Send + 'static,
) -> Vec<SearchItem> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(enumerate());
    });
    rx.recv_timeout(timeout).unwrap_or_default()
}

#[cfg(windows)]
pub(super) fn packages() -> Vec<SearchItem> {
    // Shell 扩展可能挂起，独立 STA 不占用界面线程，调用方只等待有限时间。
    bounded_packages(std::time::Duration::from_secs(3), || {
        enumerate_packages().unwrap_or_default()
    })
}

#[cfg(windows)]
fn enumerate_packages() -> windows::core::Result<Vec<SearchItem>> {
    use windows::{
        Win32::{
            Storage::EnhancedStorage::PKEY_AppUserModel_ID,
            System::Com::{
                COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            },
            UI::Shell::{
                BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2,
                KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN_NORMALDISPLAY,
            },
        },
        core::{Interface, PWSTR},
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    unsafe fn take_string(value: PWSTR) -> Option<String> {
        // 两个 Shell 接口均转交 CoTaskMem 所有权，转换失败也需释放。
        if value.is_null() {
            return None;
        }
        unsafe {
            let text = value.to_string().ok();
            CoTaskMemFree(Some(value.0.cast()));
            text
        }
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apartment = Apartment;
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let entries: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let mut rows = Vec::new();
        loop {
            let mut slot = [None];
            entries.Next(&mut slot, None)?;
            let [Some(item)] = slot else { break };
            let Ok(item) = item.cast::<IShellItem2>() else {
                continue;
            };
            if let Ok(raw) = item.GetString(&PKEY_AppUserModel_ID)
                && let Some(id) = take_string(raw)
                && crate::launch::is_valid_aumid(&id)
                && let Ok(raw) = item.GetDisplayName(SIGDN_NORMALDISPLAY)
                && let Some(name) = take_string(raw)
            {
                rows.push((name, id));
            }
        }
        let mut apps = Vec::new();
        merge_packages(
            &mut apps,
            rows.iter().map(|(name, id)| (name.as_str(), id.as_str())),
        );
        Ok(apps)
    }
}

#[test]
fn hung_enumeration_times_out() {
    use std::time::Duration;
    let (tx, rx) = std::sync::mpsc::channel();
    let items = bounded_packages(Duration::from_millis(20), move || {
        let _ = rx.recv_timeout(Duration::from_secs(2));
        vec![SearchItem::new(Kind::App, "late".into(), "late".into())]
    });
    assert!(items.is_empty());
    tx.send(()).unwrap();
}
#[test]
fn corrupt_rows_do_not_hide_valid_packages() {
    let mut items = vec![];
    merge_packages(&mut items, [("  ", "a!b"), ("bad", " "), ("Valid", "a!b")]);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Valid");
}
#[test]
fn invalid_ids_are_rejected_before_launch() {
    use crate::{LaunchTarget, Launcher, SystemLauncher};
    for id in [
        "a!b,c",
        "a!b c",
        "a!\"b",
        "a!b\u{7f}",
        "a!..b",
        "!b",
        "a!",
        "a:b!c",
        "a/b!c",
        "a\\b!c",
        "a!b!c",
    ] {
        let mut items = vec![];
        merge_packages(&mut items, [("Invalid", id)]);
        assert!(items.is_empty(), "{id:?}");
        let mut item = SearchItem::new(Kind::App, "Invalid".into(), PathBuf::new());
        item.launch_target = LaunchTarget::Package(id.into());
        assert_eq!(
            SystemLauncher.launch(&item).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
}

#[test]
fn roots_share_quota_and_reuse_spare_capacity() {
    let dir = tempfile::tempdir().unwrap();
    let roots: Vec<_> = ["large", "downloads", "empty"]
        .map(|s| dir.path().join(s))
        .into();
    for root in &roots {
        std::fs::create_dir(root).unwrap();
    }
    for n in 0..20 {
        std::fs::write(roots[0].join(n.to_string()), []).unwrap();
    }
    let wanted = roots[1].join("recent");
    std::fs::write(&wanted, []).unwrap();
    let files = Scope {
        roots,
        depth: 2,
        limit: 6,
    }
    .files();
    assert_eq!(files.len(), 6);
    assert!(files.iter().any(|i| i.id == wanted));
}

#[test]
fn filters_noise_directories_only() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        ".cache",
        "__pycache__",
        ".venv",
        "venv",
        "dist",
        "build",
        ".next",
        ".nuxt",
        "coverage",
    ] {
        let sub = dir.path().join(name);
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("noise"), []).unwrap();
    }
    std::fs::write(dir.path().join("keep"), []).unwrap();
    let files = Scope {
        roots: vec![dir.path().into()],
        depth: 2,
        limit: 50,
    }
    .files();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].title, "keep");
}
