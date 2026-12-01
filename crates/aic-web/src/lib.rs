//! `aic-web` — `web_search` / `web_fetch` agent tools (timeline B9.10–B9.11). Status: scaffold.

pub mod fetch;
pub mod policy;
pub mod search;

pub use fetch::{FetchedPage, WebFetch};
pub use policy::DomainPolicy;
pub use search::{SearchResult, WebSearch};
