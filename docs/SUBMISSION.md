# Devpost write-up (draft)

The owner edits this before submitting: names, links and the video are theirs to add. Every number below comes from a run on the Raspberry Pi 5 named in the README.

## Inspiration

On QNX a device driver is an ordinary process: it registers a path such as `/dev/sensor0` and answers the open, read, write and devctl messages that clients' file calls send it. That design is what makes QNX systems survive a faulty driver. The C library for it, `iofunc` and `resmgr`, works through function tables, opaque structures and hand-kept offsets: exactly the code where one wrong offset corrupts memory. QNX 8.0 now ships a Rust toolchain. We wanted a driver writer to get the QNX model without writing any unsafe code.

## What it does

`qnx-resmgr` is a Rust crate for writing QNX 8.0 resource managers in safe Rust, with an I2C layer for the sensors behind them. A driver is a type implementing one trait:

```rust
impl Resource for Temperature {
    fn content(&mut self) -> io::Result<Vec<u8>> {
        Ok(sensor::reading_line(self.0.millicelsius()?).into_bytes())
    }
}
```

Each of the following was checked on the Pi:

- **Reads that don't tear.** Each open keeps its own snapshot, so a client reading in small pieces gets one whole reading.
- **Writes arrive whole, or are refused with the reason.** For example, `EINVAL` for a bad setting.
- **Fixed-rate sampling from a QNX timer, with a deadline record.** At 100 Hz, no deadline was missed.
- **`poll` and `select` wake a client for each new sample.**
- **A typed devctl interface, declared once for Rust and once for C.** Both declarations are checked against each other on the target. A C program reads the Rust driver.
- **Crash recovery.** We killed the driver with `SIGKILL` mid-run: `supervise` restarted it, and the client reconnected after a 118 to 120 ms gap. A panic inside one request fails that request only, with `EIO`, and the driver keeps serving.
- **Permissions like a file's.** A path is served with a mode, owner and group; on the Pi a user outside the writers' group gets `Permission denied`.
- **I2C behind a trait.** The real driver uses the QNX I2C master's devctl commands. A simulated bus lets the same driver code be tested on any machine.

## How we built it

- **The C interface by hand.** The declarations are written by hand in `src/sys.rs` instead of generated. The program `layout` prints every size, offset and constant the Rust side assumes. A small C program, compiled with `qcc` against the real QNX headers, prints the same names. A check on the target fails on any difference; all 85 match.
- **No unsafe code in a driver.** All unsafe code sits in two files.
- **Unit tests on Linux.** The crate's platform-independent parts (snapshots, the deadline record, the devctl encoding, the I2C simulation) run 36 tests on a Linux machine.
- **Target checks.** Seven shell checks run on the Pi as root.
- **Toolchain.** QNX SDP 8.0 with the Ferrocene Rust toolchain, target `aarch64-unknown-qnx`.

## Challenges we ran into

- **Finding a dead driver.** A `poll` on a dead driver's connection never returns ready; it only times out. The client therefore touches the connection between short polls to notice that the driver is gone.
- **Timer pulses.** We put them on the server's own channel, so ticks and client requests take turns on one thread and share state without a lock.
- **The C library's write default.** `iofunc`'s default handler for a write accepts it and drops the data. The crate refuses writes unless the resource opts in.

## Accomplishments that we're proud of

- **Measured on the target.** Every claim in the README is checked by a script on the target, not only in unit tests.
- **Drivers in plain Rust.** A driver in this crate is ordinary safe Rust, and still a native QNX resource manager that any C program can use.

## What we learned

- **Cost of a restart.** It is small, but it can be measured: about 120 ms here, mostly the restart pause we chose.
- **Hand-written FFI is workable** when a target-side check keeps it honest.

## What's next

- **A real sensor.** Its register map is a new type over the same `RegisterDevice` trait.
- **Threaded servers.**
- **More iofunc messages:** directories and `mmap`.

## Built with

Rust (Ferrocene), QNX SDP 8.0, QNX Neutrino 8.0, Raspberry Pi 5, C (`qcc`).
