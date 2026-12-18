use url::Url;

/// Search engine used when the address bar input is not a URL.
#[derive(Debug, Clone)]
pub struct SearchEngine {
    pub name: &'static str,
    template: &'static str,
}

impl SearchEngine {
    pub const DUCKDUCKGO: SearchEngine = SearchEngine {
        name: "DuckDuckGo",
        template: "https://duckduckgo.com/?q=",
    };
    pub const BRAVE: SearchEngine = SearchEngine {
        name: "Brave Search",
        template: "https://search.brave.com/search?q=",
    };

    pub fn query_url(&self, query: &str) -> Url {
        let mut url = Url::parse(self.template.trim_end_matches("?q=").trim_end_matches("&q="))
            .expect("static template is valid");
        url.query_pairs_mut().append_pair("q", query);
        url
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// Navigate directly to this URL.
    Navigate(Url),
    /// Input was turned into a web search.
    Search(Url),
}

impl Resolved {
    pub fn url(&self) -> &Url {
        match self {
            Resolved::Navigate(u) | Resolved::Search(u) => u,
        }
    }
}

/// Turns raw address-bar text into a URL to load.
///
/// Rules, in order: explicit scheme, `localhost`/IP/host-with-dot (gets
/// `https://`), otherwise a search query.
pub fn resolve_input(input: &str, engine: &SearchEngine) -> Option<Resolved> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }

    if let Some((scheme, _)) = input.split_once("://") {
        if scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            return Url::parse(input).ok().map(Resolved::Navigate);
        }
    }
    if input.starts_with("about:") || input.starts_with("data:") {
        return Url::parse(input).ok().map(Resolved::Navigate);
    }

    if !input.contains(char::is_whitespace) && looks_like_host(input) {
        let scheme = if is_local(input) { "http" } else { "https" };
        if let Ok(url) = Url::parse(&format!("{scheme}://{input}")) {
            return Some(Resolved::Navigate(url));
        }
    }

    Some(Resolved::Search(engine.query_url(input)))
}

fn host_part(s: &str) -> &str {
    let s = s.split(['/', '?', '#']).next().unwrap_or(s);
    if s.starts_with('[') {
        return s.split(']').next().map(|h| &h[1..]).unwrap_or(s);
    }
    s.rsplit_once(':')
        .filter(|(_, port)| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()))
        .map(|(h, _)| h)
        .unwrap_or(s)
}

fn is_local(s: &str) -> bool {
    let h = host_part(s);
    h == "localhost" || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn looks_like_host(s: &str) -> bool {
    let h = host_part(s);
    h == "localhost" || h.parse::<std::net::IpAddr>().is_ok() || {
        let labels: Vec<&str> = h.split('.').collect();
        labels.len() >= 2
            && labels.iter().all(|l| {
                !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || !c.is_ascii())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const E: SearchEngine = SearchEngine::DUCKDUCKGO;

    fn nav(s: &str) -> String {
        match resolve_input(s, &E).unwrap() {
            Resolved::Navigate(u) => u.to_string(),
            Resolved::Search(_) => panic!("expected navigate for {s}"),
        }
    }

    #[test]
    fn bare_domain_gets_https() {
        assert_eq!(nav("example.com"), "https://example.com/");
        assert_eq!(nav("docs.rs/url/latest"), "https://docs.rs/url/latest");
    }

    #[test]
    fn localhost_and_loopback_use_http() {
        assert_eq!(nav("localhost:3000"), "http://localhost:3000/");
        assert_eq!(nav("127.0.0.1:8080/x"), "http://127.0.0.1:8080/x");
    }

    #[test]
    fn explicit_scheme_is_kept() {
        assert_eq!(nav("http://example.com"), "http://example.com/");
    }

    #[test]
    fn text_becomes_search() {
        let r = resolve_input("rust browser engine", &E).unwrap();
        assert_eq!(r.url().as_str(), "https://duckduckgo.com/?q=rust+browser+engine");
        assert!(matches!(r, Resolved::Search(_)));
    }

    #[test]
    fn single_word_is_search() {
        assert!(matches!(resolve_input("rust", &E).unwrap(), Resolved::Search(_)));
    }

    #[test]
    fn empty_is_none() {
        assert!(resolve_input("   ", &E).is_none());
    }
}
