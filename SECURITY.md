# Security policy

## Reporting

A private reporting channel and contact address have yet to be configured. Do not include exploit details, secrets, or captured telemetry in public issues or pull requests.

## Trust boundaries

- The application supplies dimensions, data, and callbacks. Limit untrusted sizes before construction. Stage allocation precedes the builder's final capacity check. Small hops increase copying costs. Third-party plans and vectors may abort on memory exhaustion.
- Queue geometry rejects zero, non-power-of-two sizes, and C < B before allocating an arena. `Validate` rejects empty or partial frames. The example projection uses `try_reserve_exact`. See `core::geometry`, `core::refusals`, and `core::projection_limits`.
- Timestamps and identifiers do not authenticate data. Validate non-finite or excessive amplitudes upstream. The DSP stages do not filter these values. Custom stages run inside the caller's process.
- `RejectNewest` refuses admission without mutation. `SkipOldest` makes evictions observable. A downstream error does not roll back effects. Account for repeated outputs when retrying a local region.

## Allocation and borrowing

`Layout::array`, `align_to`, and `extend` check size and alignment. Zero-sized samples and overflowing layouts return `InvalidCapacity`. A null allocation returns `VmMappingFailed`. An aborting allocator may terminate the process before any error can be returned.

Each arena in `src/buffer.rs` has one owner and is freed with its original layout. Every batch fits a whole slot. Values and records are initialized before readers can observe them. Local loans exclude mutation. Diagnostic addresses do not grant permission to read uninitialized, concurrently written, or freed memory. See `core::wrap_and_retry` and `zero_alloc::hot_path`.

`LocalSoaBipBuffer` extends the layout twice to separate values, timestamps, and records. Each sample column retains natural alignment, raised to at least 64 bytes under `simd`. Both lengths are checked before indexing. Timestamp writes immediately follow value admission under exclusive access with no intervening fallible operation. See `timeseries::soa_lengths` and `timeseries::lockstep`.

`WindowStorage` keeps its head at zero and lends only the initialized prefix. Once the loan ends, an overlap-safe copy moves the retained samples and metadata. The hop divides the window and spans a whole number of records. See `window::geometry`, `window::split_and_hop`, and `window::bypass_and_error`.

## Spectral buffers and latest state

- `src/aligned.rs` exposes storage for `Copy` elements only after full initialization. The sink publishes metadata only after copying a correctly sized frame. `clear()` does not securely erase the underlying bytes. See `latest_sink::cadence` and `latest_sink::invalid_storage`.
- With `simd`, the weight, destructive input, power, reduced output, and latest-state buffers have at least 64-byte alignment. The scratch and spectrum vectors from `realfft` have natural alignment. `fft::million_windows` checks six addresses. `fft::overlap_wrap` checks retained input samples.
- `src/simd.rs` checks lengths before calling intrinsics. Loads accept unaligned input, vector loops handle complete groups, and scalar code handles tails. AVX2 requires compile-time support or positive runtime detection. `src/reduction.rs` borrows the C representation of `Complex<f32>` as adjacent pairs of floats. Recheck this layout when upgrading `num-complex`. See `simd::scalar_parity`.

## SPSC memory ordering

Endpoints cannot be cloned. Publication and draining each require exclusive access to their endpoint. Only `Copy + Send` values can cross threads. Never dereference a diagnostic pointer during a write.

1. **Publication.** Each ring counter uses `usize` on a separate 64-byte-aligned line. Checked geometry bounds 2C and 2K, where K = C/B. The mask is 2K − 1, so `usize::MAX` cannot name a physical slot. Only the producer writes `tail`. It writes values, optional timestamps, and metadata before a Release store. The reader's Acquire load of `tail` observes initialized data.
2. **Claim.** The reader publishes `pin` with Release. An AcqRel CAS from h to h validates `head` before sampling `tail`, even if the counter wrapped while the reader was suspended. A subsequent competing eviction acquires this publication. Later writes cannot cross the pinned base and complete another counter cycle before the claim. The AcqRel CAS from h to t detaches a published prefix. An Acquire failure retries without exposing a slice.
3. **Collision.** For a loan of m ≤ K batches starting at h, sequential writes first encounter the pinned base at h + 2K. No second drain can advance the reader while that loan is live. At least K subsequent admissions have filled the logical queue by the time of collision. The writer's Acquire load of `head` observes the claim or later evictions. Its Acquire load of `pin` then observes the pin or its release. A matching base returns `Full` before writing. A concurrent claim of unread slots cannot include the writer's free slot.
4. **Eviction and release.** `SkipOldest` attempts an AcqRel CAS after writing the free slot and before publication. Success removes one batch and increments the saturating count. Failure means the reader already made room. The RAII guard stores `FREE` with Release after the last read, including on errors and panic unwinding. Peer liveness flags use Release stores and Acquire loads. Checking closure before sampling `tail` preserves the final publication.
5. **Limits.** A reader suspended indefinitely during a loan can cause repeated `Full` responses. Stress tests check delivered pairs, IDs, and accounting. Targeted tests cover collisions, errors, unwinding, and counter wrap. They do not exhaust all thread interleavings.

## Verification

After `cargo fetch --locked`, run `CARGO_NET_OFFLINE=true ./scripts/check.sh` with the required tools and targets installed. With Gitleaks installed, `gitleaks dir .` scans the checkout and `gitleaks git .` scans local history offline.

For current advisory data, run `cargo audit` and `cargo deny check advisories licenses sources` with network access. Cached advisories may be stale. These checks are separate from the verification script. CI uses read-only repository permissions. Verify the checkout commit against the [upstream tag](https://api.github.com/repos/actions/checkout/git/ref/tags/v4.2.2) when updating the action.
