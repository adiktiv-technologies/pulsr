# Release milestones and acceptance tests

1. Establish the dependency-free core, validate batch geometry, and lend contiguous local regions.
2. Add sliding windows and paired time-series columns with continuous lineage across wraps.
3. Add FFTs, SIMD kernels, dynamic band reduction, and a local latest-state sink.
4. Add SPSC transport, a threaded spectral example, and package qualification.

Version 0.2.1 updates documentation and package metadata. The library contracts and runtime behavior of 0.2.0 are unchanged. The table identifies the test target and test name for each requirement.

| Requirement | Milestone | Priority | Status | Acceptance criterion | Evidence |
|---|---|---|---|---|---|
| REQ-CORE-01 | 1 | P0 | Delivered | Dependency-free core on 32-bit and 64-bit no_std targets | scripts/check.sh, portability-no-std |
| REQ-CORE-02 | 1 | P0 | Delivered | Reject 0, 300, 500, and C < B. Report exact dimensions. | core::geometry |
| REQ-CORE-03 | 1 | P0 | Delivered | Chain two borrowing projections at dimensions 64, 128, 256, and 97 | core::dynamic_chain |
| REQ-META-01 | 1 | P0 | Delivered | Preserve endpoints across merges and evictions | frame::tests::endpoints, core::wrap_and_retry |
| REQ-BUF-01 | 1 | P0 | Delivered | Verify arena addresses, wrap, alignment, and retry | core::wrap_and_retry |
| REQ-BUF-02 | 1 | P0 | Delivered | Reject zero-sized elements, overflow, invalid lengths, and excess admissions | core::refusals, core::fifo_model, core::projection_limits |
| REQ-ALLOC-01 | 1 | P0 | Delivered | No heap allocations after setup | zero_alloc::hot_path |
| REQ-WIN-01 | 2 | P0 | Delivered | Preserve window contents across wraps and reject invalid hops | window::geometry, window::split_and_hop, window::tracked_wrap, window::ambiguous_ids |
| REQ-TS-01 | 2 | P0 | Delivered | Match column lengths, lineage, and sample timestamps | timeseries::soa_lengths, timeseries::lockstep, timeseries::exact_times |
| REQ-WIN-02 | 2 | P0 | Delivered | Switch at frame boundaries and advance consistently on failure | window::bypass_and_error |
| REQ-TS-02 | 2 | P0 | Delivered | Project tracked windows to 64, 128, and 256 bands without hot-path allocations | timeseries::projection, zero_alloc::soa_hot_path |
| REQ-FFT-01 | 3 | P0 | Delivered | Check impulse, DC, cosine, off-bin leakage, and overlap | fft::analytic, fft::overlap_wrap |
| REQ-FFT-02 | 3 | P0 | Delivered | Reduce to 1 through N/2 + 1 bands and check rejection, bypass, and lineage | fft::bands, fft::errors_and_bypass, fft::tracked |
| REQ-STATE-01 | 3 | P0 | Delivered | Repeat reads and preserve the last valid state on rejection | latest_sink::cadence, latest_sink::invalid_storage |
| REQ-ALLOC-03 | 3 | P0 | Delivered | Keep six addresses stable over one million windows and measure zero allocations | fft::million_windows, zero_alloc::spectral_hot_path |
| REQ-SIMD-01 | 3 | P1 | Delivered | Match scalar results within 1e-5 absolute tolerance | simd::scalar_parity, simd::aligned |
| REQ-SPSC-01 | 4 | P0 | Delivered | Check FIFO order, disconnection, addresses, and counter wrap | spsc::contracts, spsc::fifo_wrap, spsc::scalar_threaded_single_slot, spsc::tests::counter_wrap |
| REQ-SPSC-02 | 4 | P0 | Delivered | Release pins on errors and unwinding. Reject invalid columns atomically. | spsc::pinned_collision_error_and_unwind, spsc::soa_atomic, spsc::error_discards_both_regions |
| REQ-SPSC-03 | 4 | P0 | Delivered | Transfer 65,536 batches losslessly and account for 100,000 admissions under eviction | spsc::lossless, spsc::skip_stress |
| REQ-ALLOC-04 | 4 | P0 | Delivered | No allocator calls from SPSC admission through latest-state polling | zero_alloc::spsc_spectral_hot_path |
| REQ-DOC-01 | 4 | P0 | Delivered | Document the public API and compile examples | deny(missing_docs), doctests, spsc_spectral_bridge |
| REQ-VM-01 | 4 | — | Excluded from 0.2 | Double mapping requires virtual memory facilities unavailable or restricted on microcontrollers and iOS | [Architecture decision](architecture.md#transport-between-threads) |

The [repository](https://github.com/adiktiv-technologies/pulsr) uses read-only CI checks. Publishing is a maintainer action. See [SECURITY.md](../SECURITY.md) for reporting and audit procedures.
