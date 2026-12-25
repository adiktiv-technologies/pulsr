#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
tree=$(cargo tree --locked --no-default-features --edges normal)
if [[ "$tree" != "pulsr v"* || "$tree" == *$'\n'* ]]; then
    printf 'Unexpected dependency tree\n%s\n' "$tree" >&2
    exit 1
fi
printf '%s\n' "$tree"
cargo check --locked --lib --no-default-features
cargo check --locked --lib --no-default-features --features simd
found=false
if command -v rustup >/dev/null; then
    installed=$(rustup target list --installed)
    while IFS= read -r target; do
        case "$target" in
            thumb*-none-*|riscv32*-unknown-none-*|arm*-none-*|aarch64-unknown-none|riscv64*-unknown-none-*|armv7-unknown-linux-gnueabihf|x86_64-apple-darwin)
                case "$target" in thumb*|riscv32*|arm*-none-*) found=true ;; esac
                cargo check --locked --lib --no-default-features --target "$target"
                cargo check --locked --lib --no-default-features --features simd --target "$target"
                ;;
        esac
    done <<< "$installed"
fi
if [[ "$found" == false ]]; then
    echo 'Aucune cible bare-metal 32 bits détectée. La CI vérifie thumbv6m-none-eabi.'
fi
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --no-default-features
cargo test --locked --all-features
cargo test --locked --doc
cargo run --locked --example dynamic_projection
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
cargo build --locked --release --no-default-features
