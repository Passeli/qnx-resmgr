# qnx-resmgr

Resource managers for QNX 8.0 in safe Rust, I2C and SPI layers for the device drivers behind them, and a driver for a real sensor: a 6-axis IMU on SPI.

On QNX, a driver is a process that registers a path (`/dev/imu0`) and answers the open, read and write messages that clients' ordinary file calls send it. The C library for this, `iofunc` and `resmgr`, works through function tables, opaque structures and offsets. This crate wraps it, so that a driver in Rust is a type with one method:

```rust
struct Imu(Icm42688<Box<dyn SpiBus>>);

impl Resource for Imu {
    fn content(&mut self) -> io::Result<Vec<u8>> {
        Ok(self.0.sample()?.line().into_bytes())
    }
}

let mut server = Server::new()?;
server.attach("/dev/imu0", imu)?;
server.run()?;
```

`cat /dev/imu0` then prints a sample from the ICM-42688 on the Pi's SPI bus, lying flat: about 1 g on z, almost no rotation.

```
temp_c 23.60 accel_g -0.0586 0.0156 1.0112 gyro_dps -1.04 -0.12 0.00
```

With `--rate-hz 100`, a timer samples the IMU 100 times a second instead, `./watch /dev/imu0` wakes in `poll` for each new sample, and `cat /dev/imu0-stats` gives the sampler's deadline record:

```
period_us 10000 ticks 83 missed 0 late_min_us 99 late_max_us 139 late_mean_us 101
```

That is a Raspberry Pi 5 at 100 Hz: no tick missed, and 40 µs from the earliest tick to the latest. The steady part, `late_min`, differed between runs: 99 µs here, 514 µs in another. Within one run it barely moves, so it is an offset rather than jitter. That fits the timer's expiries landing on the system clock's tick, but the cause is not measured. `echo zero_gyro > /dev/imu0` calibrates the gyroscope: the mean rotation over the next 50 samples becomes its bias. Any other write is refused with `EINVAL`.

![The clients, the driver process and what it reaches](docs/architecture.svg)

## What it gives a driver

- **No unsafe code in the driver.** All of it sits in `src/server.rs` and `src/sys.rs`.
- **Reads that don't tear.** Each open file keeps a snapshot, taken when it is read from offset 0. A client reading in small pieces gets one whole reading, never the start of one and the end of the next. Another client opening meanwhile gets its own.
- **A panic is one failed read, not a dead driver.** A panic inside `content` answers that request with `EIO`, and the server goes on serving.
- **Writes reach the driver whole, or are refused.** A resource that returns `true` from `writable()` gets each client write as one call to `write(&[u8])`, up to 4 KiB, the way a setting file takes one value. Its error is what the client's `write` returns: `InvalidInput` becomes `EINVAL`, `Unsupported` becomes `ENOSYS`, and an error carrying a QNX code keeps it. A resource that isn't writable refuses every write, root's included. The C library's default would accept the write and drop its data.
- **Fixed-rate sampling with a deadline record.** `Server::every(period, f)` runs `f` from a QNX monotonic timer. The timer's pulses arrive on the server's own channel, so ticks and client requests take turns on one thread and share state with no lock. Each tick knows how late it ran against the schedule `start + k × period`, so one late tick doesn't shift the rest. A tick a whole period late counts as a missed deadline.
- **Clients wake for new data.** `Server::attach_live` returns a `Path`. Calling `changed()` on it wakes clients waiting in `poll` or `select`, and an open reads as ready only when it hasn't read since. A plain `attach` path is always ready, as a regular file is.
- **A typed interface beside the text file.** `Resource::devctl` answers devctl commands; the C library's generic commands are answered first, and an unknown command reaches the client as `ENOTTY`. The commands are declared twice: in `src/proto.rs` for Rust, and in `include/sensor_devctl.h` for C. The layout check compiles the header on the target, so the two can't drift. `DCMD_IMU_SAMPLE` gives an `imu_sample_t`: temperature in m°C, acceleration in µg, rotation in m°/s and the sample's tick. `DCMD_SENSOR_STATS` gives the deadline record, and the demonstration sensor has `DCMD_SENSOR_READING` and `DCMD_SENSOR_SET_OFFSET`. `client::SensorClient` and `sensorctl` use them from Rust, and `tests/c/c_client.c` uses them from C.
- **A crashed driver comes back, and its clients carry on.** On QNX a driver is an ordinary process. Killing it takes down nothing else, and its path goes with it. `supervise -- ./imu …` starts the driver again whenever it ends. `watch --reconnect` notices a dead driver even while waiting in `poll` (a dead server never wakes a poll), reopens the path, and goes on. On the Pi, a `SIGKILL` mid-run left the client without a sample for 115 to 120 ms over seven runs, three on the IMU: the 100 ms restart pause, the first 10 ms sample, and the driver's start. A panic inside one request is smaller still. That write fails with `EIO`, and the same driver goes on serving, with no restart.
- **Who may open a path is set like a file's.** `Server::attach_with(path, resource, Access::mode(0o664)?.owned_by(0, gid))` serves the path with that mode, owner and group, and the C library checks every open against them. By default a path is root's to write and everyone's to read. A mode that grants writing to a resource that takes no writes is refused, as is anything beyond the permission bits. The sensor takes `--access 664:0:<gid>`, so a group of calibration tools may set the offset and everyone else may only read. On the Pi, a user outside the group gets `Permission denied` when opening for write, and the offset stays.
- **I2C behind a trait.** `I2cBus` has two implementations:
  - `QnxI2c`, over a QNX I2C master such as `/dev/i2c1`, using its `DCMD_I2C_SEND` and `DCMD_I2C_SENDRECV` devctl commands;
  - `SimBus`, a simulated bus with register-file devices. A driver can be tested on any machine, with no hardware.
  
  `RegisterDevice` adds the register access most sensors use.
- **SPI behind a trait.** `SpiBus` is one full-duplex transfer. `QnxSpi` drives a QNX io-spi device such as `/dev/io-spi/spi0/dev0` through `DCMD_SPI_SET_CONFIG` and `DCMD_SPI_DATA_XCHNG`, in the SPI mode and clock the driver asks for. `SimSpiRegisters` is a simulated register device for tests on any machine.
- **Every hand-written C layout is checked on the target.** `src/sys.rs` declares the C structures by hand: sizes, offsets and constants. The `layout` binary prints all of them, `tests/layout/probe.c` prints the same names from the C headers, and `tests/pi/layout-check.sh` fails on any difference.

## Layout

| Path | What it is |
|---|---|
| `src/access.rs` | a path's mode, owner and group (any host) |
| `src/content.rs` | the `Resource` trait and the per-open snapshots (any host) |
| `src/pace.rs` | a fixed-rate tick's deadline record (any host) |
| `src/proto.rs` | the drivers' devctl commands and structures (any host) |
| `src/client.rs` | `SensorClient`, the devctl interface from Rust (QNX) |
| `include/sensor_devctl.h` | the same commands for C |
| `src/server.rs` | the resource manager (QNX) |
| `src/i2c.rs` | `I2cBus`, `RegisterDevice`, `SimBus`, `SimRegisters` (any host); `QnxI2c` (QNX) |
| `src/spi.rs` | `SpiBus`, `SimSpiRegisters` (any host); `QnxSpi` (QNX) |
| `src/icm42688.rs` | the ICM-42688 IMU driver, its calibration and a simulated IMU (any host) |
| `src/sensor.rs` | a demonstration sensor's register map and a simulated device for it |
| `src/sys.rs` | the C declarations (QNX) |
| `examples/counter.rs` | the smallest useful driver: a read counter you can set |
| `src/bin/hello.rs` | `/dev/hello`, a fixed message |
| `src/bin/imu.rs` | `/dev/imu0`, the IMU on SPI or simulated |
| `src/bin/sensor.rs` | `/dev/sensor0`, the demonstration sensor, simulated or on a bus |
| `src/bin/layout.rs` | prints the declarations for the layout check |
| `src/bin/watch.rs` | a client that waits in `poll` for each new reading |
| `src/bin/sensorctl.rs` | an IMU sample, a reading, stats and offset through devctl |
| `src/bin/supervise.rs` | starts a driver again whenever it ends |
| `tests/c/c_client.c` | a C client of the Rust driver |
| `tests/pi/` | checks run on the target |
| `demo/demo.sh` | the demonstration, scene by scene |
| `docs/architecture.svg` | the diagram above |

## The sensors

**The IMU.** A Sysrox SRX-IMU00-DEV board carries a TDK ICM-42688: a 3-axis accelerometer and a 3-axis gyroscope with a temperature sensor. The board is built for SPI. It goes on the Pi's SPI0: SCLK on header pin 23, MOSI on 19, MISO on 21, chip select CE0 on 24, power on 3.3 V. `imu` reads it in SPI mode 0 at 1 MHz.

The part reads `0x47` from its identity register, as an ICM-42688-P should. During bring-up it read `0x4c` instead. It also answered a multi-byte read with bytes that differed from the same registers read one at a time, and driving the SPI pins in software gave the same wrong burst. Most likely the part was stuck in a bad state all along: on 9 December its identity read a different value on almost every read, and constant registers flipped bits. Rebooting the Pi restarted the part and cleared it. Unplugging only the IMU's power wire does not restart the part, probably because it draws power through its signal pins. Since then, the identity reads `0x47` 200 times in 200. A 14-byte burst of the data registers, read with the sensors stopped, equals the same registers read one at a time, 50 times in 50. With the sensors running, the two ways give the same mean over 300 samples each.

So the driver reads a sample as one burst of all 14 data registers. It reads bursts until two in a row agree, so a sample updating mid-read can't tear it: a still sample takes two transfers, where reading one register at a time took 21. It accepts only `0x47`. If the identity is wrong or scatters, reboot the Pi, which restarted the part here.

**The demonstration sensor.** `src/sensor.rs` defines a small temperature sensor's register map on I2C: an identity register, a 16-bit temperature and a control register. It also has a simulated device that answers to the map. `sensor --sim` serves it with no hardware attached; the I2C examples and checks use it.

## Building

The QNX Software Development Platform 8.0 ships the Rust toolchain (Ferrocene), with targets `aarch64-unknown-qnx` and `x86_64-pc-qnx`.

```sh
. ~/qnx800/qnxsdp-env.sh
cargo test --target x86_64-unknown-linux-gnu      # unit tests, on the host
cargo build --release --target aarch64-unknown-qnx --bins --examples
RUSTDOCFLAGS="-D warnings" cargo doc --target aarch64-unknown-qnx --no-deps --lib   # the API documentation
qcc -Vgcc_ntoaarch64le -I include -o target/probe tests/layout/probe.c
qcc -Vgcc_ntoaarch64le -I include -o target/c_client tests/c/c_client.c
cargo run --target x86_64-unknown-linux-gnu --bin sensor -- --sim --print
cargo run --target x86_64-unknown-linux-gnu --bin imu -- --sim --print
```

## On the target

Copy `target/aarch64-unknown-qnx/release/{hello,sensor,imu,layout,watch,sensorctl,supervise}`, `…/release/examples/counter`, `target/probe`, `target/c_client` and `tests/pi/*.sh` to one folder, then run as root:

```sh
./layout-check.sh    # the Rust declarations match the C headers
./hello-check.sh     # /dev/hello: cat, short reads, a refused write, gone with the server
./sensor-check.sh    # /dev/sensor0: readings change per open, short reads give one whole reading,
                     # an offset write shifts later readings, a bad write is refused
./sampled-check.sh   # 100 Hz from a timer: poll wakes for 50 new readings, no deadline missed
./devctl-check.sh    # the typed interface from Rust and C agrees with the text file; ENOTTY elsewhere
./recover-check.sh   # SIGKILL mid-run: restarted, the client reconnects; a panic fails one write only
./access-check.sh    # mode, owner and group: who may read and write, per user (needs qnxuser and user1)
./counter-check.sh   # the example does what its comment shows
./imu-check.sh       # the IMU, flat and still: five samples of about 1 g; /dev/imu0 gives fresh ones
./imu-sampled-check.sh  # the IMU at 100 Hz under supervise: poll, no deadline missed, devctl from
                     # Rust and C, zero_gyro, a refused write, SIGKILL recovered, a panic fails one write
```

The two IMU checks need the board wired as above and lying still. On a Raspberry Pi 5 running QNX 8.0, all ten pass. All 100 declarations match the C headers, the drivers' header and io-spi's included. With the IMU at 100 Hz, `poll` woke for 50 new samples in 486.7 ms, no tick missed a deadline, and `zero_gyro` took the gyroscope's rates, each the mean of 20 samples at rest, from -0.925, -0.397 and -0.330 °/s to 0.016, -0.011 and 0.005; the check also proves the rates were off by more than 0.2 °/s before it. At 100 Hz, `poll` woke for 50 new readings in 487.8 ms, and 65 ticks missed no deadline, and `offset_mC -100000` takes a reading of 20750 m°C to -79250. `sensor --bus /dev/i2c1 --print`, with no device wired, fails with `EIO` from the I2C master, the way the simulated bus answers an empty address.

## The demonstration

`demo/demo.sh` runs the whole story on the target in ten scenes, for a recording, on the real IMU. It checks the layout, then serves the IMU at 100 Hz under `supervise` and shows `poll` wake-ups 10 ms apart. It asks for the board to be tilted while samples stream, so gravity moves between the axes. It shows the deadline record, devctl from Rust and from C, the gyroscope's calibration and a refused write. Then it kills the driver mid-run while a client reads, and injects a panic into one request. Copy it beside the binaries and run it as root. `DEMO_PAUSE=0` runs it without the pauses between scenes, and `DEMO_TILT` sets the seconds given to tilting (5). A dry run on the Pi passed every scene. The client went 117.8 ms without a sample across the kill.
