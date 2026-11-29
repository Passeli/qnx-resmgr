//! Serves the demonstration sensor's temperature as a file, `/dev/sensor0` by
//! default: each read from the start gives one line, `temperature_mC <n>`.
//! Writing `offset_mC <n>` to it sets a calibration offset added to later
//! readings; any other write is refused with EINVAL.
//!
//! sensor --sim [--print] [path]
//!     the simulated device: no hardware needed. `--print` prints one reading
//!     and exits instead of serving, on any host.
//! sensor --bus /dev/i2c1 [--addr 0x48] [--print] [path]
//!     a device on a QNX I2C master.

use qnx_resmgr::content::Resource;
use qnx_resmgr::i2c::{I2cBus, SimBus};
use qnx_resmgr::sensor::{self, DemoSensor};
use std::io;
use std::process::exit;

struct Temperature {
    sensor: DemoSensor<Box<dyn I2cBus>>,
    offset: i32,
}

impl Resource for Temperature {
    fn content(&mut self) -> io::Result<Vec<u8>> {
        Ok(sensor::reading_line(self.sensor.millicelsius()?.saturating_add(self.offset)).into_bytes())
    }

    fn writable(&self) -> bool {
        true
    }

    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        match sensor::parse_command(data)? {
            sensor::Command::Offset(mc) => self.offset = mc,
        }
        Ok(())
    }
}

fn usage() -> ! {
    eprintln!("usage: sensor (--sim | --bus <i2c device> [--addr <7-bit address>]) [--print] [path]");
    exit(2);
}

fn parse_addr(s: &str) -> Option<u8> {
    let s = s.strip_prefix("0x").unwrap_or(s);
    u8::from_str_radix(s, 16).ok()
}

fn open_bus(sim: bool, bus: Option<&str>) -> io::Result<Box<dyn I2cBus>> {
    if sim {
        return Ok(Box::new(SimBus::default().with(sensor::ADDRESS, sensor::simulated())));
    }
    let Some(path) = bus else { usage() };
    #[cfg(target_os = "qnx")]
    {
        Ok(Box::new(qnx_resmgr::i2c::QnxI2c::open(path)?))
    }
    #[cfg(not(target_os = "qnx"))]
    {
        Err(io::Error::new(io::ErrorKind::Unsupported, format!("{path}: an I2C master is reached on QNX only; use --sim")))
    }
}

fn main() {
    let (mut sim, mut print, mut bus, mut addr, mut path) = (false, false, None, sensor::ADDRESS, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--sim" => sim = true,
            "--print" => print = true,
            "--bus" => bus = Some(args.next().unwrap_or_else(|| usage())),
            "--addr" => addr = args.next().as_deref().and_then(parse_addr).unwrap_or_else(|| usage()),
            _ if a.starts_with("--") => usage(),
            _ if path.is_none() => path = Some(a),
            _ => usage(),
        }
    }
    if sim == bus.is_some() {
        usage();
    }
    let path = path.unwrap_or_else(|| "/dev/sensor0".to_owned());

    let open = || -> io::Result<Temperature> {
        Ok(Temperature { sensor: DemoSensor::open(open_bus(sim, bus.as_deref())?, addr)?, offset: 0 })
    };
    let mut temperature = open().unwrap_or_else(|e| {
        eprintln!("sensor: {e}");
        exit(1);
    });

    if print {
        match temperature.content() {
            Ok(line) => print!("{}", String::from_utf8_lossy(&line)),
            Err(e) => {
                eprintln!("sensor: {e}");
                exit(1);
            }
        }
        return;
    }
    serve(&path, temperature);
}

#[cfg(target_os = "qnx")]
fn serve(path: &str, temperature: Temperature) {
    let run = || -> io::Result<std::convert::Infallible> {
        let mut server = qnx_resmgr::server::Server::new()?;
        server.attach(path, temperature)?;
        eprintln!("sensor: serving {path}");
        server.run()
    };
    // run() only ever returns an error
    let Err(e) = run();
    eprintln!("sensor: {path}: {e}");
    exit(1);
}

#[cfg(not(target_os = "qnx"))]
fn serve(_path: &str, _temperature: Temperature) {
    eprintln!("sensor: serving a path needs QNX; --print gives one reading here");
    exit(2);
}
