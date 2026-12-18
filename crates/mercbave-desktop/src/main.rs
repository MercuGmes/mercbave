//! MercBave desktop shell.
//!
//! Phase 1: a text front-end over `mercbave-core` so the browser logic can be
//! exercised end to end. Phase 2 replaces `Engine` with a Servo-backed window.

use mercbave_core::{resolve_input, Decision, PrivacyEngine, ResourceKind, SearchEngine, TabManager};
use std::io::{self, BufRead, Write};
use url::Url;

fn main() {
    let rules = std::env::args().nth(1).map(|p| {
        std::fs::read_to_string(&p).unwrap_or_else(|e| {
            eprintln!("cannot read filter list {p}: {e}");
            std::process::exit(1);
        })
    });
    let mut privacy = match &rules {
        Some(text) => PrivacyEngine::from_rules(text.lines()),
        None => PrivacyEngine::empty(),
    };
    let search = SearchEngine::DUCKDUCKGO;
    let mut tabs = TabManager::new();

    println!("MercBave 0.1 (engine: none yet). Commands: :back :fwd :new :tabs :req <url> :quit");
    let stdin = io::stdin();
    loop {
        print!("{}> ", tabs.active().url().map_or("about:blank", |u| u.as_str()));
        io::stdout().flush().ok();
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let line = line.trim();
        match line {
            ":quit" | ":q" => break,
            ":back" => println!("{:?}", tabs.active_mut().go_back().map(|u| u.to_string())),
            ":fwd" => println!("{:?}", tabs.active_mut().go_forward().map(|u| u.to_string())),
            ":new" => println!("opened tab {:?}", tabs.open()),
            ":tabs" => {
                for t in tabs.tabs() {
                    println!("  {:?} {}", t.id, t.url().map_or("about:blank", |u| u.as_str()));
                }
            }
            _ if line.starts_with(":req ") => {
                let (Ok(u), Some(src)) = (Url::parse(line[5..].trim()), tabs.active().url().cloned()) else {
                    println!("need a loaded page and a valid URL");
                    continue;
                };
                let d = privacy.check(&u, &src, ResourceKind::Script);
                println!("{d:?} (blocked so far: {})", privacy.blocked_count());
            }
            _ => match resolve_input(line, &search) {
                None => {}
                Some(r) => {
                    let target = r.url().clone();
                    let d = privacy.check(&target, &target, ResourceKind::Document);
                    let final_url = if let Decision::UpgradeToHttps(u) = d { u } else { target };
                    println!("-> {final_url}");
                    tabs.active_mut().navigate(final_url);
                }
            },
        }
    }
}
