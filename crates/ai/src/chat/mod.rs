//! In-product chat (R6-7): `ai.chat` and its controls, chat history, and
//! the pieces `kassiber chat` shares with the daemon. The daemon registers
//! the chat kinds and the CLI its leaves only behind the chat gate (design
//! §7 item 1): chat stays out of product builds until every tool it can
//! call is native.

pub mod args;
pub(crate) mod attachment;
pub mod client;
mod display;
pub mod files;
pub mod history;
pub(crate) mod private;
pub(crate) mod rank;
pub mod registry;
pub mod resume;
mod review;
pub mod screen;
pub mod store;
mod think;
pub mod turn;

pub use args::{validate, Validated};
pub use client::{ChatClient, ProviderSnapshot};
pub use private::quarantine_counts;
pub use registry::{registry_key, ActiveChat, ActiveChats};
pub use turn::{Turn, TurnHost, Worker};
