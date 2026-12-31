use crate::{Kind, LaunchTarget, SearchItem};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const VERSION: u32 = 1;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_FIELD: usize = 256 * 1024;
const MAX_ITEMS: usize = 100_000;
const MAX_ROOTS: usize = 1024;

pub(crate) fn path() -> Option<PathBuf> {
    Some(
        dirs::cache_dir()
            .or_else(dirs::data_local_dir)?
            .join("Foculume/index-v1.bin"),
    )
}

pub(crate) fn load(path: &Path) -> Option<(Vec<PathBuf>, Vec<SearchItem>)> {
    let file = fs::File::open(path).ok()?;
    let size = usize::try_from(file.metadata().ok()?.len()).ok()?;
    if size > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(size);
    file.take(size as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() != size {
        return None;
    }
    decode(&bytes)
}

fn number(bytes: &mut &[u8]) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.split_off(..4)?.try_into().ok()?) as usize)
}
fn string<'a>(bytes: &mut &'a [u8]) -> Option<&'a str> {
    let len = number(bytes)?;
    if len > MAX_FIELD {
        return None;
    }
    str::from_utf8(bytes.split_off(..len)?).ok()
}

fn decode(mut bytes: &[u8]) -> Option<(Vec<PathBuf>, Vec<SearchItem>)> {
    if bytes.split_off(..4)? != b"FCLM" || number(&mut bytes)? != VERSION as usize {
        return None;
    }
    let _saved_at = bytes.split_off(..8)?;
    let count = number(&mut bytes)?;
    if count > MAX_ROOTS {
        return None;
    }
    let mut roots = Vec::new();
    for _ in 0..count {
        roots.push(string(&mut bytes)?.into());
    }
    let count = number(&mut bytes)?;
    // 每条至少有两个标签和三个长度字段，先校验再预分配。
    if count > MAX_ITEMS || count > bytes.len() / 14 {
        return None;
    }
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        let kind = match bytes.split_off_first()? {
            0 => Kind::App,
            1 => Kind::File,
            _ => return None,
        };
        let tag = *bytes.split_off_first()?;
        let title = string(&mut bytes)?;
        let id = string(&mut bytes)?;
        let target = string(&mut bytes)?;
        let launch_target = match tag {
            0 => LaunchTarget::Path(target.into()),
            1 if kind == Kind::App && crate::launch::is_valid_aumid(target) => {
                LaunchTarget::Package(target.into())
            }
            _ => return None,
        };
        items.push(SearchItem {
            kind,
            title: title.into(),
            id: id.into(),
            subtitle: target.into(),
            launch_target,
        });
    }
    bytes.is_empty().then_some((roots, items))
}

fn push_string(bytes: &mut Vec<u8>, s: &str) -> io::Result<()> {
    if s.len() > MAX_FIELD || bytes.len() + 4 + s.len() > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    bytes.extend((s.len() as u32).to_le_bytes());
    bytes.extend_from_slice(s.as_bytes());
    Ok(())
}
pub(crate) fn save<'a>(
    path: &Path,
    roots: &[PathBuf],
    items: impl Iterator<Item = &'a SearchItem>,
) -> io::Result<()> {
    let roots: Vec<_> = roots.iter().filter_map(|p| p.to_str()).collect();
    if roots.len() > MAX_ROOTS {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = b"FCLM".to_vec();
    bytes.extend(VERSION.to_le_bytes());
    bytes.extend(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .to_le_bytes(),
    );
    bytes.extend((roots.len() as u32).to_le_bytes());
    for root in roots {
        push_string(&mut bytes, root)?;
    }
    let offset = bytes.len();
    bytes.extend(0u32.to_le_bytes());
    let mut count = 0u32;
    for item in items {
        let Some(id) = item.id.to_str() else { continue };
        let (tag, target) = match &item.launch_target {
            LaunchTarget::Path(p) => {
                let Some(s) = p.to_str() else { continue };
                (0, s)
            }
            LaunchTarget::Package(s) => (1, s.as_str()),
        };
        if count as usize >= MAX_ITEMS {
            return Err(io::ErrorKind::InvalidData.into());
        }
        bytes.extend([u8::from(item.kind == Kind::File), tag]);
        for field in [&item.title, id, target] {
            push_string(&mut bytes, field)?;
        }
        count += 1;
    }
    bytes[offset..offset + 4].copy_from_slice(&count.to_le_bytes());
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&bytes)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_and_replace() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/index.bin");
        assert!(load(&path).is_none());
        let roots = ["Downloads".into(), "桌面".into()];
        let file = SearchItem::new(Kind::File, "报告🦀".into(), PathBuf::from("桌面/报告"));
        let package = SearchItem {
            kind: Kind::App,
            title: "应用".into(),
            subtitle: "Vendor!App".into(),
            id: "aumid:vendor!app".into(),
            launch_target: LaunchTarget::Package("Vendor!App".into()),
        };
        let items = [file, package];
        save(&path, &roots, items.iter()).unwrap();
        let (actual, loaded) = load(&path).unwrap();
        assert_eq!(actual, roots);
        assert_eq!(loaded.len(), 2);
        for (a, b) in loaded.iter().zip(&items) {
            assert_eq!(a.title, b.title);
            assert_eq!(a.id, b.id);
            assert_eq!(a.kind, b.kind);
            assert_eq!(a.subtitle, b.subtitle);
            assert_eq!(a.launch_target, b.launch_target);
        }
        save(&path, &[], items[..1].iter()).unwrap();
        assert_eq!(load(&path).unwrap().1.len(), 1);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
    #[test]
    fn skipped_paths_and_failed_updates_do_not_corrupt_cache() {
        #[cfg(unix)]
        let invalid = {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(vec![255])
        };
        #[cfg(windows)]
        let invalid = {
            use std::os::windows::ffi::OsStringExt;
            std::ffi::OsString::from_wide(&[0xd800])
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache");
        let mut items = [
            SearchItem::new(Kind::File, "skip".into(), invalid.into()),
            SearchItem::new(Kind::File, "ok".into(), "ok".into()),
        ];
        save(&path, &[], items.iter()).unwrap();
        items[1].title = "x".repeat(MAX_FIELD + 1);
        assert!(save(&path, &[], items.iter()).is_err());
        let (_, loaded) = load(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "ok");
    }

    #[test]
    fn malformed_cache_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache");
        let item = SearchItem::new(Kind::File, "x".into(), "x".into());
        save(&path, &["r".into()], std::iter::once(&item)).unwrap();
        let bytes = fs::read(&path).unwrap();
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end]).is_none());
        }
        for offset in [0, 4, 16, 20, 25, 29, 30, 31, 35] {
            let mut bad = bytes.clone();
            bad[offset..offset + 4].fill(255);
            assert!(decode(&bad).is_none(), "{offset}");
        }
        fs::write(&path, b"bad").unwrap();
        assert!(load(&path).is_none());
    }
}
