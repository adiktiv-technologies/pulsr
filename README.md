# pulsr

∿ Synchronous high-frequency time-series transport and zero-alloc spectral conditioning in no_std Rust (Desktop, Mobile, IoT).

**Jalon 1 · Canal 0** — Bibliothèque synchrone Rust 2021, sans binaire ni dépendance. Elle transporte des lots de mesures depuis une acquisition vers des traitements chaînables. Le conditionnement spectral est prévu aux jalons suivants. La projection de démonstration additionne les valeurs par bandes cycliques, sans FFT.

## Intégration locale

Rust ≥ 1.81 et un allocateur global fourni par l’application. Adapter le chemin au dossier contenant ce manifeste.

```toml
[dependencies]
pulsr = { path = "../pulsr", default-features = false }
```

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use pulsr::{channel, BackpressurePolicy, FnSink};

    let builder = channel::<f32>(4, 16);
    let mut samples = builder.allocate_local_buffer(BackpressurePolicy::RejectNewest)?;
    let mut pipeline = builder.sink(FnSink(|frame: &[f32]| {
        assert_eq!(frame, &[0.0, 1.0, 0.0, -1.0]);
        Ok(())
    })).build()?;

    samples.push_batch(&[0.0, 1.0, 0.0, -1.0], 10, 13)?;
    assert_eq!(samples.drain_into(&mut pipeline)?, 4);
    Ok(())
}
```

Le tampon copie un lot à l’entrée et prête ses régions au consommateur. Une entrée directe via `push` accepte tout multiple non nul du lot. Les étapes et consommateurs fournis par l’application doivent respecter eux-mêmes le contrat sans allocation. `channel_tracked` conserve les bornes temporelles et les identifiants.

La bibliothèque reste `#![no_std]` avec `alloc` dans toutes les configurations. `std` est réservé. `simd` porte l’alignement minimal de la base à 64 octets. Aucun calcul vectorisé, transport inter-thread ou mappage virtuel au Jalon 1.

## Vérification

```sh
./scripts/check.sh
cargo tree --locked --no-default-features
cargo run --locked --example dynamic_projection
cargo package --locked --list --allow-dirty
```

Voir `docs/architecture.md`, `docs/plan.md` et `SECURITY.md` dans le dépôt [pulsr](https://github.com/adiktiv-technologies/pulsr). Licence Apache-2.0.
