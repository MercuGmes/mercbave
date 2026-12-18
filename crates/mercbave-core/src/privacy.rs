use crate::filter::FilterEngine;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Document,
    Script,
    Image,
    Stylesheet,
    Xhr,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Block,
    /// Plain-HTTP top-level load that should be retried over HTTPS.
    UpgradeToHttps(Url),
}

/// Network-request policy: filter-list blocking plus HTTPS upgrades.
pub struct PrivacyEngine {
    engine: FilterEngine,
    pub https_upgrade: bool,
    blocked: u64,
}

impl PrivacyEngine {
    /// Builds an engine from Adblock-Plus-syntax rules (EasyList, uBlock, Brave lists).
    pub fn from_rules<I, S>(rules: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Self { engine: FilterEngine::from_rules(rules), https_upgrade: true, blocked: 0 }
    }

    pub fn empty() -> Self {
        Self::from_rules(std::iter::empty::<&str>())
    }

    pub fn blocked_count(&self) -> u64 {
        self.blocked
    }

    /// Decide what to do with a request made by `source` (the page URL).
    pub fn check(&mut self, url: &Url, source: &Url, kind: ResourceKind) -> Decision {
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if self.https_upgrade && url.scheme() == "http" && kind == ResourceKind::Document && !local {
            let mut up = url.clone();
            if up.set_scheme("https").is_ok() {
                return Decision::UpgradeToHttps(up);
            }
        }
        // Never block the page the user explicitly navigated to.
        if kind == ResourceKind::Document {
            return Decision::Allow;
        }
        if self.engine.should_block(url, source, kind) {
            self.blocked += 1;
            Decision::Block
        } else {
            Decision::Allow
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn engine() -> PrivacyEngine {
        PrivacyEngine::from_rules(["||tracker.example^$third-party", "||ads.example.net^", "@@||ads.example.net/ok^"])
    }

    #[test]
    fn blocks_third_party_tracker() {
        let mut e = engine();
        let d = e.check(&u("https://tracker.example/t.js"), &u("https://news.org/"), ResourceKind::Script);
        assert_eq!(d, Decision::Block);
        assert_eq!(e.blocked_count(), 1);
    }

    #[test]
    fn allows_normal_and_exceptions() {
        let mut e = engine();
        assert_eq!(e.check(&u("https://news.org/app.js"), &u("https://news.org/"), ResourceKind::Script), Decision::Allow);
        assert_eq!(e.check(&u("https://ads.example.net/ok/x.png"), &u("https://news.org/"), ResourceKind::Image), Decision::Allow);
    }

    #[test]
    fn upgrades_http_documents_but_not_localhost() {
        let mut e = engine();
        let d = e.check(&u("http://example.com/a"), &u("http://example.com/a"), ResourceKind::Document);
        assert_eq!(d, Decision::UpgradeToHttps(u("https://example.com/a")));
        let l = e.check(&u("http://localhost:3000/"), &u("http://localhost:3000/"), ResourceKind::Document);
        assert_eq!(l, Decision::Allow);
    }

    #[test]
    fn never_blocks_top_level_navigation() {
        let mut e = engine();
        let d = e.check(&u("https://ads.example.net/"), &u("https://ads.example.net/"), ResourceKind::Document);
        assert_eq!(d, Decision::Allow);
    }
}
