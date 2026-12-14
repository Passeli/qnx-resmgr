# qnx-resmgr

Resource managers for QNX 8.0 in safe Rust, an SPI layer for the device drivers behind them, and a driver for a real sensor: a 6-axis IMU on SPI.

Built for **QNX Global Hackathon 2026** (_Low-level Software_).

- [Overview](#overview)
- [Sampling](#sampling)
- [Architecture](#architecture)
- [What it gives a driver](#what-it-gives-a-driver)
- [Layout](#layout)
- [The sensors](#the-sensors)
  - [The IMU](#the-imu)
  - [Reading SPI while processes start](#reading-spi-while-processes-start)
  - [The demonstration sensor](#the-demonstration-sensor)
- [Building](#building)
- [On the target](#on-the-target)
- [The demonstration](#the-demonstration)
- [License](#license)

## Overview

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

## Sampling

By default each read takes a fresh sample. With `--rate-hz 100`, a thread of the driver's own samples the IMU 100 times a second instead, `./watch /dev/imu0` wakes in `poll` for each new sample, and `cat /dev/imu0-stats` gives the sampler's deadline record:

```
period_us 10000 ticks 1105 missed 0 late_min_us 285 late_max_us 312 late_mean_us 287
```

That is a Raspberry Pi 5 at 100 Hz: no tick missed, and 27 µs from the earliest tick to the latest. The steady part, `late_min`, differed between runs: from 254 to 325 µs for the IMU's sampler, and from 57 to 514 µs for timers on the server's thread. Within one run it barely moves, so it is an offset rather than jitter. The cause is the system clock: on this board it ticks every 1 ms, and a timer or a sleep expires on the first tick after it is due, even with QNX's `TIMER_PRECISE` flag. So `late_min` is where the schedule falls between two ticks, anywhere up to 1 ms, and `late_max - late_min` is the jitter. It also means no timer here runs faster than 1 kHz: a 500 µs timer merged its expiries in pairs, one pulse a tick. That is why 2 kHz goes through the part's FIFO. `echo zero_gyro > /dev/imu0` calibrates the gyroscope: the mean rotation over the next 50 samples becomes its bias. Any other write is refused with `EINVAL`.

A client that needs every sample, not just the latest, asks for them. With `--rate-hz 2000` the part queues each sample in its FIFO, a sampler thread empties the FIFO 100 times a second, and `DCMD_IMU_BATCH` hands a client up to 40 samples at a time, each numbered and timed by the part's clock. The client passes back the last number it has, so the driver keeps nothing per client, and a client that falls more than 2 s behind is told how many it lost. On the Pi:

```
$ ./sensorctl /dev/imu0 samples 4000
samples 4000 lost 0 sequence 813..4812 part_hz 2000.0 wall_hz 1969.1 accel_g 1.010..1.021
```

`part_hz` is the rate by the part's own clock, `wall_hz` by the Pi's: over 50,000 samples, this part's clock ran 1.2% slow.

A client that needs only the latest sample can skip the message too. Sampled, the driver also serves its path as shared memory: a client maps `/dev/imu0` read-only and copies the latest sample from it. On the Pi, a mapped read took 13 ns and a `DCMD_IMU_SAMPLE` request 8 µs (medians).

```
$ ./sensorctl /dev/imu0 mapped-time 3
reads 1501000 none 0 ns_per_read 13 devctl_us 8 pairs 1501 differ 0 sequence 812..6739
```

## Architecture

![The clients, the driver process and what it reaches](docs/architecture.svg)

## What it gives a driver

- **No unsafe code in the driver.** The drivers here (`imu`, `sensor`, `hello` and the `counter` example) have none. The unsafe code is where the library calls C: the resource manager in `src/server.rs`, the declarations in `src/sys.rs`, and the devctl calls of `QnxSpi` in `src/spi.rs` and `SensorClient` in `src/client.rs`. A mapped path's page is raw memory, read and written in `src/mapped.rs` and mapped by `MappedReader` in `src/client.rs`. The `watch` client also calls `poll` directly.
- **Reads that don't tear.** Each open file keeps a snapshot, taken when it is read from offset 0. A client reading in small pieces gets one whole reading, never the start of one and the end of the next. Another client opening meanwhile gets its own.
- **A panic is one failed read, not a dead driver.** A panic inside `content` answers that request with `EIO`, and the server goes on serving.
- **Writes reach the driver whole, or are refused.** A resource that returns `true` from `writable()` gets each client write as one call to `write(&[u8])`, up to 4 KiB, the way a setting file takes one value. Its error is what the client's `write` returns: `InvalidInput` becomes `EINVAL`, `Unsupported` becomes `ENOSYS`, and an error carrying a QNX code keeps it. A resource that isn't writable refuses every write, root's included. The C library's default would accept the write and drop its data.
- **Fixed-rate sampling with a deadline record.** `Server::every(period, f)` runs `f` from a QNX monotonic timer. The timer's pulses arrive on the server's own channel, so ticks and client requests take turns on one thread and share state with no lock. Each tick knows how late it ran against the schedule `start + k × period`, so one late tick doesn't shift the rest. A tick a whole period late counts as a missed deadline.
- **Slow work off the request thread.** `Server::on_wake(f)` returns a `Waker`, which any thread may call to have `f` run on the server's thread between requests. A driver can read its hardware on a thread of its own, hand the results over under a short lock, and wake its clients through the `Waker`; the requests stay on one thread with no lock among themselves. The IMU driver does this, and `pace::run_every` keeps its thread's deadline record. `server::set_thread_priority` puts such a thread above the clients; the IMU's sampler runs at 50 by default (`--sampler-priority`), and its SPI requests inherit that priority in QNX's SPI driver. With four busy loops at the clients' priority of 10, a sampler at 10 missed 114 of 223 ticks and gave a client no sample at all; at 20 it missed none in 1242, and the client got 20,000 samples. At 2 kHz, with SPI at 1 MHz, a client asking back to back waited at most 29 µs in 1.7 million requests; when the SPI reads ran on the server's thread, one request per tick waited, up to 2.8 ms.
- **Clients wake for new data.** `Server::attach_live` returns a `Path`. Calling `changed()` on it wakes clients waiting in `poll` or `select`, and an open reads as ready only when it hasn't read since. A plain `attach` path is always ready, as a regular file is. Any thread may hold the `Path` and call `changed()`: it takes the lock the C library holds around each request to that path, so it waits at most for the request in progress there. The `ticker` example changes its path from a plain thread 100 times a second, with no pulse.
- **The latest sample from memory, with no message.** `Server::attach_mapped` serves a live path that a client may also `mmap`, read-only, and returns a `Writer` that stores a record in it from any thread. The record must be plain words with no padding, so only the crate's own records qualify, `ImuSample` today. The driver answers the memory manager's `_IO_MMAP` message with its own shared-memory object (`_IO_MMAP_REPLY_FLAGS_SERVER_SHMEM_OBJECT`), so the client maps the driver's page, not a copy. A sequence lock keeps each copy whole: the writer makes a counter odd, writes, and makes it even, and a reader keeps a copy only if the counter was the same even number before and after. `client::MappedReader` reads it from Rust, and `imu_shared_read` in `include/sensor_devctl.h` from C. The sampled IMU stores each tick's latest sample, the same one `DCMD_IMU_SAMPLE` gives, except that `zero_gyro` and `reset_gyro` reach the page only at the next tick: over 3 s, 1501 pairs of a mapped and a devctl sample with the same number were identical. A writer that stored a record with every word the same, over and over, was read 19 million times from C and 243 million from Rust in other processes, with no torn copy; with the recheck taken out, the C reader got 1.28 million torn copies in 20.8 million. Built with `-O2`, the C reader made 83 million copies, none torn. Mapping and unmapping 60,000 times left the driver's memory as it was. A mapping to write, to execute, past the page or at an offset is refused, and so is one through an open for writing only. The limits: the page holds only the latest record, and it changes no faster than the driver stores it (100 times a second for the IMU). A read retries while a store is in progress and gives up after 100 tries, returning nothing (`None` in Rust, `EAGAIN` in C), which the caller treats as "try again". That is rare at the IMU's rate, but a writer storing back to back keeps the page mid-store nearly all the time: a C reader then got 1050 copies and gave up 2.4 million times. Who may map is checked at open and at `mmap`, but a mapping, once made, can't be taken back; it outlives the open and the driver, whose counter then stops, so a client that cares watches it move. A driver that restarts has a new page, and its clients map again.
- **A high-priority client is not held up by low-priority ones.** One thread answers every request. QNX receives requests in priority order and raises the server's thread to the priority of a more urgent client as soon as that client sends (message-driven priority inheritance, in the System Architecture guide), so the request in progress finishes ahead of anything below that client. With four busy loops at priority 10 on the Pi's four cores, and two clients at 10 asking for the IMU's largest reply back to back, a client at 30 was answered within 29 µs in 2501 requests; the same client at 10 waited up to 11 ms. What it waits for is the rest of the request in progress, so a driver keeps its requests short and does slow work on a thread of its own, as the IMU does. A slow request would still hold up every client: this crate has no pool of request threads.
- **A typed interface beside the text file.** `Resource::devctl` answers devctl commands; the C library's generic commands are answered first, and an unknown command reaches the client as `ENOTTY`. The commands are declared twice: in `src/proto.rs` for Rust, and in `include/sensor_devctl.h` for C. The layout check compiles the header on the target, so the two can't drift. `DCMD_IMU_SAMPLE` gives an `imu_sample_t`: temperature in m°C, acceleration in µg, rotation in m°/s and the sample's number. `DCMD_IMU_BATCH` gives the samples after a given number, up to 40, each with its time. `DCMD_SENSOR_STATS` gives the deadline record, and the demonstration sensor has `DCMD_SENSOR_READING` and `DCMD_SENSOR_SET_OFFSET`. `client::SensorClient` and `sensorctl` use them from Rust, and `tests/c/c_client.c` uses them from C.
- **A crashed driver comes back, and its clients carry on.** On QNX a driver is an ordinary process. Killing it takes down nothing else, and its path goes with it. `supervise -- ./imu …` starts the driver again whenever it ends. `watch --reconnect` notices a dead driver even while waiting in `poll` (a dead server never wakes a poll), reopens the path, and goes on. On the Pi, a `SIGKILL` mid-run left the client without a sample for 115 to 120 ms over seven runs, three on the IMU: the 100 ms restart pause, the first 10 ms sample, and the driver's start. A panic inside one request is smaller still. That write fails with `EIO`, and the same driver goes on serving, with no restart.
- **Directories come from the path names.** A server that attaches `/dev/sensors/temp0` and `/dev/sensors/temp0-stats` gets a directory `/dev/sensors` with no code of its own: QNX's path manager lists the names attached under a prefix, as it does for io-spi's `/dev/io-spi/spi0/`. `ls`, `find` and `cd` work on it, and it goes with the last path under it. A server that wants to make up its entries as clients ask, rather than attach each one, would need its own directory node; none here does.
- **Who may open a path is set like a file's.** `Server::attach_with(path, resource, Access::mode(0o664)?.owned_by(0, gid))` serves the path with that mode, owner and group, and the C library checks every open against them. By default a path is root's to write and everyone's to read. A mode that grants writing to a resource that takes no writes is refused, as is anything beyond the permission bits. The sensor takes `--access 664:0:<gid>`, so a group of calibration tools may set the offset and everyone else may only read. On the Pi, a user outside the group gets `Permission denied` when opening for write, and the offset stays.
- **SPI behind a trait.** `SpiBus` is one full-duplex transfer. `QnxSpi` drives a QNX io-spi device such as `/dev/io-spi/spi0/dev0` through `DCMD_SPI_SET_CONFIG` and `DCMD_SPI_DATA_XCHNG`, in the SPI mode and clock the driver asks for. `SimSpiRegisters` is a simulated register device, so a driver can be tested on any machine, with no hardware.
- **Every hand-written C layout is checked on the target.** `src/sys.rs` declares the C structures by hand: sizes, offsets and constants. The `layout` binary prints all of them, `tests/layout/probe.c` prints the same names from the C headers, and `tests/pi/layout-check.sh` fails on any difference.

## Layout

| Path | What it is |
|---|---|
| `src/access.rs` | a path's mode, owner and group (any host) |
| `src/content.rs` | the `Resource` trait and the per-open snapshots (any host) |
| `src/pace.rs` | a fixed-rate tick's deadline record, and `run_every`, a thread's fixed-rate loop (any host) |
| `src/history.rs` | the last samples by number, for clients that want every one (any host) |
| `src/proto.rs` | the drivers' devctl commands and structures (any host) |
| `src/client.rs` | `SensorClient`, the devctl interface from Rust, and `MappedReader`, a mapped path's record (QNX) |
| `src/mapped.rs` | a mapped path's page: the record's writer and readers, and their sequence lock (any host) |
| `include/sensor_devctl.h` | the same commands for C |
| `src/server.rs` | the resource manager (QNX) |
| `src/spi.rs` | `SpiBus`, `read_registers`, `SimSpiRegisters` (any host); `QnxSpi` (QNX) |
| `src/icm42688.rs` | the ICM-42688 IMU driver, its calibration and a simulated IMU (any host) |
| `src/sensor.rs` | a demonstration sensor's register map on SPI and a simulated device for it (any host) |
| `src/sys.rs` | the C declarations (QNX) |
| `examples/counter.rs` | the smallest useful driver: a read counter you can set |
| `examples/ticker.rs` | a live path changed from a plain thread of the driver's own |
| `examples/mapped.rs` | a mapped path stored over and over, for the torn-read check |
| `src/bin/hello.rs` | `/dev/hello`, a fixed message |
| `src/bin/imu.rs` | `/dev/imu0`, the IMU on SPI or simulated |
| `src/bin/sensor.rs` | `/dev/sensor0`, the demonstration sensor, simulated or on SPI |
| `src/bin/layout.rs` | prints the declarations for the layout check |
| `src/bin/watch.rs` | a client that waits in `poll` for each new reading |
| `src/bin/sensorctl.rs` | an IMU sample, every sample, a reading, stats and offset through devctl; the mapped sample |
| `src/bin/supervise.rs` | starts a driver again whenever it ends |
| `tests/c/c_client.c` | a C client of the Rust driver |
| `tests/pi/` | checks run on the target |
| `demo/demo.sh` | the demonstration, scene by scene |
| `docs/architecture.svg` | the diagram above |

## The sensors

### The IMU

A Sysrox SRX-IMU00-DEV board carries a TDK ICM-42688: a 3-axis accelerometer and a 3-axis gyroscope with a temperature sensor. The board is built for SPI. It goes on the Pi's SPI0: SCLK on header pin 23, MOSI on 19, MISO on 21, chip select CE0 on 24, power on 3.3 V. `imu` reads it in SPI mode 0 at 1 MHz.

The part reads `0x47` from its identity register, as an ICM-42688-P should. During bring-up it read `0x4c` instead. It also answered a multi-byte read with bytes that differed from the same registers read one at a time, and driving the SPI pins in software gave the same wrong burst. Most likely the part was stuck in a bad state all along: on 9 December its identity read a different value on almost every read, and constant registers flipped bits. Rebooting the Pi restarted the part and cleared it. Unplugging only the IMU's power wire does not restart the part, probably because it draws power through its signal pins. Since then, the identity reads `0x47` 200 times in 200. A 14-byte burst of the data registers, read with the sensors stopped, equals the same registers read one at a time, 50 times in 50. With the sensors running, the two ways give the same mean over 300 samples each.

So the driver reads a sample as one burst of all 14 data registers. It reads bursts until two in a row agree, so a sample updating mid-read can't tear it: a still sample takes two transfers, where reading one register at a time took 21. It accepts only `0x47`. If the identity is wrong or scatters, reboot the Pi, which restarted the part here.

Sampled, the driver reads the part's FIFO instead, on a thread of its own, so no request waits for SPI. Each 16-byte entry holds one sample and a timestamp of the part's clock, and one transfer carries up to 15 entries. The driver numbers the samples by their timestamps, so a sample the FIFO dropped leaves a gap in the numbers rather than going unnoticed. `--rate-hz` takes only the rates the part offers: 25, 50, 100, 200, 500, 1000 or 2000.

### Reading SPI while processes start

Starting processes made SPI reads go wrong, even with the driver at a higher priority. Reads of registers that never change came back as zeros, from some byte on to the end, and never with single bits flipped: the part had stopped answering mid-transfer. That is what happens when chip select drops while the clock goes on, and it was worse the faster the clock. Two loops started `cat` 3000 times while a client took every sample at 2 kHz, for 25 to 40 s:

| SPI clock | FIFO reads refused as misread | Samples delivered | Samples lost |
|---|---|---|---|
| 8 MHz | 1345 | 50000 | 27288 |
| 2 MHz | 1 | 50000 | 299 |
| 1 MHz | 1 | 40000 | 0 |

With no processes starting, 8 MHz read 145,570 bursts of up to 12 bytes with 1 wrong. The cause is in QNX's SPI driver for the Pi 5, `spi-dwc`, whose source ships in the Pi 5 BSP (`src/hardware/spi/dwc`). It is a controller driver of the SPI Driver Development Kit: it implements the kit's `spi_init` and `xfer` entry points and links against the SDP's `libio-spi.a`. The controller sends what its 64-byte FIFO holds while a part is selected, and drops chip select when the FIFO runs dry. The driver leaves the part selected from one transfer to the next and fills the FIFO while the controller is already sending: the first 32 bytes at once, the rest from a thread that the controller's interrupt wakes (`InterruptAttachEvent`). So a driver held up for longer than the bytes already in the FIFO take on the wire splits the transfer, and the part takes the rest as a new command: while it writes the first bytes, that is about one byte's time, 1 µs at 8 MHz; in the middle of a long read, nearer a quarter of a millisecond at 1 MHz (the kernel trace below). Reading registers that never change 50,000 times at 8 MHz while processes started, in bursts of 3 to 48 bytes, 123 bursts went wrong, every one of them zeros from some byte on: most from the first or second data byte, during the first fill, and some of the 48-byte bursts from byte 37 on, once the thread had to refill. A rebuilt `spi-dwc` that deselects the part, writes a transfer that fits the FIFO whole, and only then selects the part read the same 50,000 bursts twice with none wrong; the change is in [`patches/spi-dwc-cs.patch`](patches/spi-dwc-cs.patch). It cannot help a transfer longer than the FIFO, which is still refilled from the thread, and the driver's DMA code is compiled out of the shipped binary (`DW_DMA`), so the `dma_thld` option is accepted and ignored. So `imu` keeps the clock at 1 MHz, where a byte takes 8 µs, and guards against what still gets through. A read sends `0xff` as filler, so the second half of a split transfer reads a register rather than writing one: with `0x00` filler, a split read had changed the part's settings. A FIFO entry whose header or timestamp step is wrong is refused, the FIFO is flushed, and the samples missed show as lost.

A kernel trace showed what still split reads at 1 MHz. With the sampler at 20, as it was, four busy loops at 10 on the Pi's four cores, and a client started with `on -p 30`, about one client start in two cost one misread and about 24 samples. `tracelogger` recorded a second of kernel events around each start, and `traceprinter` decoded them. The FIFO is refilled not by `spi-dwc`'s interrupt thread, at 254, but by its request thread, at the priority it inherits from its client: the sampler's 20. The interrupt thread only wakes it, about every 8 µs during a 1.9 ms read of 241 bytes. In both misreads the request thread was ready but not running, on CPU 0, for 336.5 and 247.5 µs. CPU 0 was running the SD card's driver, `devb-sdmmc`, at 30: the client's new process and `procnto`'s loader, both at the client's 30, were reading its program from the card, and the driver took their priority. The other three cores went on running the busy loops at 10, with no thread switch during the 336 µs. In the same traces, reads held up for 14 to 25 µs every 50 ms by the display driver, `drm-rpi5`, and one held up for 228 µs, came back whole, so mid-read a hold-up must last about a quarter of a millisecond to split a read at 1 MHz. The sampler now runs at 50, above the work a client's start causes: with the same load, 8 of 20 client starts lost samples with the sampler at 20, and none of 20 at 50.

### The demonstration sensor

`src/sensor.rs` defines a small temperature sensor's register map on SPI: an identity register, a 16-bit temperature and a control register. It also has a simulated device that answers to the map. `sensor --sim` serves it with no hardware attached, and the checks that need no sensor use it. `sensor --spi <device>` would drive a real part with the same map, but none has been wired, so that path is untested.

## Building

The QNX Software Development Platform 8.0 ships the Rust toolchain (Ferrocene), with targets `aarch64-unknown-qnx` and `x86_64-pc-qnx`.

Everything here was built on a Linux host with QNX SDP 8.0 and its Ferrocene toolchain (Ferrocene 26.08.0, rustc 1.97.1), and run on a Raspberry Pi 5 with QNX 8.0.0, not QEMU: the IMU needs the board's SPI bus. The `--sim` modes run anywhere.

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

Copy `target/aarch64-unknown-qnx/release/{hello,sensor,imu,layout,watch,sensorctl,supervise}`, `…/release/examples/{counter,ticker,mapped}`, `target/probe`, `target/c_client` and `tests/pi/*.sh` to one folder, then run as root:

```sh
./layout-check.sh    # the Rust declarations match the C headers
./hello-check.sh     # /dev/hello: cat, short reads, a refused write, gone with the server
./sensor-check.sh    # /dev/sensor0: readings change per open, short reads give one whole reading,
                     # an offset write shifts later readings, a bad write is refused
./sampled-check.sh   # 100 Hz from a timer: poll wakes for 50 new readings, no deadline missed;
                     # a path changed from another thread wakes poll too;
                     # served under /dev/sensors/, the paths list as a directory
./devctl-check.sh    # the typed interface from Rust and C agrees with the text file; ENOTTY elsewhere
./recover-check.sh   # SIGKILL mid-run: restarted, the client reconnects; a panic fails one write only
./access-check.sh    # mode, owner and group: who may read and write, per user (needs qnxuser and user1)
./counter-check.sh   # the example does what its comment shows
./imu-check.sh       # the IMU, flat and still: five samples of about 1 g; /dev/imu0 gives fresh ones
./imu-sampled-check.sh  # the IMU at 100 Hz under supervise: poll, no deadline missed, devctl from
                     # Rust and C, zero_gyro, a refused write, SIGKILL recovered, a panic fails one write
./imu-fifo-check.sh  # the IMU at 2 kHz through its FIFO: 4000 samples in order, none lost, about 1 g,
                     # the latest 40 from C, the sampler at priority 50, no deadline missed, no FIFO read misread;
                     # an unoffered rate refused
./priority-check.sh  # the IMU under busy loops and low-priority clients: a client at priority 30
                     # is answered within 1 ms every time, where the same client at 10 is not
./mmap-check.sh      # mapped paths: no torn copy from C or Rust readers as another user; the IMU's
                     # mapped sample is about 1 g and matches devctl's; mappings to write, to execute,
                     # past the page or through a write-only open are refused; a plain path can't be mapped
                     # (needs qnxuser)
```

The five IMU checks need the board wired as above and lying still. On a Raspberry Pi 5 running QNX 8.0, all thirteen pass. All 128 declarations match the C headers, the drivers' header and io-spi's included. With the IMU at 100 Hz, `poll` woke for 50 new samples in 488.5 ms, no tick missed a deadline, and `zero_gyro` took the gyroscope's rates, each the mean of 20 samples at rest, from -0.511, -0.051 and -0.162 °/s to -0.005, 0.008 and -0.014; the check also proves the rates were off by more than 0.2 °/s before it. At 100 Hz, `poll` woke for 50 new readings in 487.3 ms, and 65 ticks missed no deadline, and `offset_mC -100000` takes a reading of 20750 m°C to -79250.

## The demonstration

`demo/demo.sh` runs the whole story on the target in thirteen scenes, for a recording, on the real IMU. It checks the layout, then serves the IMU at 100 Hz under `supervise` and shows `poll` wake-ups 10 ms apart. It asks for the board to be tilted while samples stream, so gravity moves between the axes. It shows the deadline record, devctl from Rust and from C, the gyroscope's calibration and a refused write. Then it kills the driver mid-run while a client reads, and injects a panic into one request. Then it serves the IMU at 2 kHz and takes 4000 samples from Rust and the latest 40 from C. A client then maps the driver's page and reads the latest sample from memory, as another user, and times a mapped read against a devctl request; mappings to write or execute are refused. Last, it takes 4000 more while four busy loops run at the clients' priority. Copy it beside the binaries and run it as root. `DEMO_PAUSE=0` runs it without the pauses between scenes, and `DEMO_TILT` sets the seconds given to tilting (5). A dry run on the Pi passed every scene. The client went 118.9 ms without a sample across the kill, and with the busy loops running, no tick was missed. With the sampler at 20, as it was then, 9 of 19 runs of that step lost 23 to 49 samples, because the client's start held up QNX's SPI driver mid-read; with the sampler at its present 50, that load lost none in 20 client starts (see *Reading SPI while processes start*).

## License

MIT: see [LICENSE](LICENSE).
