#[derive(Default, Clone)]
pub struct History(Vec<String>);
impl History {
    pub fn push(&mut self, text: &str) {
        if text.len() > 65536 || text.trim().is_empty() {
            return;
        }
        self.0.retain(|s| s != text);
        self.0.insert(0, text.into());
        self.0.truncate(100);
    }
    pub fn contains(&self, text: &str) -> bool {
        self.0.iter().any(|s| s == text)
    }
    pub fn search(&self, q: &str) -> Vec<&str> {
        let q = q.trim().to_lowercase();
        self.0
            .iter()
            .map(String::as_str)
            .filter(|s| q.is_empty() || s.to_lowercase().contains(&q))
            .collect()
    }
}
pub fn preview(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .take(80)
        .collect()
}
