# qnx-resmgr

Resource managers for QNX 8.0 in safe Rust, and an I2C layer for the device drivers behind them.

On QNX, a driver is a process that registers a path (`/dev/sensor0`) and answers the open, read and write messages that clients' ordinary file calls send it. The C library for this, `iofunc` and `resmgr`, works through function tables, opaque structures and offsets. This crate wraps it, so that a driver in Rust is a type with one method:

```rust
struct Temperature(DemoSensor<Box<dyn I2cBus>>);

impl Resource for Temperature {
    fn content(&mut self) -> io::Result<Vec<u8>> {
        Ok(sensor::reading_line(self.0.millicelsius()?).into_bytes())
    }
}

let mut server = Server::new()?;
server.attach("/dev/sensor0", temperature)?;
server.run()?;
```

`cat /dev/sensor0` then prints `temperature_mC 21250`. With `--rate-hz 100`, a timer samples the sensor 100 times a second instead, `./watch /dev/sensor0` wakes in `poll` for each new reading, and `cat /dev/sensor0-stats` gives the sampler's deadline record:

```
period_us 10000 ticks 65 missed 0 late_min_us 253 late_max_us 310 late_mean_us 258
```

That is a Raspberry Pi 5 at 100 Hz: no tick missed, and 57 µs from the earliest tick to the latest. The steady part, `late_min`, differed between runs: 253 µs here, about 600 µs in another. Within one run it barely moves, so it is an offset rather than jitter. That fits the timer's expiries landing on the system clock's tick, but the cause is not measured. `echo "offset_mC -500" > /dev/sensor0` sets a calibration offset for later readings, and any other write is refused with `EINVAL`.

![The clients, the driver process and what it reaches](docs/architecture.svg)

## What it gives a driver

- **No unsafe code in the driver.** All of it sits in `src/server.rs` and `src/sys.rs`.
- **Reads that don't tear.** Each open file keeps a snapshot, taken when it is read from offset 0. A client reading in small pieces gets one whole reading, never the start of one and the end of the next. Another client opening meanwhile gets its own.
- **A panic is one failed read, not a dead driver.** A panic inside `content` answers that request with `EIO`, and the server goes on serving.
- **Writes reach the driver whole, or are refused.** A resource that returns `true` from `writable()` gets each client write as one call to `write(&[u8])`, up to 4 KiB, the way a setting file takes one value. Its error is what the client's `write` returns: `InvalidInput` becomes `EINVAL`, `Unsupported` becomes `ENOSYS`, and an error carrying a QNX code keeps it. A resource that isn't writable refuses every write, root's included. The C library's default would accept the write and drop its data.
- **Fixed-rate sampling with a deadline record.** `Server::every(period, f)` runs `f` from a QNX monotonic timer. The timer's pulses arrive on the server's own channel, so ticks and client requests take turns on one thread and share state with no lock. Each tick knows how late it ran against the schedule `start + k × period`, so one late tick doesn't shift the rest. A tick a whole period late counts as a missed deadline.
- **Clients wake for new data.** `Server::attach_live` returns a `Path`. Calling `changed()` on it wakes clients waiting in `poll` or `select`, and an open reads as ready only when it hasn't read since. A plain `attach` path is always ready, as a regular file is.
- **A typed interface beside the text file.** `Resource::devctl` answers devctl commands; the C library's generic commands are answered first, and an unknown command reaches the client as `ENOTTY`. The sensor's commands are declared twice: in `src/proto.rs` for Rust, and in `include/sensor_devctl.h` for C. The layout check compiles the header on the target, so the two can't drift. The commands are `DCMD_SENSOR_READING` (a `sensor_reading_t` with the value, offset and sample sequence), `DCMD_SENSOR_SET_OFFSET` and `DCMD_SENSOR_STATS`. `client::SensorClient` and `sensorctl` use them from Rust, and `tests/c/c_client.c` uses them from C.
- **A crashed driver comes back, and its clients carry on.** On QNX a driver is an ordinary process. Killing it takes down nothing else, and its path goes with it. `supervise -- ./sensor …` starts the driver again whenever it ends. `watch --reconnect` notices a dead driver even while waiting in `poll` (a dead server never wakes a poll), reopens the path, and goes on. On the Pi, a `SIGKILL` mid-run left the client without a reading for 118 to 120 ms over three runs: the 100 ms restart pause, the first 10 ms sample, and the driver's start. A panic inside one request is smaller still. That write fails with `EIO`, and the same driver goes on serving, with no restart.
- **Who may open a path is set like a file's.** `Server::attach_with(path, resource, Access::mode(0o664)?.owned_by(0, gid))` serves the path with that mode, owner and group, and the C library checks every open against them. By default a path is root's to write and everyone's to read. A mode that grants writing to a resource that takes no writes is refused, as is anything beyond the permission bits. The sensor takes `--access 664:0:<gid>`, so a group of calibration tools may set the offset and everyone else may only read. On the Pi, a user outside the group gets `Permission denied` when opening for write, and the offset stays.
- **I2C behind a trait.** `I2cBus` has two implementations:
  - `QnxI2c`, over a QNX I2C master such as `/dev/i2c1`, using its `DCMD_I2C_SEND` and `DCMD_I2C_SENDRECV` devctl commands;
  - `SimBus`, a simulated bus with register-file devices. A driver can be tested on any machine, with no hardware.
  
  `RegisterDevice` adds the register access most sensors use.
- **Every hand-written C layout is checked on the target.** `src/sys.rs` declares the C structures by hand: sizes, offsets and constants. The `layout` binary prints all of them, `tests/layout/probe.c` prints the same names from the C headers, and `tests/pi/layout-check.sh` fails on any difference.

## Layout

| Path | What it is |
|---|---|
| `src/access.rs` | a path's mode, owner and group (any host) |
| `src/content.rs` | the `Resource` trait and the per-open snapshots (any host) |
| `src/pace.rs` | a fixed-rate tick's deadline record (any host) |
| `src/proto.rs` | the sensor's devctl commands and structures (any host) |
| `src/client.rs` | `SensorClient`, the devctl interface from Rust (QNX) |
| `include/sensor_devctl.h` | the same commands for C |
| `src/server.rs` | the resource manager (QNX) |
| `src/i2c.rs` | `I2cBus`, `RegisterDevice`, `SimBus`, `SimRegisters` (any host); `QnxI2c` (QNX) |
| `src/sensor.rs` | a demonstration sensor's register map and a simulated device for it |
| `src/sys.rs` | the C declarations (QNX) |
| `examples/counter.rs` | the smallest useful driver: a read counter you can set |
| `src/bin/hello.rs` | `/dev/hello`, a fixed message |
| `src/bin/sensor.rs` | `/dev/sensor0`, the demonstration sensor, simulated or on a bus |
| `src/bin/layout.rs` | prints the declarations for the layout check |
| `src/bin/watch.rs` | a client that waits in `poll` for each new reading |
| `src/bin/sensorctl.rs` | reading, stats and offset through devctl |
| `src/bin/supervise.rs` | starts a driver again whenever it ends |
| `tests/c/c_client.c` | a C client of the Rust driver |
| `tests/pi/` | checks run on the target |
| `demo/demo.sh` | the demonstration, scene by scene |
| `docs/architecture.svg` | the diagram above |

## The demonstration sensor

No particular sensor is chosen yet. `src/sensor.rs` defines a small temperature sensor's register map: an identity register, a 16-bit temperature and a control register. It also has a simulated device that answers to the map. `sensor --sim` serves it with no hardware attached. A real sensor is another driver type over the same `RegisterDevice`.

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
```

## On the target

Copy `target/aarch64-unknown-qnx/release/{hello,sensor,layout,watch,sensorctl,supervise}`, `…/release/examples/counter`, `target/probe`, `target/c_client` and `tests/pi/*.sh` to one folder, then run as root:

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
```

On a Raspberry Pi 5 running QNX 8.0, all eight pass. All 85 declarations match the C headers, the sensor header's included. At 100 Hz, `poll` woke for 50 new readings in 487.8 ms, and 65 ticks missed no deadline, and `offset_mC -100000` takes a reading of 20750 m°C to -79250. `sensor --bus /dev/i2c1 --print`, with no device wired, fails with `EIO` from the I2C master, the way the simulated bus answers an empty address.

## The demonstration

`demo/demo.sh` runs the whole story on the target in nine scenes, for a recording. It checks the layout, then serves the sensor at 100 Hz under `supervise` and shows `poll` wake-ups 10 ms apart. It shows the deadline record, devctl from Rust and from C agreeing with the text file, and a refused write. Then it kills the driver mid-run while a client reads, and injects a panic into one request. Copy it beside the binaries and run it as root. `DEMO_PAUSE=0` runs it without the pauses between scenes. A dry run on the Pi passed every scene. The client went 119.9 ms without a reading across the kill.
