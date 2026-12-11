//! Resource managers for QNX 8.0 in safe Rust, and an SPI layer for the
//! device drivers behind them.
//!
//! - [`access`]: the mode, owner and group a path is served with (any host).
//! - [`content`]: what a served file holds and how reads walk through it
//!   (any host).
//! - [`server`]: the resource manager itself (QNX only). A path is served by
//!   implementing [`content::Resource`]; no unsafe code is needed. Live paths
//!   wake clients waiting in `poll`, and a timer runs fixed-rate ticks.
//! - [`mapped`]: a record one writer stores in shared memory and readers
//!   copy whole, the format of a mapped path's page (any host).
//! - [`pace`]: a fixed-rate tick's deadline accounting (any host).
//! - [`proto`]: the sensor's devctl commands and structures (any host), also
//!   declared for C in `include/sensor_devctl.h`; [`client`] calls them (QNX).
//! - [`spi`]: an SPI bus trait, a simulated register device (any host), and
//!   the QNX io-spi driver's bus.
//! - [`icm42688`]: a real sensor, the TDK ICM-42688 IMU over SPI, read one
//!   sample at a time or every sample through its FIFO.
//! - [`history`]: the recent samples a sampled driver keeps, for clients that
//!   want every one (any host).
//! - [`sensor`]: a demonstration sensor's register map on SPI and a simulated
//!   device for it, used by the checks that need no hardware.
//! - [`sys`]: the hand-written C declarations under it all (QNX only).

pub mod access;
pub mod content;
pub mod history;
pub mod icm42688;
#[cfg(target_os = "qnx")]
pub mod client;
pub mod mapped;
pub mod pace;
pub mod proto;
pub mod sensor;
#[cfg(target_os = "qnx")]
pub mod server;
pub mod spi;
#[cfg(target_os = "qnx")]
pub mod sys;
