use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};
#[derive(Default)]
pub struct Usage {
    path: Option<PathBuf>,
    entries: HashMap<PathBuf, (u64, u64)>,
}
impl Usage {
    pub fn system() -> Self {
        dirs::data_local_dir()
            .map(|p| Self::load(p.join("Foculume/usage.json")))
            .unwrap_or_default()
    }
    pub fn load(path: PathBuf) -> Self {
        let entries = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            path: Some(path),
            entries,
        }
    }
    pub fn record(&mut self, id: &Path, now: u64) -> io::Result<()> {
        let entry = self.entries.entry(id.into()).or_default();
        *entry = (entry.0.saturating_add(1), now);
        if let Some(path) = &self.path {
            let dir = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            fs::create_dir_all(dir)?;
            // JSON 键只能是 Unicode。不可编码路径仅在本次会话计分，避免有损转换合并不同文件。
            let records: HashMap<_, _> = self
                .entries
                .iter()
                .filter_map(|(id, value)| Some((id.to_str()?, value)))
                .collect();
            // 同目录写完再替换，避免写入中断时先截断已有记录。
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer(&mut temp, &records)?;
            temp.as_file().sync_all()?;
            temp.persist(path).map_err(|e| e.error)?;
        }
        Ok(())
    }
    pub fn score(&self, id: &Path, now: u64) -> u64 {
        let Some(&(count, last)) = self.entries.get(id) else {
            return 0;
        };
        count.saturating_mul(86_400_000_000) / now.saturating_sub(last).saturating_add(86400)
    }
}
