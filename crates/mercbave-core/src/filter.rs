//! MercBave's own request filter, compatible with the common Adblock-style list
//! syntax (EasyList and friends). Supported: `||domain^`, `|` anchors, `*`,
//! `^`, `@@` exceptions, `$third-party`, `$~third-party`, resource types and
//! `$domain=`. Cosmetic rules (`##`) and scriptlets are ignored for now.

use crate::privacy::ResourceKind;
use std::collections::HashMap;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Lit(String),
    Wild, // *
    Sep,  // ^
}

#[derive(Debug, Clone)]
struct Rule {
    tokens: Vec<Token>,
    domain_anchor: bool,
    start_anchor: bool,
    end_anchor: bool,
    third_party: Option<bool>,
    types: Vec<ResourceKind>,
    not_types: Vec<ResourceKind>,
    domains_in: Vec<String>,
    domains_out: Vec<String>,
}

impl Rule {
    fn parse(line: &str) -> Option<Rule> {
        let (pattern, opts) = match line.rsplit_once('$') {
            Some((p, o)) if !o.contains('/') || o.contains(',') || o.contains('=') => (p, o),
            _ => (line, ""),
        };
        let mut rule = Rule {
            tokens: vec![],
            domain_anchor: false,
            start_anchor: false,
            end_anchor: false,
            third_party: None,
            types: vec![],
            not_types: vec![],
            domains_in: vec![],
            domains_out: vec![],
        };
        for opt in opts.split(',').filter(|o| !o.is_empty()) {
            match opt {
                "third-party" | "3p" => rule.third_party = Some(true),
                "~third-party" | "~3p" | "first-party" | "1p" => rule.third_party = Some(false),
                _ if opt.starts_with("domain=") => {
                    for d in opt[7..].split('|') {
                        match d.strip_prefix('~') {
                            Some(d) => rule.domains_out.push(d.to_lowercase()),
                            None => rule.domains_in.push(d.to_lowercase()),
                        }
                    }
                }
                _ => {
                    let (neg, name) = opt.strip_prefix('~').map_or((false, opt), |n| (true, n));
                    match kind_from_name(name) {
                        Some(k) if neg => rule.not_types.push(k),
                        Some(k) => rule.types.push(k),
                        // Unknown option (redirect, csp, ...): skip the rule rather than misapply it.
                        None => return None,
                    }
                }
            }
        }

        let mut p = pattern;
        if let Some(rest) = p.strip_prefix("||") {
            rule.domain_anchor = true;
            p = rest;
        } else if let Some(rest) = p.strip_prefix('|') {
            rule.start_anchor = true;
            p = rest;
        }
        if let Some(rest) = p.strip_suffix('|') {
            rule.end_anchor = true;
            p = rest;
        }
        if p.is_empty() {
            return None;
        }
        let mut lit = String::new();
        for c in p.to_lowercase().chars() {
            let tok = match c {
                '*' => Token::Wild,
                '^' => Token::Sep,
                _ => {
                    lit.push(c);
                    continue;
                }
            };
            if !lit.is_empty() {
                rule.tokens.push(Token::Lit(std::mem::take(&mut lit)));
            }
            if !(tok == Token::Wild && rule.tokens.last() == Some(&Token::Wild)) {
                rule.tokens.push(tok);
            }
        }
        if !lit.is_empty() {
            rule.tokens.push(Token::Lit(lit));
        }
        Some(rule)
    }

    /// Hostname a domain-anchored rule is pinned to, used as an index key.
    fn index_key(&self) -> Option<String> {
        if !self.domain_anchor {
            return None;
        }
        let Some(Token::Lit(first)) = self.tokens.first() else { return None };
        let host: String = first.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '.').collect();
        // Only a complete hostname (followed by a separator, path or end) is a safe key.
        let complete = host.len() < first.len() || self.tokens.len() > 1 || self.end_anchor;
        (complete && host.contains('.')).then_some(host)
    }

    fn applies(&self, ctx: &Ctx) -> bool {
        if let Some(tp) = self.third_party {
            if tp != ctx.third_party {
                return false;
            }
        }
        if !self.types.is_empty() && !self.types.contains(&ctx.kind) {
            return false;
        }
        if self.not_types.contains(&ctx.kind) {
            return false;
        }
        if !self.domains_in.is_empty() && !self.domains_in.iter().any(|d| host_matches(&ctx.source_host, d)) {
            return false;
        }
        if self.domains_out.iter().any(|d| host_matches(&ctx.source_host, d)) {
            return false;
        }
        true
    }

    fn matches(&self, url: &str, host_start: usize, host_end: usize) -> bool {
        if self.domain_anchor {
            let host = &url[host_start..host_end];
            let mut starts = vec![host_start];
            starts.extend(host.match_indices('.').map(|(i, _)| host_start + i + 1));
            return starts.into_iter().any(|s| match_tokens(&self.tokens, url, s, self.end_anchor));
        }
        if self.start_anchor {
            return match_tokens(&self.tokens, url, 0, self.end_anchor);
        }
        (0..=url.len()).filter(|i| url.is_char_boundary(*i)).any(|s| match_tokens(&self.tokens, url, s, self.end_anchor))
    }
}

fn kind_from_name(n: &str) -> Option<ResourceKind> {
    Some(match n {
        "script" => ResourceKind::Script,
        "image" => ResourceKind::Image,
        "stylesheet" | "css" => ResourceKind::Stylesheet,
        "xmlhttprequest" | "xhr" => ResourceKind::Xhr,
        "document" | "doc" => ResourceKind::Document,
        "other" | "media" | "font" | "ping" | "subdocument" | "websocket" => ResourceKind::Other,
        _ => return None,
    })
}

fn is_sep(c: char) -> bool {
    !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '%'))
}

fn match_tokens(tokens: &[Token], s: &str, pos: usize, end_anchor: bool) -> bool {
    let Some((tok, rest)) = tokens.split_first() else {
        return !end_anchor || pos == s.len();
    };
    match tok {
        Token::Lit(l) => s[pos..].starts_with(l.as_str()) && match_tokens(rest, s, pos + l.len(), end_anchor),
        Token::Sep => match s[pos..].chars().next() {
            None => match_tokens(rest, s, pos, end_anchor),
            Some(c) if is_sep(c) => match_tokens(rest, s, pos + c.len_utf8(), end_anchor),
            Some(_) => false,
        },
        Token::Wild => (pos..=s.len())
            .filter(|i| s.is_char_boundary(*i))
            .any(|i| match_tokens(rest, s, i, end_anchor)),
    }
}

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// Approximate registrable domain (no public-suffix list): last two labels, or
/// three for patterns like `example.co.uk`.
pub fn site_of(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').collect();
    let n = labels.len();
    if n <= 2 || host.parse::<std::net::IpAddr>().is_ok() {
        return host.to_string();
    }
    let take = if labels[n - 1].len() == 2 && matches!(labels[n - 2], "co" | "com" | "org" | "net" | "gov" | "edu" | "ac") { 3 } else { 2 };
    labels[n - take..].join(".")
}

struct Ctx {
    kind: ResourceKind,
    third_party: bool,
    source_host: String,
}

#[derive(Default)]
struct RuleSet {
    by_host: HashMap<String, Vec<Rule>>,
    generic: Vec<Rule>,
}

impl RuleSet {
    fn add(&mut self, r: Rule) {
        match r.index_key() {
            Some(k) => self.by_host.entry(k).or_default().push(r),
            None => self.generic.push(r),
        }
    }

    fn find(&self, url: &Url, ctx: &Ctx) -> bool {
        let s = url.as_str().to_lowercase();
        let Some(host) = url.host_str() else { return false };
        let host = host.to_lowercase();
        let Some(host_start) = s.find(&host) else { return false };
        let host_end = host_start + host.len();

        // Look up every dotted suffix of the host: a.b.c.com -> a.b.c.com, b.c.com, c.com.
        let mut suffix = host.as_str();
        loop {
            if let Some(rules) = self.by_host.get(suffix) {
                if rules.iter().any(|r| r.applies(ctx) && r.matches(&s, host_start, host_end)) {
                    return true;
                }
            }
            match suffix.split_once('.') {
                Some((_, rest)) if rest.contains('.') => suffix = rest,
                _ => break,
            }
        }
        self.generic.iter().any(|r| r.applies(ctx) && r.matches(&s, host_start, host_end))
    }
}

#[derive(Default)]
pub struct FilterEngine {
    block: RuleSet,
    allow: RuleSet,
    rules: usize,
}

impl FilterEngine {
    pub fn from_rules<I, S>(lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut e = FilterEngine::default();
        for line in lines {
            let line = line.as_ref().trim();
            if line.is_empty() || line.starts_with('!') || line.starts_with('[') || line.contains("##") || line.contains("#@#") || line.contains("#?#") {
                continue;
            }
            let (exception, body) = line.strip_prefix("@@").map_or((false, line), |b| (true, b));
            if let Some(rule) = Rule::parse(body) {
                e.rules += 1;
                if exception { e.allow.add(rule) } else { e.block.add(rule) }
            }
        }
        e
    }

    pub fn rule_count(&self) -> usize {
        self.rules
    }

    /// True when the request should be blocked.
    pub fn should_block(&self, url: &Url, source: &Url, kind: ResourceKind) -> bool {
        let source_host = source.host_str().unwrap_or("").to_lowercase();
        let third_party = match url.host_str() {
            Some(h) => site_of(&h.to_lowercase()) != site_of(&source_host),
            None => false,
        };
        let ctx = Ctx { kind, third_party, source_host };
        self.block.find(url, &ctx) && !self.allow.find(url, &ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }
    fn blocks(rules: &[&str], url: &str, src: &str, k: ResourceKind) -> bool {
        FilterEngine::from_rules(rules.iter().copied()).should_block(&u(url), &u(src), k)
    }
    use ResourceKind::*;

    #[test]
    fn domain_anchor_matches_host_and_subdomains() {
        let r = ["||ads.example.net^"];
        assert!(blocks(&r, "https://ads.example.net/x.js", "https://a.org/", Script));
        assert!(blocks(&r, "https://eu.ads.example.net/x.js", "https://a.org/", Script));
        assert!(!blocks(&r, "https://notads.example.net/x.js", "https://a.org/", Script));
        assert!(!blocks(&r, "https://a.org/?u=ads.example.net", "https://a.org/", Script));
    }

    #[test]
    fn separator_and_wildcard() {
        let r = ["/banner/*/img^"];
        assert!(blocks(&r, "https://a.org/banner/300/img?x=1", "https://b.org/", Image));
        assert!(!blocks(&r, "https://a.org/banner/300/imgs", "https://b.org/", Image));
    }

    #[test]
    fn third_party_option() {
        let r = ["||track.test^$third-party"];
        assert!(blocks(&r, "https://track.test/p", "https://news.org/", Script));
        assert!(!blocks(&r, "https://track.test/p", "https://www.track.test/", Script));
    }

    #[test]
    fn type_options() {
        let r = ["||cdn.test^$script,image"];
        assert!(blocks(&r, "https://cdn.test/a", "https://x.org/", Image));
        assert!(!blocks(&r, "https://cdn.test/a", "https://x.org/", Stylesheet));
    }

    #[test]
    fn exceptions_win() {
        let r = ["||ads.example.net^", "@@||ads.example.net/ok^"];
        assert!(blocks(&r, "https://ads.example.net/bad", "https://a.org/", Script));
        assert!(!blocks(&r, "https://ads.example.net/ok/x.png", "https://a.org/", Image));
    }

    #[test]
    fn domain_option() {
        let r = ["||t.test^$domain=a.org|~b.a.org"];
        assert!(blocks(&r, "https://t.test/x", "https://a.org/", Script));
        assert!(!blocks(&r, "https://t.test/x", "https://b.a.org/", Script));
        assert!(!blocks(&r, "https://t.test/x", "https://c.org/", Script));
    }

    #[test]
    fn anchors_and_comments() {
        let r = ["! comment", "[Adblock Plus 2.0]", "example.com##.banner", "|https://x.test/exact|"];
        let e = FilterEngine::from_rules(r.iter().copied());
        assert_eq!(e.rule_count(), 1);
        assert!(e.should_block(&u("https://x.test/exact"), &u("https://a.org/"), Other));
        assert!(!e.should_block(&u("https://x.test/exact/more"), &u("https://a.org/"), Other));
    }

    #[test]
    fn site_of_handles_two_part_suffix() {
        assert_eq!(site_of("a.b.example.com"), "example.com");
        assert_eq!(site_of("www.bbc.co.uk"), "bbc.co.uk");
    }
}
