# Contributing to pulsr

## Before opening a pull request

1. Branch from `main` using `type/short-topic`, such as `feat/window-stage`.
2. Add a regression test and link the change to a requirement in [the test matrix](docs/plan.md).
3. Preserve Rust 1.81 compatibility and the dependency-free core. Keep allocations out of frame processing. Explain each unsafe block with a `SAFETY:` comment and check assumptions on 32-bit targets.
4. Document public items in English. Include an `# Errors` section for fallible APIs and state any required features.
5. Record user-visible changes under `[Unreleased]` in the changelog. Identify breaking changes and include migration instructions.

Use Conventional Commits, for example `feat(window): validate hop`. Releases follow Semantic Versioning.

## Verification

```sh
cargo fetch --locked
./scripts/check.sh
cargo +1.81.0 test --locked --all-features
RUSTDOCFLAGS="-D warnings" cargo +1.81.0 doc --locked --no-deps --all-features
cargo package --locked --list --allow-dirty
```

Target `main` and summarize the checks you ran. See [SECURITY.md](SECURITY.md) for optional audits and vulnerability reporting.
