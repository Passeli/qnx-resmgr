//! Serves an ICM-42688 IMU as a file, `/dev/imu0` by default: a read from the
//! start gives one fresh sample,
//! `temp_c <t> accel_g <x> <y> <z> gyro_dps <x> <y> <z>`.
//!
//! imu [--spi /dev/io-spi/spi0/dev0] [--hz 1000000] [--print] [path]
//!     `--print` prints five samples and exits instead of serving.
//! imu --sim [--print] [path]
//!     a simulated sensor at rest: no hardware needed.

use qnx_resmgr::icm42688::{self, Icm42688};
use qnx_resmgr::spi::SpiBus;
use std::io;
use std::process::exit;

struct Args {
    spi: String,
    hz: u32,
    sim: bool,
    print: bool,
    path: String,
}

fn args() -> Args {
    let mut a = Args { spi: "/dev/io-spi/spi0/dev0".into(), hz: 1_000_000, sim: false, print: false, path: "/dev/imu0".into() };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--spi" => a.spi = it.next().unwrap_or_else(|| usage()),
            "--hz" => a.hz = it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage()),
            "--sim" => a.sim = true,
            "--print" => a.print = true,
            p if !p.starts_with('-') => a.path = p.into(),
            _ => usage(),
        }
    }
    a
}

fn usage() -> ! {
    eprintln!("usage: imu [--spi <io-spi device>] [--hz <clock>] [--sim] [--print] [path]");
    exit(2);
}

fn bus(a: &Args) -> io::Result<Box<dyn SpiBus>> {
    if a.sim {
        return Ok(Box::new(icm42688::simulated(0x47)));
    }
    #[cfg(target_os = "qnx")]
    {
        use qnx_resmgr::spi::{Mode, QnxSpi};
        Ok(Box::new(QnxSpi::open(&a.spi, Mode::Mode0, a.hz)?))
    }
    #[cfg(not(target_os = "qnx"))]
    Err(io::Error::new(io::ErrorKind::Unsupported, "an SPI device needs QNX; use --sim"))
}

fn main() {
    let a = args();
    let mut imu = match bus(&a).and_then(Icm42688::open) {
        Ok(imu) => imu,
        Err(e) => {
            eprintln!("imu: {}: {e}", if a.sim { "simulated sensor" } else { &a.spi });
            exit(1);
        }
    };
    if a.print {
        std::thread::sleep(std::time::Duration::from_millis(50));
        for _ in 0..5 {
            match imu.sample() {
                Ok(s) => print!("{}", s.line()),
                Err(e) => {
                    eprintln!("imu: {e}");
                    exit(1);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        return;
    }
    serve(imu, &a.path);
}

#[cfg(target_os = "qnx")]
fn serve(imu: Icm42688<Box<dyn SpiBus>>, path: &str) {
    use qnx_resmgr::content::Resource;
    use qnx_resmgr::server::Server;

    struct Imu(Icm42688<Box<dyn SpiBus>>);
    impl Resource for Imu {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            Ok(self.0.sample()?.line().into_bytes())
        }
    }

    let id = imu.id();
    let run = || -> io::Result<std::convert::Infallible> {
        let mut server = Server::new()?;
        server.attach(path, Imu(imu))?;
        eprintln!("imu: serving {path} (identity {id:#04x})");
        server.run()
    };
    // run() only ever returns an error
    let Err(e) = run();
    eprintln!("imu: {path}: {e}");
    exit(1);
}

#[cfg(not(target_os = "qnx"))]
fn serve(_: Icm42688<Box<dyn SpiBus>>, _: &str) {
    eprintln!("imu: serving needs QNX; use --print");
    exit(2);
}
