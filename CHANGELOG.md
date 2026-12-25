# Changelog

Les versions suivent SemVer.

## Unreleased

### Jalon 3

- Dernier état préalloué dans le noyau, avec compteur de publications et lecture empruntée.
- Feature `fft` avec std, FFT réelle périodique, spectre suivi et trois réductions dynamiques.
- Noyaux NEON, SSE2 et AVX2, tests de parité et endurance sur un million de fenêtres.

### Ajouts

- Fenêtres glissantes alignées, lignage par sous-bloc et commutation par trame.
- Feature `timeseries` sans dépendance, tampon SoA et horodatage exact des fenêtres.
- Exemple de projection SoA et contrôles de non-allocation, de portabilité et de reprise.

## 0.1.0

### Ajouts

- Noyau synchrone pulsr en Rust 2021 no_std + alloc, canaux simples et suivis.
- Chaînage de traitements emprunteurs et exemple de projection dynamique.
- Tampon local bipartite, deux politiques de saturation et alignement optionnel à 64 octets.
- Tests de non-allocation, vérification de portabilité et CI en lecture seule.
