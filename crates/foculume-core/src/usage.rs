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
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?
            }
            fs::write(path, serde_json::to_vec(&self.entries)?)?;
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
