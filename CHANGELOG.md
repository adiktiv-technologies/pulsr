# Changelog

This project follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.1] - 2026-12-25

### Changed

- Translated the crate documentation, repository guides, and contribution materials into English.
- Updated the crates.io metadata, README, and docs.rs overview with installation instructions, sizing rules, portability tables, and runnable examples.
- Renamed the threaded example to `spsc_spectral_bridge`.

The public library API, features, dependencies, and runtime behavior are unchanged.

## [0.2.0] - 2026-12-25

### Added

- Sliding windows with aligned storage, per-block lineage, and frame-boundary bypass.
- Dependency-free `timeseries` support with paired columns, sample-accurate window timestamps, and a projection example.
- A preallocated latest-state sink with a publication counter and borrowed reads.
- Optional real FFTs with periodic windows, tracked spectra, and three dynamic band reductions.
- NEON, SSE2, and AVX2 kernels, scalar parity tests, and a million-window endurance test.
- Dependency-free scalar, tracked, and paired SPSC queues on targets with pointer-width CAS. Readers pin snapshots, writers count evictions, and readers can drain pending batches after shutdown.
- A two-thread example, documented public contracts, and checks for allocation behavior, recovery, and portability.

### Changed

- Selected portable bipartite arenas over double-mapped virtual memory. The legacy mapping errors remain available for compatibility.

## [0.1.0] - 2026-12-25

### Added

- Synchronous Rust 2021 core using `no_std` and `alloc`, with raw and tracked channels.
- Borrowing stage composition and a dynamic projection example.
- Local bipartite storage, two backpressure policies, and optional 64-byte alignment.
- Allocation and portability checks with read-only CI permissions.

[Unreleased]: https://github.com/adiktiv-technologies/pulsr/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/adiktiv-technologies/pulsr/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/adiktiv-technologies/pulsr/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/adiktiv-technologies/pulsr/releases/tag/v0.1.0
