# pulsr

∿ Synchronous high-frequency time-series transport and zero-alloc spectral conditioning in no_std Rust (Desktop, Mobile, IoT).

**Jalon 3 · Conditionnement spectral** — Du lot de mesures au dernier vecteur de bandes, pulsr chaîne acquisition, fenêtrage, FFT réelle et réduction synchrone. La bibliothèque ne fait aucune entrée-sortie.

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

Le noyau, `timeseries` et `simd` fonctionnent avec `no_std + alloc` sans dépendance externe. `fft` active `std`, `realfft` et `dasp_window`. `simd` aligne les colonnes et les tampons de calcul de pulsr sur 64 octets, et active les noyaux vectorisés disponibles.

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

## Dernier état spectral

Activer `features = ["timeseries", "fft", "simd"]` sur une cible avec std. Une fenêtre de 512 valeurs donne 257 bins, dont DC et Nyquist. La réduction les répartit en 97 bandes contiguës dans cet exemple.

```rust
# #[cfg(all(feature = "timeseries", feature = "fft"))]
# {
use pulsr::{channel_soa, BackpressurePolicy, LatestStateSink, ReductionMode, WindowFn};

let dim = 97;
let builder = channel_soa::<f32>(256, 1024)
    .window(512, 256)
    .fft_real(WindowFn::Hann)
    .reduce_spectrum(dim, ReductionMode::PowerMean);
let mut queue = builder.allocate_local_soa_buffer(BackpressurePolicy::RejectNewest).unwrap();
let mut pipe = builder.sink(LatestStateSink::allocate(dim).unwrap()).build().unwrap();
for batch in 0..3 {
    let ts: [u64; 256] = core::array::from_fn(|i| batch * 256 + i as u64);
    queue.push_soa_batch(&ts, &[1.; 256]).unwrap();
}
queue.drain_into(&mut pipe).unwrap();
assert_eq!(pipe.sink().updates(), 2);
let state = pipe.sink().latest().unwrap();
assert_eq!(state.values.len(), dim);
assert_eq!((state.meta.t_start, state.meta.t_end), (256, 767));
# }
```

`LatestStateSink` fonctionne aussi seul dans le noyau. Chaque écriture remplace le dernier état. La lecture emprunte les valeurs en O(1) et ne consomme rien. `clear()` conserve le compteur et la mémoire. Ce mécanisme local ne synchronise pas plusieurs threads.

## Vérification

```sh
./scripts/check.sh
cargo tree --locked --no-default-features
cargo run --locked --example dynamic_projection
cargo run --locked --example soa_windowing --features timeseries
cargo run --locked --example spectral_conditioning --features "timeseries fft"
cargo tree --locked --features "timeseries simd"
cargo tree --locked --all-features
cargo package --locked --list --allow-dirty
```

Voir `docs/architecture.md`, `docs/plan.md` et `SECURITY.md` dans le dépôt [pulsr](https://github.com/adiktiv-technologies/pulsr). Licence Apache-2.0.
