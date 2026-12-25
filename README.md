# pulsr

pulsr transports time-series samples in fixed-size batches and processes sliding windows without heap allocations after setup.

[![crates.io](https://img.shields.io/crates/v/pulsr.svg)](https://crates.io/crates/pulsr) [![docs.rs](https://docs.rs/pulsr/badge.svg)](https://docs.rs/pulsr) [![Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE) ![no_std + alloc](https://img.shields.io/badge/no__std-alloc-success.svg)

## Installation

Rust 1.81 or later is required. Install the core from crates.io with no default features.

```toml
[dependencies]
pulsr = { version = "0.2.1", default-features = false }
```

## How data moves

1. **Set up once.** Choose `channel` for raw values, `channel_tracked` for batch IDs and time bounds, or `channel_soa` for a timestamp per sample. Attach stages and a sink. Call `build()` to validate the configuration and allocate stage storage. Allocate the queue separately.
2. **Process repeatedly.** A queue copies each incoming batch once. A drain lends up to two contiguous regions in FIFO order, including across a wrap. Each loan ends when the callback returns. A pipeline can also accept frames directly through `push`.

Built-in `push`, `process`, `send`, `drain_*`, and `latest()` paths do not allocate. Windows, FFT workspaces, and the latest state reuse their own storage. Custom stages and sinks must follow the same rule to preserve this guarantee. The application supplies the allocator, threads, clock, and I/O.

## Sizing a pipeline

B, C, N, and H must be positive powers of two. All lengths below count samples per column.

- **B — batch size.** Enqueue exactly B samples. Direct `push` accepts any nonempty multiple of B. Both SoA columns must have the same length.
- **C — unread capacity.** Choose C ≥ B. With `.window(N, H)`, choose C ≥ max(B, N).
- **N — window size.** N may be smaller than B. A real FFT requires N ≥ 2 and produces N/2 + 1 complex bins from DC through Nyquist. Without a window stage, pass exactly B samples per FFT.
- **H — hop.** Choose H ≤ N. Consecutive windows share N − H samples.
- **D — output bands.** Any integer from 1 through N/2 + 1 is valid, including 97. Match the sink dimension to D. Used independently, `LatestStateSink` accepts any positive dimension.

A local queue stores C values and C/B metadata records. SPSC reserves twice that space plus shared counters so a consumer can hold a snapshot while acquisition continues. SoA adds one `u64` timestamp per physical sample. A window reserves N samples and N/min(B, H) metadata records. Budget separately for alignment padding and optional FFT workspaces.

## Features and targets

| Cargo feature | Capability | External dependencies | Works without `std` |
|---|---|---|---|
| `default = []` | Local queues, tracked batches, sliding windows, latest state | None | Yes, with `alloc` |
| `simd` | 64-byte base alignment and vector kernels where supported | None | Yes |
| `timeseries` | Paired timestamp and value columns | None | Yes |
| `spsc` | Single-producer, single-consumer queues | None | Yes, with pointer-width compare-and-swap (CAS) |
| `fft` | Real FFT, weighting, and band reduction | `realfft` and `dasp_window` | No, enables `std` |
| `std` | Standard library and runtime AVX2 detection with `simd` | None | No |

| Target family | Transport | Spectral processing |
|---|---|---|
| Desktop Linux, macOS, Windows on x86-64 or ARM64 | Local and SPSC | FFT with `std` |
| iOS and Android with CAS | Local and SPSC | FFT with `std` |
| Edge Linux on ARMv7, ARM64, or RISC-V with CAS | Local and SPSC | FFT with `std` |
| Bare-metal Cortex-M4/M7 or RISC-V32IMAC with CAS | Local and SPSC with an allocator | Windowing only |
| Bare-metal Cortex-M0 (`thumbv6m-none-eabi`) | `LocalBipBuffer` or `LocalSoaBipBuffer` with an allocator. Disable `spsc`. | Windowing only |

These are capability requirements. Cross-compilation alone does not establish timing on a device.
With `simd`, a region starting partway through a column retains 64-byte alignment when the batch stride in bytes is a multiple of 64.

## Backpressure, recovery, and polling

| Condition | What the caller should expect |
|---|---|
| `RejectNewest` | A full queue returns `PulseError::Full` without accepting the batch. |
| `SkipOldest` | A full queue evicts one unread batch. A pinned SPSC collision still returns `Full`. Retry the same input or record its loss. Only evictions increment `skipped_batches()`. |
| Empty or closed queue | A drain returns a sample count, including `Ok(0)` while open and empty. After producer drop, drain pending samples until `PulseError::Disconnected`. After consumer drop, new pushes return `Disconnected`. |
| Local sink error | The queue retains the rejected region and any later region. Earlier downstream effects remain visible. Replaying a region may repeat work. |
| SPSC sink error | A drain detaches the whole snapshot first. The rejected region and any unvisited remainder are discarded. An RAII guard releases the pin on return or panic unwinding. Later admissions remain queued. |

Configuration errors include `NotPowerOfTwo`, `InvalidWindow`, and `InvalidCapacity`. A partial batch or mismatched columns return `InvalidBatchLength`. An unexpected DSP or sink dimension returns `DspLengthMismatch`. Sink errors propagate to the caller, including `Disconnected`. If windows must never span a gap, check incoming batch IDs and reset the window stage before processing a discontinuity.

`LatestStateSink` copies a valid D-element frame in O(D). Poll `updates()` to detect changes and borrow `latest()` in O(1) without consuming it. Reads return `None` before the first write or after `clear()`. Clearing retains the allocation and the saturating update count. Keep the sink on the consumer thread.

## Local processing with the core

The example disables the standard prelude. It links `std` explicitly for the host allocator and startup runtime. On bare metal, the application supplies those services.

```rust
#![no_std]
extern crate std;

use pulsr::{channel, BackpressurePolicy, LatestStateSink};

fn main() {
    let builder = channel::<f32>(4, 16);
    let mut queue = builder
        .allocate_local_buffer(BackpressurePolicy::RejectNewest)
        .unwrap();
    let mut pipe = builder
        .window(4, 4)
        .sink(LatestStateSink::allocate(4).unwrap())
        .build()
        .unwrap();

    let samples = [0.0, 1.0, 0.0, -1.0];
    queue.push_batch(&samples, 10, 13).unwrap();
    assert_eq!(queue.drain_into(&mut pipe), Ok(4));
    assert_eq!(pipe.sink().latest_values(), Some(samples.as_slice()));
}
```

## From an acquisition thread to 97 spectral bands

Use this dependency declaration for the threaded example.

```toml
[dependencies]
pulsr = { version = "0.2.1", default-features = false, features = ["spsc", "timeseries", "fft"] }
```

Four batches of 256 samples yield three overlapping 512-sample windows. The queue can hold the entire burst. The consumer polls once per drain and can skip intermediate vectors without slowing acquisition.

```rust
use pulsr::{channel_soa, BackpressurePolicy, LatestStateSink, PulseError, ReductionMode, WindowFn};
use std::thread;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut pipe = channel_soa::<f32>(256, 1024)
        .window(512, 256)
        .fft_real(WindowFn::Hann)
        .reduce_spectrum(97, ReductionMode::PowerMean)
        .sink(LatestStateSink::allocate(97)?)
        .build()?;
    let (mut tx, mut rx) = pipe.allocate_spsc_soa_channel(BackpressurePolicy::RejectNewest)?;

    thread::scope(|scope| -> Result<(), PulseError> {
        let acquisition = scope.spawn(move || -> Result<(), PulseError> {
            for batch in 0..4 {
                let times: [u64; 256] = core::array::from_fn(|i| batch * 256 + i as u64);
                tx.push_soa_batch(&times, &[1.0; 256])?;
            }
            Ok(())
        });
        loop {
            match rx.drain_into(&mut pipe) {
                Ok(0) => thread::yield_now(),
                Ok(_) => {
                    if let Some(state) = pipe.sink().latest() {
                        assert_eq!(state.values.len(), 97);
                    }
                }
                Err(PulseError::Disconnected) => break,
                Err(error) => return Err(error),
            }
        }
        acquisition.join().unwrap()
    })?;

    assert_eq!(pipe.sink().updates(), 3);
    assert_eq!(pipe.sink().latest().unwrap().meta.t_end, 1023);
    Ok(())
}
```

## Verification

Run these commands from a checkout with rustfmt and Clippy installed. The script checks installed cross-compilation targets automatically.

```sh
cargo fetch --locked
CARGO_NET_OFFLINE=true ./scripts/check.sh
cargo +1.81.0 test --locked --all-features
RUSTDOCFLAGS="-D warnings" cargo +1.81.0 doc --locked --no-deps --all-features
cargo run --locked --example spsc_spectral_bridge --features "spsc timeseries fft"
cargo package --locked --offline
```

See the [architecture](https://github.com/adiktiv-technologies/pulsr/blob/main/docs/architecture.md), [requirements and tests](https://github.com/adiktiv-technologies/pulsr/blob/main/docs/plan.md), and [security policy](https://github.com/adiktiv-technologies/pulsr/blob/main/SECURITY.md).
