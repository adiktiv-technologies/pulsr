#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
check_tree() {
    local tree
    tree=$(cargo tree --locked "$@") || return 1
    if [[ "$tree" != "pulsr v"* || "$tree" == *$'\n'* ]]; then
        printf 'Unexpected dependency tree\n%s\n' "$tree" >&2
        exit 1
    fi
    printf '%s\n' "$tree"
}
check_tree --no-default-features --edges normal
check_tree --no-default-features --features "timeseries simd"
check_tree --no-default-features --features "spsc timeseries simd"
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
                cargo check --locked --lib --no-default-features --features "timeseries simd" --target "$target"
                if rustc --print cfg --target "$target" | grep -Fx 'target_has_atomic="ptr"' >/dev/null; then
                    cargo check --locked --lib --no-default-features --features "spsc timeseries simd" --target "$target"
                elif [[ "$target" == thumbv6m-none-eabi ]]; then
                    if diagnostic=$(cargo check --locked --lib --no-default-features --features spsc --target "$target" 2>&1); then
                        echo 'Unexpected SPSC support on thumbv6m' >&2
                        exit 1
                    fi
                    grep -F 'spsc requires pointer-width atomic CAS' <<< "$diagnostic"
                fi
                ;;
        esac
    done <<< "$installed"
fi
if [[ "$found" == false ]]; then
    echo 'Aucune cible bare-metal 32 bits détectée. La CI vérifie thumbv6m-none-eabi.'
fi
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --no-default-features
cargo test --locked --features timeseries
cargo test --locked --features simd
cargo test --locked --features "timeseries simd"
cargo test --locked --features spsc
cargo test --locked --features "spsc timeseries simd"
cargo test --locked --features fft
cargo test --locked --all-features
cargo test --locked --doc --all-features
cargo run --locked --example dynamic_projection
cargo run --locked --example soa_windowing --features timeseries
cargo run --locked --example spectral_conditioning --features "timeseries fft"
cargo run --locked --example spsc_dscr_bridge --features "spsc timeseries fft"
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
cargo build --locked --release --no-default-features
cargo build --locked --release --all-features
