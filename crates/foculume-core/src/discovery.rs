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
                dirs::document_dir(),
                dirs::download_dir(),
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
        self.roots
            .iter()
            .flat_map(|root| {
                WalkDir::new(root)
                    .follow_root_links(false)
                    .max_depth(self.depth)
                    .into_iter()
                    .filter_entry(|e| {
                        !e.file_type().is_dir()
                            || !matches!(
                                e.file_name().to_str(),
                                Some(".git" | "node_modules" | "target" | ".svn" | ".hg")
                            )
                    })
                    .filter_map(Result::ok)
            })
            .filter(|e| e.file_type().is_file() && seen.insert(e.path().to_owned()))
            .take(self.limit)
            .map(|e| {
                SearchItem::new(
                    Kind::File,
                    e.file_name().to_string_lossy().into_owned(),
                    e.into_path(),
                )
            })
            .collect()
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

#[cfg(windows)]
pub(super) fn packages(mut items: Vec<SearchItem>) -> Vec<SearchItem> {
    use std::os::windows::process::CommandExt;
    // Shell COM 在独立进程中枚举，避免干扰 GPUI 的 COM 单元。脚本固定，名称和 ID 只作为 JSON 数据读取。
    const SCRIPT: &str = r#"
[Console]::OutputEncoding=[Text.Encoding]::UTF8
$ErrorActionPreference='Stop'
$apps=(New-Object -ComObject Shell.Application).Namespace('shell:AppsFolder').Items()
ConvertTo-Json -Compress -InputObject @($apps | Where-Object Path -match '!' | Select-Object Name,Path)
"#;
    let mut command = std::process::Command::new("powershell.exe");
    command
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT]);
    if let Err(err) = bounded_output(&mut command, std::time::Duration::from_secs(8))
        .and_then(|bytes| read_packages(&mut items, &bytes).map_err(std::io::Error::other))
    {
        eprintln!("无法枚举 AppsFolder：{err}");
    }
    items
}

#[cfg(any(windows, test))]
fn read_packages(items: &mut Vec<SearchItem>, bytes: &[u8]) -> serde_json::Result<()> {
    type Entry = std::collections::HashMap<String, Option<String>>;
    let entries = serde_json::from_slice::<Vec<Option<Entry>>>(bytes)?;
    merge_packages(
        items,
        entries
            .iter()
            .flatten()
            .filter_map(|e| Some((e.get("Name")?.as_deref()?, e.get("Path")?.as_deref()?))),
    );
    Ok(())
}

#[cfg(any(windows, test))]
fn bounded_output(
    cmd: &mut std::process::Command,
    timeout: std::time::Duration,
) -> std::io::Result<Vec<u8>> {
    use std::{
        io::{self, Read},
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let start = Instant::now();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    // 两条管道必须并发排空，否则输出超过管道容量时子进程无法退出。
    let output = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let errors = thread::spawn(move || io::copy(&mut stderr, &mut io::sink()));
    loop {
        match child.try_wait() {
            Ok(Some(status)) if output.is_finished() && errors.is_finished() => {
                if !status.success() {
                    return Err(io::Error::other(status.to_string()));
                }
                errors
                    .join()
                    .map_err(|_| io::Error::other("读取标准错误失败"))??;
                return output
                    .join()
                    .map_err(|_| io::Error::other("读取应用列表失败"))?;
            }
            Ok(_) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(20)),
            result => {
                // 异常扩展可能让后代进程持有管道，超时后只回收直接子进程，不能无限等待读线程。
                let _ = child.kill();
                child.wait()?;
                return Err(result.err().unwrap_or_else(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "AppsFolder 枚举超时")
                }));
            }
        }
    }
}
#[test]
fn hung_enumeration_times_out() {
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    #[cfg(windows)]
    let mut cmd = Command::new("powershell.exe");
    #[cfg(windows)]
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", "Start-Sleep 2"]);
    #[cfg(not(windows))]
    let mut cmd = Command::new("sleep");
    #[cfg(not(windows))]
    cmd.arg("2");
    let start = Instant::now();
    assert_eq!(
        bounded_output(&mut cmd, Duration::from_millis(100))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::TimedOut
    );
    assert!(start.elapsed() < Duration::from_secs(2));
}
#[test]
fn corrupt_rows_do_not_hide_valid_packages() {
    let mut items = vec![];
    let bytes = br#"[
        null, {"Name":null,"Path":"a!b"}, {"Name":"  ","Path":"a!b"},
        {"Name":"bad","Path":null}, {"Name":"bad","Path":" "},
        {"Name":"Valid","Path":"a!b"}
    ]"#;
    read_packages(&mut items, bytes).unwrap();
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
