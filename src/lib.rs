//! Resource managers for QNX 8.0 in safe Rust, and I2C and SPI layers for the
//! device drivers behind them.
//!
//! - [`access`]: the mode, owner and group a path is served with (any host).
//! - [`content`]: what a served file holds and how reads walk through it
//!   (any host).
//! - [`server`]: the resource manager itself (QNX only). A path is served by
//!   implementing [`content::Resource`]; no unsafe code is needed. Live paths
//!   wake clients waiting in `poll`, and a timer runs fixed-rate ticks.
//! - [`pace`]: a fixed-rate tick's deadline accounting (any host).
//! - [`proto`]: the sensor's devctl commands and structures (any host), also
//!   declared for C in `include/sensor_devctl.h`; [`client`] calls them (QNX).
//! - [`i2c`]: an I2C bus trait, register access, a simulated bus (any host),
//!   and the QNX I2C master driver's bus.
//! - [`spi`]: an SPI bus trait, a simulated register device (any host), and
//!   the QNX io-spi driver's bus.
//! - [`icm42688`]: a real sensor, the TDK ICM-42688 IMU over SPI.
//! - [`sensor`]: a demonstration sensor's register map and a simulated device
//!   for it, used by the examples that need no hardware.
//! - [`sys`]: the hand-written C declarations under it all (QNX only).

pub mod access;
pub mod content;
pub mod i2c;
pub mod icm42688;
#[cfg(target_os = "qnx")]
pub mod client;
pub mod pace;
pub mod proto;
pub mod sensor;
#[cfg(target_os = "qnx")]
pub mod server;
pub mod spi;
#[cfg(target_os = "qnx")]
pub mod sys;
