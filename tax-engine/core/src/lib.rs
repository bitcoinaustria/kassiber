//! Kassiber's tax engine.
//!
//! The engine is a pure function from a versioned request to a versioned
//! response: no I/O, network, logging, clock, or global state. See
//! `docs/plan/20-kassiber-tax-engine.md` and `docs/reference/tax-engine.md`.
//!
//! Layout: [`model`] is the JSON boundary, [`entry`] reproduces RP2's
//! transaction constructors, and [`api`] runs requests. The per-asset
//! computation lives in `engine` (orchestration), `cursor` (the
//! taxable-event pass), `methods` (lot selection), `pool` (the moving
//! averages), `heap` (CPython's `heapq`), and `outputs` (`ComputedData`'s
//! derived views). Austrian rules live in `austria` (markers, regimes,
//! classification) and `swaps` (swap-pair validation and the multi-asset
//! runner). `matching` hosts the country methods that compute an asset as a
//! whole; `share_matching` is the United Kingdom's.
//!
//! [`mod@ledger`] is the schema-2 layer that takes the finalized custody
//! projection (plan 20 phase 4); its `ledger` function is the only one the
//! Python binding exposes. [`manifest`] lists the names and tables Python
//! also spells.

/// Version of this engine build. The binding reports it; journals do not
/// record it yet (TODO "Record the engine and country-rules versions").
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod api;
mod austria;
mod cursor;
pub mod decimal;
mod engine;
pub mod entry;
pub mod error;
mod heap;
pub mod ledger;
pub mod manifest;
mod matching;
mod methods;
pub mod model;
mod num;
mod outputs;
mod par;
mod pool;
pub mod scenarios;
mod share_matching;
mod swaps;
pub mod time;
#[doc(hidden)]
pub mod timing;
mod wallets;

pub use api::{check_entry, compute, ledger, ledger_typed};
pub use engine::Country;
pub use par::sequential;
