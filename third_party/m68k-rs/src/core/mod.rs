//! # Core
//!
//! Core M68000 family CPU emulation engine.

pub mod addressing;
pub mod cpu;
pub mod decode;
pub mod ea;
pub mod exceptions;
pub mod execute;
// XNR: the 68060 F-line words with no FPU.
mod fline_060;
pub mod fpu060;
mod fx80;
pub mod instructions;
pub mod interrupts;
pub(crate) mod mem_ops;
pub mod memory;
pub mod mmu060;
pub mod op_cache;
pub mod registers;
mod rmw060;
pub mod status;
pub mod timing;
pub mod timing_020;
pub mod timing_060;
mod timing_um060;
pub mod trace_jit;
#[cfg(feature = "trace-profile")]
pub mod trace_profile;
pub mod types;
