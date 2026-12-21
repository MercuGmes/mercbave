//! Engine-agnostic browser logic for MercBave.
//!
//! Nothing here depends on a rendering engine, so it can be tested without
//! building Servo and reused by the desktop and mobile shells.

pub mod filter;
pub mod omnibox;
pub mod privacy;
pub mod settings;
pub mod store;
pub mod tabs;

pub use omnibox::{resolve_input, Resolved, SearchEngine};
pub use privacy::{Decision, PrivacyEngine, ResourceKind};
pub use settings::{Settings, ACCENTS};
pub use store::{Bookmarks, History, HistoryEntry};
pub use tabs::{Tab, TabId, TabManager};
