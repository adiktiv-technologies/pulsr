# Feuille de route de pulsr

1. Bootstrap et Canal 0, géométrie et prêt local.
2. `WindowStage`, `SoaSlice`, `SoaFamily`, `channel_soa` et feature `timeseries`. Conserver l’état entre régions.
3. `fft` et calculs `simd` avec référence scalaire. Dernier état local et réduction dimensionnelle dynamique.
4. `spsc`, intégration dscr et qualification de la version 0.2.0.

La qualification porte sur les arènes bipartites portables. Le double mapping MMU a été écarté pour éviter une dépendance aux API de mémoire virtuelle indisponibles ou contraintes sur MCU et iOS.

| ID | Jalon | Priorité | État | Critère observable | Preuve |
|---|---|---|---|---|---|
| REQ-CORE-01 | 1 | P0 | Livré | Arbre normal réduit à pulsr, no_std 32/64 | scripts/check.sh, portability-no-std |
| REQ-CORE-02 | 1 | P0 | Livré | Refus de 0, 300, 500 et C < B, accesseurs exacts | core::geometry |
| REQ-CORE-03 | 1 | P0 | Livré | Deux projections emprunteuses, dimensions 64/128/256/97 | core::dynamic_chain |
| REQ-META-01 | 1 | P0 | Livré | Bornes conservées après fusion et écrasement | frame::tests::endpoints, core::wrap_and_retry |
| REQ-BUF-01 | 1 | P0 | Livré | Pointeurs dans l’arène, repli, alignement et reprise | core::wrap_and_retry |
| REQ-BUF-02 | 1 | P0 | Livré | Refus ZST, overflow, saturation et longueurs invalides | core::refusals, core::fifo_model, core::projection_limits |
| REQ-ALLOC-01 | 1 | P0 | Livré | Zéro allocation après construction | zero_alloc::hot_path |
| REQ-WIN-01 | 2 | P0 | Livré | Fenêtres identiques avec ou sans repli, hop invalide rejeté | window::geometry, window::split_and_hop, window::tracked_wrap, window::ambiguous_ids |
| REQ-TS-01 | 2 | P0 | Livré | Colonnes SoA de même longueur et lignage commun | timeseries::soa_lengths, timeseries::lockstep, timeseries::exact_times |
| REQ-WIN-02 | 2 | P0 | Livré | Bypass par trame, glissement cohérent sur erreur | window::bypass_and_error |
| REQ-TS-02 | 2 | P0 | Livré | Projection 64/128/256, fenêtre suivie, aucun allocateur sur le chemin chaud testé | timeseries::projection, zero_alloc::soa_hot_path |
| REQ-FFT-01 | 3 | P0 | Livré | Impulsion, DC, cosinus, fuite hors bin et recouvrement | fft::analytic, fft::overlap_wrap |
| REQ-FFT-02 | 3 | P0 | Livré | Réduction 1 à K bandes, refus, bypass et suivi | fft::bands, fft::errors_and_bypass, fft::tracked |
| REQ-STATE-01 | 3 | P0 | Livré | Dernier état, lecture répétée, refus sans mutation | latest_sink::cadence, latest_sink::invalid_storage |
| REQ-ALLOC-03 | 3 | P0 | Livré | Six adresses stables sur 10⁶ fenêtres et zéro allocation mesurée | fft::million_windows, zero_alloc::spectral_hot_path |
| REQ-SIMD-01 | 3 | P1 | Livré | Parité scalaire dans la tolérance publiée | simd::scalar_parity, simd::aligned |
| REQ-SPSC-01 | 4 | P0 | Livré | FIFO, déconnexion, pointeurs et débordement des curseurs | spsc::contracts, spsc::fifo_wrap, spsc::tests::counter_wrap |
| REQ-SPSC-02 | 4 | P0 | Livré | Épinglage libéré sur erreur et panique, refus atomique | spsc::pinned_collision_error_and_unwind, spsc::soa_atomic |
| REQ-SPSC-03 | 4 | P0 | Livré | 65 536 lots sans perte, 100 000 admissions avec évictions comptées | spsc::lossless, spsc::skip_stress |
| REQ-ALLOC-04 | 4 | P0 | Livré | Aucun appel à l’allocateur du canal SPSC au dernier état | zero_alloc::spsc_spectral_hot_path |
| REQ-DOC-01 | 4 | P0 | Livré | Contrats publics documentés et exemples compilés | deny(missing_docs), doctests, spsc_dscr_bridge |
| REQ-VM-01 | 4 | — | Exclu / Hors périmètre v0.2 | Double mapping MMU non portable sur iOS et IoT | Décision dans docs/architecture.md |

Dépôt déclaré [adiktiv-technologies/pulsr](https://github.com/adiktiv-technologies/pulsr). Adresse de contact, canal privé et destination éventuelle de registre privé en attente de décision de l’organisation. Aucune publication prévue par la CI.
