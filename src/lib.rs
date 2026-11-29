//! Resource managers for QNX 8.0 in safe Rust, and an I2C layer for the
//! device drivers behind them.
//!
//! - [`content`]: what a served file holds and how reads walk through it
//!   (any host).
//! - [`server`]: the resource manager itself (QNX only). A path is served by
//!   implementing [`content::Resource`]; no unsafe code is needed. Live paths
//!   wake clients waiting in `poll`, and a timer runs fixed-rate ticks.
//! - [`pace`]: a fixed-rate tick's deadline accounting (any host).
//! - [`i2c`]: an I2C bus trait, register access, a simulated bus (any host),
//!   and the QNX I2C master driver's bus.
//! - [`sensor`]: a demonstration sensor's register map and a simulated device
//!   for it, standing in for a real sensor.
//! - [`sys`]: the hand-written C declarations under it all (QNX only).

pub mod content;
pub mod i2c;
pub mod pace;
pub mod sensor;
#[cfg(target_os = "qnx")]
pub mod server;
#[cfg(target_os = "qnx")]
pub mod sys;
