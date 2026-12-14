# Devpost write-up (draft)

The owner edits this before submitting: names, links and the video are theirs to add. Every number below comes from a run on the Raspberry Pi 5 named in the README.

**Category:** Low-level Software.

## Inspiration

On QNX a device driver is an ordinary process: it registers a path such as `/dev/sensor0` and answers the open, read, write and devctl messages that clients' file calls send it. That design is what makes QNX systems survive a faulty driver. The C library for it, `iofunc` and `resmgr`, works through function tables, opaque structures and hand-kept offsets: exactly the code where one wrong offset corrupts memory. QNX 8.0 now ships a Rust toolchain. We wanted a driver writer to get the QNX model without writing any unsafe code.

Robots, medical devices and vehicles read sensors through drivers like this one. On QNX each driver is its own process, so one that crashes is restarted while the rest of the system keeps running. The hard part is the C code that glues a driver to the operating system, where one wrong offset corrupts memory. Rust removes that class of bug, but a team moving to it still needs the QNX model: paths, messages, priorities, deadlines. This crate gives them both, and shows it on the kind of part these systems use, an IMU sampled at 2 kHz with every sample timed and accounted for. QNX is the right base because the guarantees a sensor driver needs are its own: a sampler thread at a priority above its clients, timers that report every missed deadline, and a driver that comes back after a crash in about 120 ms, while its clients reconnect.

## What it does

`qnx-resmgr` is a Rust crate for writing QNX 8.0 resource managers in safe Rust, with an SPI layer for the sensors behind them. Its showcase is a real sensor: a 6-axis IMU (TDK ICM-42688) on the Raspberry Pi 5's SPI bus, served as `/dev/imu0`. A driver is a type implementing one trait:

```rust
impl Resource for Imu {
    fn content(&mut self) -> io::Result<Vec<u8>> {
        Ok(self.0.sample()?.line().into_bytes())
    }
}
```

`cat /dev/imu0` gives `temp_c 23.60 accel_g -0.0586 0.0156 1.0112 gyro_dps -1.04 -0.12 0.00`: the board lying flat, 1 g on z.

Each of the following was checked on the Pi:

- **Reads that don't tear.** Each open keeps its own snapshot, so a client reading in small pieces gets one whole reading.
- **Writes arrive whole, or are refused with the reason.** `echo zero_gyro > /dev/imu0` calibrates the gyroscope; a bad command gets `EINVAL`.
- **Fixed-rate sampling with a deadline record.** From a QNX timer on the server's thread, or from a thread of the driver's own, as the IMU does. Its sampler at 100 Hz missed no deadline in 1105 ticks, each 285 to 312 µs late: a steady offset from the system clock's 1 ms tick, and 27 µs of jitter.
- **`poll` and `select` wake a client for each new sample.**
- **Every sample at 2 kHz.** The part queues its samples in a FIFO, a thread of the driver's own empties it 100 times a second, and a client asks for every sample after the last one it has. 4000 came in order with none lost, timed by the part's own clock. No request waits for SPI: the longest of 1.7 million took 29 µs.
- **High-priority clients go first.** QNX receives requests in priority order and raises the server's thread to the priority of the most urgent client waiting on it. With every core busy at priority 10 and two clients at 10 asking back to back, a client at 30 was answered within 29 µs in 2501 requests; at 10 the same client waited up to 11 ms.
- **The latest sample from shared memory, with no message.** A client maps `/dev/imu0` read-only and copies the latest sample from the driver's own page: 13 ns a read, where a devctl request takes 8 µs. A sequence lock keeps each copy whole. Readers in other processes made 19 million copies from C and 243 million from Rust of a page stored over and over, with none torn; with the recheck taken out, 1.28 million of 20.8 million were torn. Mappings to write are refused.
- **A typed devctl interface, declared once for Rust and once for C.** Both declarations are checked against each other on the target. A C program reads the IMU from the Rust driver.
- **Crash recovery.** We killed the IMU driver with `SIGKILL` mid-run: `supervise` restarted it, and the client reconnected after a 115 to 120 ms gap. A panic inside one request fails that request only, with `EIO`, and the driver keeps serving.
- **Permissions like a file's.** A path is served with a mode, owner and group; on the Pi a user outside the writers' group gets `Permission denied`.
- **SPI behind a trait.** The real bus uses io-spi's devctl commands. A simulated register device lets the same driver code be tested on any machine.

## How we built it

- **The C interface by hand.** The declarations are written by hand in `src/sys.rs` instead of generated. The program `layout` prints every size, offset and constant the Rust side assumes. A small C program, compiled with `qcc` against the real QNX headers, prints the same names. A check on the target fails on any difference; all 128 match.
- **No unsafe code in a driver.** The drivers have none; the unsafe code sits where the library calls C: the resource manager, the C declarations, and the SPI and client devctl calls, and in the shared page's memory access.
- **Unit tests on Linux.** The crate's platform-independent parts (snapshots, the deadline record, the devctl encoding, the shared page's sequence lock, the SPI simulation, the IMU driver against a simulated IMU) run 59 tests on a Linux machine.
- **Target checks.** Thirteen shell checks run on the Pi as root, five of them on the real IMU.
- **Toolchain.** QNX SDP 8.0 with the Ferrocene Rust toolchain, target `aarch64-unknown-qnx`.

### Where it uses QNX

- **Resource manager:** `src/server.rs`. `Server::attach` registers a path with `resmgr_attach` and fills an `iofunc_attr_t` with the path's mode, owner and group. Read, write, devctl and notify go through the crate's handlers; `Path::changed` calls `iofunc_notify_trigger`, which is what wakes `poll` and `select`.
- **Timers and pulses:** `Server::every` arms a `timer_create` timer whose event is a pulse attached with `pulse_attach`, so ticks arrive on the server's own channel. `Server::on_wake` and `Waker::wake` (`MsgSendPulse`) let the IMU's sampler thread wake waiting clients. `set_thread_priority` gives that thread priority 50.
- **The C declarations:** `src/sys.rs`, written by hand. `src/bin/layout.rs` prints every size, offset and constant Rust assumes; `tests/layout/probe.c`, compiled with `qcc` against the QNX headers, prints the same; `tests/pi/layout-check.sh` compares them on the target.
- **Shared memory:** `attach_mapped` in `src/server.rs` creates a `shm_open(SHM_ANON)` object and answers `_IO_MMAP` with `iofunc_mmap_ext` and the extended reply's `_IO_MMAP_REPLY_FLAGS_SERVER_SHMEM_OBJECT`, so the memory manager maps the driver's own object for the client. `src/mapped.rs` is the page's format and sequence lock.
- **devctl interface:** `src/proto.rs` for Rust and `include/sensor_devctl.h` for C. `tests/c/c_client.c` is a C client of the Rust driver.
- **io-spi:** `QnxSpi` in `src/spi.rs` sends `DCMD_SPI_SET_CONFIG` and `DCMD_SPI_DATA_XCHNG` to `/dev/io-spi/spi0/dev0`, the client interface the SPI DDK documents for a device on the bus. The IMU driver is `src/icm42688.rs` and `src/bin/imu.rs`. No DDK covers sensors, so the IMU is served as a path through `iofunc` and `resmgr`.
- **QNX's own SPI driver, a DDK driver:** `patches/spi-dwc-cs.patch` changes `spi-dwc` from the Pi 5 BSP (`src/hardware/spi/dwc`). `spi-dwc` is an SPI DDK controller driver: its `spi_init` fills in the `bus->funcs` entry points, and it links against the SDP's `libio-spi.a`. The patch changes `dw_xfer`, its `xfer` entry point. The patched driver was rebuilt from the BSP with the SDP and tested on the Pi.
- **Crash recovery:** `src/bin/supervise.rs` restarts a driver that dies.
- **On the target:** the thirteen `tests/pi/*-check.sh` scripts, and `demo/demo.sh`, which runs the features one scene at a time.

## Challenges we ran into

- **The sensor wasn't what its label said.** The IMU board never answered on I2C: a scan of every address, through QNX's driver and by driving the pins in software, found nothing. Its maker's page calls it an SPI board. On SPI it answered, but with an identity of `0x4c` where the ICM-42688-P has `0x47`, and its multi-byte reads returned bytes that differ from the same registers read one at a time. Driving SPI in software gave the same wrong bytes, which cleared QNX's SPI driver. So the driver read one register per transfer. Later the identity began to change from read to read. Rebooting the Pi restarted the part, and since then it reads `0x47` and its bursts match the registers read one at a time. The part had most likely been stuck in a bad state since bring-up. The driver now reads a sample in one burst, reading again until two bursts agree so a sample can't tear.
- **SPI reads that broke when processes started.** Reading every sample at 2 kHz, the driver lost a third of them at an 8 MHz SPI clock whenever other processes were starting, even at a higher priority. The bad reads were all zeros from some byte on: the part had stopped answering mid-transfer, as it does when chip select drops. QNX's SPI driver for the Pi 5 leaves the part selected between transfers and fills the controller's FIFO, partly from a thread, while the controller is already sending, so a driver held up for longer than the bytes already queued take on the wire splits the transfer: one byte's time while the first bytes go in. Its source is in the BSP: a rebuilt driver that deselects the part while it fills the FIFO had no bad read in 100,000 under the same load, where the shipped one had 123 in 50,000. With `0x00` as filler, a split read had even rewritten the part's settings. The driver now sends `0xff` as filler, so a split read can only read, refuses an entry whose header or timestamp is wrong, and runs SPI at 1 MHz, where the same load lost no sample in 40,000.
- **Requests waiting behind the sensor.** At 1 MHz, emptying the FIFO took about 3 ms of every 10 ms tick, on the server's one thread, so one request per tick waited up to 2.8 ms. The SPI reads moved to a thread of their own, which hands each tick's samples over under a lock held for microseconds and wakes waiting clients through a pulse to the server's thread. The longest wait fell to 29 µs, and the requests answered rose by 30%. The thread runs above the clients' 10: with four busy loops at 10, a sampler at 10 missed 114 of 223 ticks, and at 20 it missed none in 1242.
- **Finding a dead driver.** A `poll` on a dead driver's connection never returns ready; it only times out. The client therefore touches the connection between short polls to notice that the driver is gone.
- **Timer pulses.** We put them on the server's own channel, so ticks and client requests take turns on one thread and share state without a lock.
- **The C library's write default.** `iofunc`'s default handler for a write accepts it and drops the data. The crate refuses writes unless the resource opts in.

## Accomplishments that we're proud of

- **Measured on the target.** Every feature is checked by a script on the Pi, not only in unit tests, and every number in the README comes from a run there. The load, latency and priority figures come from runs made for them, outside the thirteen checks.
- **Drivers in plain Rust.** A driver in this crate is ordinary safe Rust, and still a native QNX resource manager that any C program can use.

## What we learned

- **Cost of a restart.** It is small, but it can be measured: about 120 ms here, mostly the restart pause we chose.
- **Hand-written FFI is workable** when a target-side check keeps it honest.
- **Test under load.** On an idle system the SPI driver misread one burst in 145,570; starting processes alongside showed its fault in seconds.
- **A kernel trace answers what counting can't.** With the sampler at 20, a client started at priority 30 cost a misread about every other time. `tracelogger` showed why: QNX's SPI driver refills its FIFO at the priority it inherits from the sampler, and the SD card's driver, loading the client's program at the client's 30, held it off CPU 0 for up to 336 µs while the other cores ran busy loops at 10. Raising the sampler to 50 took the misreads from 8 in 20 client starts to none in 20.

## What's next

- **SPI at 8 MHz under load.** A small change to QNX's Pi 5 SPI driver, deselecting the part while the FIFO is filled, removed every bad read of up to 48 bytes in a test build ([`patches/spi-dwc-cs.patch`](../patches/spi-dwc-cs.patch)); we would report it to QNX. A transfer longer than the 64-byte FIFO is still refilled from a thread, so the IMU would also have to read at most three FIFO entries a transfer, which is untested.
- **Threaded servers.** One thread answers every client. A high-priority client waits only for the rest of the request in progress, which QNX finishes at that client's priority, but a slow request would still hold up every client. A pool of threads would let requests to different paths run at once. The C library already serializes requests to one path, so that path's requests would still wait for each other.

## Built with

Rust (Ferrocene), QNX SDP 8.0, QNX Neutrino 8.0, Raspberry Pi 5, TDK ICM-42688 IMU (Sysrox SRX-IMU00-DEV), C (`qcc`).
