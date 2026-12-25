# pulsr architecture

## Synchronous processing

The application owns the clock, I/O, allocator, and threads. A pipeline invokes its sink on the caller's stack. Its capacity describes an optional queue. Building a pipeline alone does not create a queue.

1. `build()` checks that B and C are positive powers of two. It calls `allocate(B)` on each stage in order, then checks the minimum capacity. B remains the ingestion size. Each stage reserves its own workspace.
2. `Validate` accepts a nonempty multiple of B. One contiguous region is one frame, even if it contains several batches. A stage may split a frame into B-element blocks and emit zero or more outputs.
3. The generic associated type `FrameFamily::Frame<'a>` describes a frame for each borrow lifetime. A higher-ranked `for<'a> FnMut(...)` callback lets a stage lend its output buffer without tying that loan to the input lifetime. `Chain` and `Pipeline` pass closures directly. The `T: 'static` bound applies to the element type. The slice itself is temporary.

## Local queues

B = 2^k and C = 2^q with q ≥ k. The read cursor and unread length are multiples of B. Each write starts at `(head + len) & (C - 1)`, at most C − B. A batch always fits without padding at the end of the ring. Region A contains `min(len, C - head)` samples. Region B starts at zero and holds the remainder. Consuming A promotes B automatically. An empty queue retains its cursor.

One checked layout holds C values, an optional column of C timestamps, and C/B batch records. With `simd`, each sample column starts at a boundary of at least 64 bytes. Interior batches retain this alignment when their stride in bytes is divisible by 64. SoA admission checks both lengths before changing the queue. Values and timestamps always share the same cursor and length.

`RejectNewest` leaves a full queue unchanged. `SkipOldest` evicts one batch and increments a saturating counter. The physical write position stays the same. IDs start at zero and advance only on admission. Once `u64::MAX` has been assigned, further admissions return `Full`. Callers choose timestamp units. `front()` merges the outer endpoints of region A.

Local drains remove each region only after the sink accepts it. An error leaves the rejected region and any later region queued. Downstream state and prior effects persist. Replaying the region may repeat work.

## Windows and continuity

`WindowInput::Sample` infers the sample type from the previous stage. Each `.window(N, H)` raises the minimum capacity to include N. Inserting a window manually through `.stage(WindowStage::new(...))` does not update this hint.

The window stores N samples and N/G metadata records, where G = min(B, H). G divides B, N, and H. After emitting a window, an overlapping copy moves N − H samples and their records back to the aligned base. More overlap increases the copy cost. `reset()` discards the retained prefix without freeing memory.

When the frame's ID range exactly matches its batch count, sample i belongs to the first ID plus floor(i/B). Otherwise the original ID bounds are preserved. Tracked frames retain the available time bounds. SoA windows use the timestamps of the exact first and last samples without interpolation.

`Bypassable` samples its mode once per call. Bypass forwards the entire frame and freezes the inner stage. If the sink fails, the window advances past the presented output and stops processing the input suffix. Reset the window through `stage_mut()` at a known boundary when a gap must break continuity. Deduplicate outputs as needed when retrying a local region.

## Spectral processing

The builder starts with a frame size of B. `.window(N, H)` changes it to N. `.fft_real` retains N as the transform size even though it emits F = N/2 + 1 complex bins. `.reduce_spectrum(D, mode)` changes the hint to D. A custom `.stage` preserves the previous hint. Without windowing, supply exactly B samples per transform.

The `fft` feature requires `std`. Setup creates a real FFT plan, scratch storage, weights, a work buffer, and output bins. Weighting reads the immutable window and writes to a separate buffer that the FFT may overwrite. At phase p = i/N the periodic coefficients are:

| Window | Weight |
|---|---|
| Rectangular | 1 |
| Hann | 0.5 − 0.5 cos(2πp) |
| Hamming | 0.54 − 0.46 cos(2πp) |

The forward FFT is unnormalized. FFT bypass suppresses both computation and output for the current window while upstream windowing continues.

Band b spans `floor(bF/D)..floor((b+1)F/D)`. The intermediate product uses `u128` to avoid overflow. With 1 ≤ D ≤ F, every band is nonempty and each bin appears once, including DC and Nyquist. The stage computes squared magnitudes and sums them in ascending bin order. `PowerSum` returns the sum, `PowerMean` the mean, and `RmsMagnitude` the square root of the mean. The stage applies no gain correction or doubling of interior bins.

Tracked spectra preserve metadata through reduction. For raw frames, `LatestStateSink` uses the previous publication count as the ID and zero timestamps. Writes cost O(D). Borrowing the latest value costs O(1). The saturating `u64` counter survives `clear()`. Keep this state local to the consumer.

## Portability

Lengths, cursors, and eviction counts use `usize`. Batch IDs, timestamps, and publication counts use ordinary `u64` values. No 64-bit atomics are required. Checked layouts and rejection of zero-sized samples bound C by `isize::MAX`, so adding two indices bounded by C fits in `usize`.

With `simd`, NEON processes four lanes on compatible AArch64 targets. On x86-64, SSE2 handles four lanes and AVX2 handles eight when enabled at compile time or detected with `std`. Remaining elements and other targets use scalar code. `tests/simd.rs` checks an absolute tolerance of 1e-5 on its test inputs. RustFFT selects its own optimizations separately.

See the [target matrix](../README.md#features-and-targets). Cross-compilation checks library compatibility. The application must verify linking, memory budgets, and timing on its hardware.

## Transport between threads

Double mapping requires virtual memory facilities that are restricted on iOS or absent on microcontrollers without an MMU. The design excludes `vm-ring`. Local and SPSC arenas represent a wrap with at most two slices regardless of page size. `BelowOsPageGranularity` and `VmMappingFailed` remain reserved for compatibility. A null arena allocation also returns `VmMappingFailed`.

SPSC requires an allocator and `target_has_atomic = "ptr"`. Each endpoint has one owner and can move between threads when `T: Copy + Send`. The caller chooses the waiting policy. The producer never waits for the reader. A consumer racing an eviction may retry its claim. The protocol is lock-free, with no per-operation latency bound.

For K = C/B, a pair owns 2C physical samples per column and 2K metadata records. The shared control block uses an `Arc`. Counters occupy separate 64-byte-aligned lines and advance in batches using modular arithmetic. At most K unread batches can coexist with a detached snapshot of at most K batches. Successful IDs in each region remain consecutive because eviction removes only a prefix and a refused push consumes no ID.

The producer publishes after writing all columns. The reader pins the physical base, validates the head before sampling the tail, and claims the snapshot by CAS. A guard keeps both regions pinned through their callbacks. A sink error discards the rest of the snapshot while preserving subsequent admissions. `skipped_batches()` counts only producer evictions. See [the ordering invariants](../SECURITY.md#spsc-memory-ordering).

After producer drop, the consumer drains all published data before receiving `Disconnected`. Reader drop closes future admissions. An in-flight write may finish. The observed length excludes detached data and is only an estimate. Use push and drain results to guide the consumer loop.
