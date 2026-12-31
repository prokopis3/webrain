// webrain-core: CDP browser abstraction over Chrome/Lightpanda/Obscura.
//
// One BrowserBackend trait; CdpBackend drives any CDP engine. Engines
// (spider, tile, vision-index) are generic over the trait — no wrapper layer.
//
// ponytail: one trait, one backend, no middleware framework.

// Nested ifs stay nested: collapsing them needs let-chains (stable since the
// 1.88 MSRV `zip` 9 forced), and 65 mechanical rewrites across the parsers are
// churn, not clarity. Revisit as a standalone cleanup, not inside a security fix.
#![allow(clippy::collapsible_if)]

pub mod asr;
pub mod backends;
pub mod browser;
pub mod byok;
pub mod captcha;
pub mod engines;
pub mod httpcache;
pub mod injection;
pub mod install;
pub mod launch;
pub mod login;
pub mod markdown;
pub mod proxy;
pub mod read;
pub mod render_need;
pub mod serp;
pub mod simhash;
pub mod skills;
pub mod vault;
pub mod vendor_search;
pub mod video;
pub mod vision;

pub use backends::cdp::CdpBackend;
// ponytail: TileEngine/TileShot/EmbeddingClient/VectoreStore used internally
// but never imported by external crates — dead re-exports removed.
pub use engines::{CrawlStrategy, SpiderEngine};
pub use vision::{EmbedInput, VectorStore};
