use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

type Records = HashMap<PathBuf, (u64, u64)>;

fn read_records(path: &Path) -> io::Result<Records> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Records::new()),
        Err(e) => Err(e),
    }
}

fn add(records: &mut Records, id: &Path, count: u64, last: u64) {
    let entry = records.entry(id.into()).or_default();
    *entry = (entry.0.saturating_add(count), entry.1.max(last));
}

#[derive(Default)]
pub struct Usage {
    path: Option<PathBuf>,
    entries: Records,
    pending: Records,
}
impl Usage {
    pub fn system() -> Self {
        dirs::data_local_dir()
            .map(|p| Self::load(p.join("Foculume/usage.json")))
            .unwrap_or_default()
    }
    pub fn load(path: PathBuf) -> Self {
        // 首次读取失败只影响当前排序。写入前必须重新读取，不能据此认定磁盘为空。
        let entries = read_records(&path).unwrap_or_default();
        Self {
            path: Some(path),
            entries,
            pending: Records::new(),
        }
    }

    /// 供检索使用的内存副本，不携带写入路径和待提交增量。
    pub fn snapshot(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            ..Self::default()
        }
    }

    pub fn record(&mut self, id: &Path, now: u64) -> io::Result<()> {
        add(&mut self.entries, id, 1, now);
        let Some(path) = &self.path else {
            return Ok(());
        };
        if id.to_str().is_none() {
            return Ok(());
        }
        // 写入失败时保留本进程尚未提交的增量，下次重试不能重放整个历史。
        add(&mut self.pending, id, 1, now);
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        // JSON 每次都被替换，锁必须落在不会被替换或删除的独立文件上。
        let mut lock_path = path.as_os_str().to_owned();
        lock_path.push(".lock");
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        lock.lock()?;
        let mut records = read_records(path)?;
        for (key, &(count, last)) in &self.pending {
            add(&mut records, key, count, last);
        }
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut temp, &records)?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|e| e.error)?;
        self.pending.clear();
        drop(lock);
        // 不可编码的路径只留在本次会话，不能经过 JSON 或有损转换。
        self.entries.retain(|key, _| key.to_str().is_none());
        self.entries.extend(records);
        Ok(())
    }
    pub(crate) fn ids(&self) -> impl Iterator<Item = &PathBuf> {
        self.entries.keys()
    }
    pub fn score(&self, id: &Path, now: u64) -> u64 {
        let Some(&(count, last)) = self.entries.get(id) else {
            return 0;
        };
        count.saturating_mul(86_400_000_000) / now.saturating_sub(last).saturating_add(86400)
    }
}
