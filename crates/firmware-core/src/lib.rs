#![cfg_attr(not(test), no_std)]

pub mod codec;
pub mod jiggler;
pub mod session;

pub use jiggler::{JiggleAction, JigglerEngine};

pub const CONFIG_MAGIC: u32 = 0x4A49_4749;
pub const CONFIG_RECORD_LEN: usize = 256;
