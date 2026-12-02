//! The port of `src/shared/` as a plain library. The sources live in `rust/shared-rs`
//! (where rust-anything diffs and gates them); this crate only re-includes them without napi.

#[path = "../../shared-rs/src/js.rs"]
pub mod js;
#[path = "../../shared-rs/src/port.rs"]
pub mod port;
#[path = "../../shared-rs/src/utf16.rs"]
pub mod utf16;

pub use port::*;
