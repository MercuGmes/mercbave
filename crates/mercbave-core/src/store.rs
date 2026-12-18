use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visits: u32,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct History {
    entries: Vec<HistoryEntry>,
}

impl History {
    pub fn record(&mut self, url: &Url, title: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.url == url.as_str()) {
            e.visits += 1;
            if !title.is_empty() {
                e.title = title.to_string();
            }
        } else {
            self.entries.push(HistoryEntry { url: url.to_string(), title: title.to_string(), visits: 1 });
        }
    }
    pub fn search(&self, q: &str) -> Vec<&HistoryEntry> {
        let q = q.to_lowercase();
        let mut hits: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.url.to_lowercase().contains(&q) || e.title.to_lowercase().contains(&q))
            .collect();
        hits.sort_by(|a, b| b.visits.cmp(&a.visits));
        hits
    }
    pub fn clear(&mut self) {
        self.entries.clear();
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        save_json(self, path)
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        load_json(path)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Bookmarks {
    items: Vec<(String, String)>, // (url, title)
}

impl Bookmarks {
    /// Returns false if already bookmarked.
    pub fn add(&mut self, url: &Url, title: &str) -> bool {
        if self.contains(url) {
            return false;
        }
        self.items.push((url.to_string(), title.to_string()));
        true
    }
    pub fn remove(&mut self, url: &Url) -> bool {
        let before = self.items.len();
        self.items.retain(|(u, _)| u != url.as_str());
        before != self.items.len()
    }
    pub fn contains(&self, url: &Url) -> bool {
        self.items.iter().any(|(u, _)| u == url.as_str())
    }
    pub fn iter(&self) -> impl Iterator<Item = &(String, String)> {
        self.items.iter()
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        save_json(self, path)
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        load_json(path)
    }
}

fn save_json<T: Serialize>(v: &T, path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // Write-then-rename so a crash never leaves a half-written file.
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(v).map_err(io::Error::other)?)?;
    fs::rename(tmp, path)
}

fn load_json<T: for<'a> Deserialize<'a> + Default>(path: &Path) -> io::Result<T> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn history_counts_and_searches() {
        let mut h = History::default();
        h.record(&u("https://rust-lang.org"), "Rust");
        h.record(&u("https://rust-lang.org"), "");
        h.record(&u("https://example.com"), "Example");
        assert_eq!(h.len(), 2);
        let hits = h.search("rust");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].visits, 2);
        assert_eq!(hits[0].title, "Rust");
    }

    #[test]
    fn bookmarks_roundtrip_on_disk() {
        let dir = std::env::temp_dir().join("mercbave-test-bookmarks");
        let path = dir.join("b.json");
        let mut b = Bookmarks::default();
        assert!(b.add(&u("https://a.com"), "A"));
        assert!(!b.add(&u("https://a.com"), "A"));
        b.save(&path).unwrap();
        let loaded = Bookmarks::load(&path).unwrap();
        assert!(loaded.contains(&u("https://a.com")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_file_loads_default() {
        let h = History::load(Path::new("definitely/not/here.json")).unwrap();
        assert!(h.is_empty());
    }
}
