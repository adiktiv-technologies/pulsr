# pulsr

∿ Synchronous high-frequency time-series transport and zero-alloc spectral conditioning in no_std Rust (Desktop, Mobile, IoT).

**Jalon 2 · Fenêtrage et séries temporelles** — Bibliothèque synchrone Rust 2021, sans binaire ni dépendance. Elle transporte des lots de mesures depuis une acquisition vers des traitements chaînables. Le conditionnement spectral est prévu aux jalons suivants. La projection de démonstration additionne les valeurs par bandes cycliques, sans FFT.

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

La bibliothèque reste `#![no_std]` avec `alloc` dans toutes les configurations. `std` est réservé. `simd` porte l’alignement minimal de la base à 64 octets. Aucun calcul vectorisé, transport inter-thread ou mappage virtuel au Jalon 2.

## Fenêtres glissantes

`.window(N, H)` est disponible sans feature. B, N, H et C sont des puissances de deux positives, H ≤ N et C ≥ max(B, N). Le canal simple prête des tranches. Le canal suivi et le canal SoA prêtent des `WindowedSlice` avec identifiants de lots.

Activer `features = ["timeseries"]` pour ajouter une colonne d’horodatages par échantillon. Cet exemple produit trois fenêtres de quatre échantillons.

```rust
# #[cfg(feature = "timeseries")]
# {
use pulsr::{channel_soa, BackpressurePolicy, FnSink, WindowedSlice};

let builder = channel_soa::<f32>(2, 8).window(4, 2);
let mut data = builder.allocate_local_soa_buffer(BackpressurePolicy::RejectNewest).unwrap();
let mut ends = Vec::with_capacity(3);
let mut pipe = builder.sink(FnSink(|w: WindowedSlice<'_, f32>| {
    ends.push(w.meta.t_end);
    Ok(())
})).build().unwrap();
for t in [0, 2, 4, 6] {
    data.push_soa_batch(&[t, t + 1], &[1., 2.]).unwrap();
}
assert_eq!(data.drain_into(&mut pipe), Ok(8));
assert_eq!(ends, [3, 5, 7]);
# }
```

Le prêt des régions est sans copie. Le fenêtrage copie les échantillons dans un espace contigu préalloué. Une erreur aval conserve la région dans la file, mais le traitement des fenêtres déjà présentées a avancé. Voir les règles de reprise dans `docs/architecture.md`.

## Vérification

```sh
./scripts/check.sh
cargo tree --locked --no-default-features
cargo run --locked --example dynamic_projection
cargo run --locked --example soa_windowing --features timeseries
cargo tree --locked --all-features
cargo package --locked --list --allow-dirty
```

Voir `docs/architecture.md`, `docs/plan.md` et `SECURITY.md` dans le dépôt [pulsr](https://github.com/adiktiv-technologies/pulsr). Licence Apache-2.0.
