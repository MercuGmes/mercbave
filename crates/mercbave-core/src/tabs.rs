use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

#[derive(Debug, Clone)]
pub struct Tab {
    pub id: TabId,
    pub title: String,
    back: Vec<Url>,
    current: Option<Url>,
    forward: Vec<Url>,
}

impl Tab {
    fn new(id: TabId) -> Self {
        Self { id, title: "New tab".into(), back: vec![], current: None, forward: vec![] }
    }
    pub fn url(&self) -> Option<&Url> {
        self.current.as_ref()
    }
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }
    pub fn navigate(&mut self, url: Url) {
        if let Some(cur) = self.current.take() {
            self.back.push(cur);
        }
        self.forward.clear();
        self.current = Some(url);
    }
    pub fn go_back(&mut self) -> Option<&Url> {
        let prev = self.back.pop()?;
        if let Some(cur) = self.current.replace(prev) {
            self.forward.push(cur);
        }
        self.current.as_ref()
    }
    pub fn go_forward(&mut self) -> Option<&Url> {
        let next = self.forward.pop()?;
        if let Some(cur) = self.current.replace(next) {
            self.back.push(cur);
        }
        self.current.as_ref()
    }
}

/// Owns all tabs and which one is active. Always holds at least one tab.
#[derive(Debug)]
pub struct TabManager {
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
}

impl Default for TabManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TabManager {
    pub fn new() -> Self {
        Self { tabs: vec![Tab::new(TabId(0))], active: 0, next_id: 1 }
    }
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }
    pub fn active(&self) -> &Tab {
        &self.tabs[self.active]
    }
    pub fn active_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    pub fn open(&mut self) -> TabId {
        let id = TabId(self.next_id);
        self.next_id += 1;
        self.tabs.push(Tab::new(id));
        self.active = self.tabs.len() - 1;
        id
    }
    pub fn activate(&mut self, id: TabId) -> bool {
        match self.tabs.iter().position(|t| t.id == id) {
            Some(i) => {
                self.active = i;
                true
            }
            None => false,
        }
    }
    /// Closes a tab. Closing the last tab leaves a fresh empty one.
    pub fn close(&mut self, id: TabId) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::new(TabId(self.next_id)));
            self.next_id += 1;
            self.active = 0;
        } else if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1).min(self.tabs.len() - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn history_back_forward() {
        let mut t = TabManager::new();
        let tab = t.active_mut();
        tab.navigate(u("https://a.com"));
        tab.navigate(u("https://b.com"));
        assert_eq!(tab.go_back().unwrap().as_str(), "https://a.com/");
        assert!(tab.can_go_forward());
        assert_eq!(tab.go_forward().unwrap().as_str(), "https://b.com/");
        tab.go_back();
        tab.navigate(u("https://c.com"));
        assert!(!tab.can_go_forward());
    }

    #[test]
    fn closing_last_tab_keeps_one() {
        let mut t = TabManager::new();
        let id = t.active().id;
        t.close(id);
        assert_eq!(t.tabs().len(), 1);
        assert_ne!(t.active().id, id);
    }

    #[test]
    fn open_activates_and_close_selects_neighbor() {
        let mut t = TabManager::new();
        let first = t.active().id;
        let second = t.open();
        assert_eq!(t.active().id, second);
        t.close(second);
        assert_eq!(t.active().id, first);
    }
}
