# Contribuer à pulsr

Créer une branche `type/sujet-court`, par exemple `feat/window-stage`. Utiliser Conventional Commits, par exemple `feat(window): validate hop`. Suivre SemVer et documenter les évolutions dans `Unreleased` du changelog. Signaler toute rupture d’API.

Ajouter un test de régression et relier la modification à un identifiant de `docs/plan.md`. Préserver Rust 1.81, le noyau sans dépendance et les emprunts sans allocation. Justifier chaque bloc unsafe par un commentaire SAFETY et vérifier les hypothèses 32 bits.

Avant la PR vers main, exécuter `./scripts/check.sh` et `cargo package --locked --list --allow-dirty`. Consulter `SECURITY.md` pour les audits complémentaires et le signalement privé.
