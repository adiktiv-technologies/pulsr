#![deny(missing_docs)]
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
//! # 1. Intégration de pulsr dans dscr
//!
//! Avec Rust 1.81 ou plus récent, fournir un allocateur global. Construire les traitements avec `channel`,
//! `channel_tracked` ou `channel_soa` puis `build()`. Allouer séparément la file et le dernier état.
//! La bibliothèque ne démarre aucun thread et ne réalise aucune entrée-sortie.
//!
//! Sur le chemin chaud, les opérations intégrées `push`, `process`, `drain_*`, `send` et `latest`
//! n’allouent rien. Chaque admission copie un lot. Les consommateurs empruntent les régions sans copie.
//! Les fenêtres, la FFT et le dernier état utilisent leurs propres espaces préalloués.
//! Les étapes personnalisées doivent elles-mêmes respecter ce contrat.
//!
//! # 2. Dimensionnement
//!
//! | Paramètre | Règle |
//! |---|---|
//! | B, échantillons par lot | Puissance de deux positive. Une admission contient exactement B échantillons par colonne. |
//! | C, capacité logique | Puissance de deux positive, C ≥ B et C ≥ N avec `.window`. |
//! | N, taille de fenêtre | Puissance de deux positive, au minimum 2 pour la FFT réelle. |
//! | H, pas | Puissance de deux positive, H ≤ N. Le recouvrement vaut N − H. |
//! | D, bandes réelles | Entier de 1 à N/2 + 1 inclus, par exemple 97. Seul, `LatestStateSink` accepte tout D positif. |
//!
//! `push` accepte un multiple positif de B. Sans fenêtre, présenter exactement B valeurs à la FFT.
//! Chaque région peut contenir plusieurs lots. Une file locale réserve C valeurs et C/B métadonnées.
//! Une paire SPSC réserve 2C valeurs et 2C/B métadonnées, plus les compteurs partagés.
//! SoA ajoute un u64 par valeur. Prévoir le remplissage d’alignement, N échantillons et
//! N/min(B,H) métadonnées par fenêtre, puis les espaces de travail DSP. Les bases des colonnes
//! sont alignées sur au moins 64 octets avec `simd`. Les sous-tranches le restent si la taille
//! en octets du lot est un multiple de 64.
//!
//! # 3. Features et portabilité
//!
//! | Feature | Contrat |
//! |---|---|
//! | `default = []` | `no_std + alloc`, canaux bruts ou suivis, fenêtres et dernier état |
//! | `timeseries` | Colonnes temps/valeurs synchronisées |
//! | `spsc` | Producteur et consommateur uniques, CAS de largeur pointeur requis |
//! | `simd` | Alignement renforcé, NEON ou SSE2/AVX2 si disponibles, sinon scalaire |
//! | `std` | Bibliothèque standard et détection AVX2 sur x86_64 avec `simd` |
//! | `fft` | Active `std`, `realfft` et `dasp_window`. Spectre non normalisé de DC à Nyquist |
//!
//! Le noyau, `timeseries`, `simd` et `spsc` ne tirent aucune dépendance externe.
//!
//! | Cible | Transport | FFT |
//! |---|---|---|
//! | Linux, macOS, Windows sur x86_64 ou ARM64 | Local et SPSC | Avec std |
//! | iOS, Android avec CAS | Local et SPSC | Avec std |
//! | Linux Edge ARMv7, ARM64 ou RISC-V avec CAS | Local et SPSC | Avec std |
//! | Cortex-M4/M7, RISC-V32IMAC bare-metal | Local et SPSC avec allocateur | Non |
//! | Cortex-M0, `thumbv6m-none-eabi` sans CAS | Local uniquement, désactiver `spsc` | Non |
//!
//! Ce tableau décrit les prérequis. La compilation croisée ne mesure pas les performances sur matériel.
//!
//! # 4. Saturation, erreurs et reprise
//!
//! - `RejectNewest` renvoie `Full` sans accepter le nouveau lot. `SkipOldest` évince un lot non lu
//!   si nécessaire. Sur collision avec une lecture SPSC épinglée, les deux politiques renvoient
//!   `Full`. Réessayer le même lot ou comptabiliser son abandon. `skipped_batches()` ne compte que les évictions.
//! - Une file locale conserve la région refusée et la suite. Une file SPSC détache un instantané
//!   de zéro à deux régions. En cas d’erreur du sink, la partie refusée et le reste de cet instantané
//!   sont perdus. La garde libère l’épinglage au retour ou au déroulement de pile.
//! - `drain_into` renvoie le nombre d’échantillons livrés, `Ok(0)` si la file ouverte est vide.
//!   Après fermeture du producteur, vider la file jusqu’à `Disconnected`. Après fermeture du lecteur,
//!   les nouvelles écritures renvoient `Disconnected`. Un sink peut aussi transmettre cette erreur.
//! - `NotPowerOfTwo`, `InvalidWindow` et `InvalidCapacity` signalent une configuration invalide.
//!   `InvalidBatchLength` refuse les longueurs incohérentes. `DspLengthMismatch` signale une forme
//!   DSP incorrecte. Les effets aval antérieurs persistent. En cas de trou dans les identifiants,
//!   réinitialiser le fenêtrage si aucune fenêtre ne doit franchir une perte.
//! - `LatestStateSink` remplace le vecteur en O(D). `latest()` prête en O(1) sans consommer.
//!   `updates()` est saturant et `clear()` conserve ce compteur. Garder cet état côté moteur.
//!
//! # 5. Exemple local sans feature
//!
//! ```rust
//! use pulsr::{channel, BackpressurePolicy, LatestStateSink};
//!
//! let builder = channel::<f32>(4, 16);
//! let mut queue = builder.allocate_local_buffer(BackpressurePolicy::RejectNewest)?;
//! let mut pipe = builder.window(4, 4).sink(LatestStateSink::allocate(4)?).build()?;
//! queue.push_batch(&[0., 1., 0., -1.], 10, 13)?;
//! assert_eq!(queue.drain_into(&mut pipe)?, 4);
//! assert_eq!(pipe.sink().latest_values().unwrap(), &[0., 1., 0., -1.]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # 6. Exemple acquisition et moteur sur deux threads
//!
//! Avec `spsc`, `timeseries` et `fft`, seul le producteur passe au thread d’acquisition.
//! Le moteur draine les lots puis lit les 97 bandes indépendamment de la cadence d’arrivée.
//!
//! ```rust
//! # #[cfg(all(feature = "spsc", feature = "timeseries", feature = "fft"))]
//! # {
//! use pulsr::{channel_soa, BackpressurePolicy, LatestStateSink, PulseError, ReductionMode, WindowFn};
//! use std::thread;
//!
//! let mut pipe = channel_soa::<f32>(256, 1024)
//!     .window(512, 256)
//!     .fft_real(WindowFn::Hann)
//!     .reduce_spectrum(97, ReductionMode::PowerMean)
//!     .sink(LatestStateSink::allocate(97)?)
//!     .build()?;
//! let (mut tx, mut rx) = pipe.allocate_spsc_soa_channel(BackpressurePolicy::RejectNewest)?;
//! thread::scope(|scope| -> Result<(), PulseError> {
//!     scope.spawn(move || {
//!         for i in 0..4 {
//!             let ts: [u64; 256] = core::array::from_fn(|j| i * 256 + j as u64);
//!             tx.push_soa_batch(&ts, &[1.; 256]).unwrap();
//!         }
//!     });
//!     loop {
//!         match rx.drain_into(&mut pipe) {
//!             Ok(0) => thread::yield_now(),
//!             Ok(_) => {}
//!             Err(PulseError::Disconnected) => break,
//!             Err(e) => return Err(e),
//!         }
//!     }
//!     Ok(())
//! })?;
//! assert_eq!(pipe.sink().updates(), 3);
//! assert_eq!(pipe.sink().latest().unwrap().values.len(), 97);
//! # }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;
mod aligned;
mod sink;
pub use sink::LatestStateSink;
mod buffer;
mod error;
mod frame;
mod pipeline;
mod window;

#[cfg(feature = "timeseries")]
pub use buffer::LocalSoaBipBuffer;
#[cfg(feature = "timeseries")]
pub use frame::{SoaFamily, SoaSlice};
pub use frame::{WindowedFamily, WindowedSlice};
#[cfg(feature = "timeseries")]
pub use pipeline::channel_soa;
pub use window::{Bypassable, StageMode, WindowInput, WindowStage};

pub use buffer::{BackpressurePolicy, LocalBipBuffer};
pub use error::{AllocError, PulseError};
pub use frame::{BatchMeta, FrameFamily, SliceFamily, TrackedSlice, TrackedSliceFamily};
pub use pipeline::{
    channel, channel_tracked, Builder, Chain, FnSink, PassThrough, Pipeline, Sink, Stage, Validate,
    WindowBuilder,
};

fn power(field: &'static str, value: usize) -> Result<(), AllocError> {
    if value.is_power_of_two() {
        Ok(())
    } else {
        Err(AllocError::NotPowerOfTwo { field, value })
    }
}

fn geometry(batch_size: usize, capacity: usize) -> Result<(), AllocError> {
    power("batch_size", batch_size)?;
    power("capacity", capacity)?;
    if capacity < batch_size {
        return Err(AllocError::InvalidCapacity {
            requested: capacity,
            min_required: batch_size,
        });
    }
    Ok(())
}

#[cfg(feature = "fft")]
mod fft;
#[cfg(feature = "fft")]
mod reduction;
#[doc(hidden)]
pub mod simd;
#[cfg(feature = "fft")]
pub use fft::{RealFftStage, WindowFn};
#[cfg(feature = "fft")]
pub use frame::{SpectrumFamily, WindowedSpectrum};
#[cfg(feature = "fft")]
pub use realfft::num_complex::Complex;
#[cfg(feature = "fft")]
pub use reduction::{ReductionMode, SpectralReductionStage};

#[cfg(all(feature = "spsc", not(target_has_atomic = "ptr")))]
compile_error!("spsc requires pointer-width atomic CAS. Use LocalBipBuffer or LocalSoaBipBuffer (timeseries) on this target.");
#[cfg(all(feature = "spsc", target_has_atomic = "ptr"))]
mod spsc;
#[cfg(all(feature = "spsc", target_has_atomic = "ptr"))]
pub use spsc::{spsc_channel, SpscConsumer, SpscProducer};
#[cfg(all(feature = "spsc", target_has_atomic = "ptr", feature = "timeseries"))]
pub use spsc::{spsc_soa_channel, SpscSoaConsumer, SpscSoaProducer};
