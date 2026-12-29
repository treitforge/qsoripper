//! Optional, engine-owned spot feeds. No interaction with the log or radio.

mod monitor;
mod parse;
mod provider;
#[cfg(test)]
mod tests;

pub use monitor::{SpotMonitor, SpotQuery};
pub use parse::{frequency, stamp};
pub use provider::read_feed;
