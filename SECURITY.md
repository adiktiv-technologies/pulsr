# Sécurité de pulsr

## Signalement

Le canal privé et l’adresse de contact attendent la configuration de l’organisation. Ne pas publier de détail exploitable, secret ou donnée d’acquisition dans une issue ou une PR publique.

## Frontières de confiance

- Les dimensions et longueurs viennent de l’application. `geometry` refuse zéro, les puissances invalides et C < B avant allocation des arènes. `Validate` rejette les trames vides ou partielles. Voir `tests/core.rs`, tests `geometry` et `refusals`.
- Les étapes tierces s’exécutent dans le processus appelant. Borner les dimensions selon le budget disponible avant réservation. La projection utilise `try_reserve_exact` (test `projection_limits`). Les horodatages sont opaques et ne prouvent aucune origine.
- `Layout::array`, `align_to` et `extend` vérifient tailles et alignements. ZST et débordements donnent `InvalidCapacity` (`refusals`). Un pointeur nul donne `VmMappingFailed`. Un allocateur configuré pour interrompre le processus ou une saturation du système peuvent empêcher tout retour d’erreur.
- Dans `src/buffer.rs`, chaque arène a un seul propriétaire. L’allocation est unique, libérée avec le même layout. Un lot tient dans un emplacement entier. Les valeurs et métadonnées sont initialisées avant publication de la longueur. Les prêts empêchent l’écriture concurrente. Ne jamais déréférencer le pointeur de base hors des régions initialisées ou après libération.
- `RejectNewest` refuse sans mutation. `SkipOldest` rend les pertes observables. `wrap_and_retry` vérifie l’alignement, les limites des tranches et la reprise après déconnexion. `zero_alloc::hot_path` couvre le chemin chaud du thread synchrone.

## Contrôles

Après `cargo fetch --locked`, hors ligne avec outils et cibles installés, exécuter `CARGO_NET_OFFLINE=true ./scripts/check.sh`. Avec Gitleaks installé, `gitleaks dir .` inspecte le dossier local et `gitleaks git .` l’historique existant sans réseau.

Avec accès réseau et outils installés, exécuter `cargo audit` et `cargo deny check advisories licenses sources` pour actualiser les bases et contrôler le graphe verrouillé. Un cache hors ligne ne garantit pas la fraîcheur des avis. Ces commandes complémentaires ne font pas partie du script. La CI distante nécessite GitHub et rustup. Les jobs ont un accès en lecture seule. Le SHA de checkout provient de la [référence officielle v4.2.2](https://api.github.com/repos/actions/checkout/git/ref/tags/v4.2.2). Vérifier de nouveau le commit source à chaque mise à jour.

## Arènes du Jalon 2

`LocalSoaBipBuffer` utilise deux extensions de layout vérifiées. Les valeurs, horodatages et métadonnées ne se chevauchent pas. La base de chaque colonne respecte son alignement naturel, relevé à 64 octets sous `simd`. Les tailles sont vérifiées avant accès aux extrémités. L’écriture de la colonne temporelle suit immédiatement l’admission des valeurs sous emprunt exclusif, sans opération faillible entre les deux. Voir `timeseries::soa_lengths` et `timeseries::lockstep`.

`WindowStorage` maintient la tête à zéro et n’expose que le préfixe initialisé. Les déplacements de recouvrement utilisent une copie autorisant le chevauchement, après la fin du prêt. Le pas divise la fenêtre et représente un nombre entier de fiches. Voir `window::geometry`, `window::split_and_hop` et `window::bypass_and_error`.

Borner N avant construction pour les entrées non fiables. Le contrôle de capacité final suit l’allocation et un petit H augmente le coût de copie. Les temps et identifiants fournis par l’appelant ne constituent aucune preuve d’intégrité. Une erreur aval ne garantit pas une livraison unique en cas de reprise.

## Calcul spectral et dernier état

- `src/aligned.rs` vérifie le layout et refuse les ZST. Le stockage de valeurs Copy devient lisible après initialisation complète. Le dernier état ne publie ses métadonnées qu’après la copie d’une trame de longueur exacte. `clear` retire l’accès logique sans effacement sécurisé. Les pointeurs exposés servent au diagnostic. Voir `latest_sink::cadence` et `latest_sink::invalid_storage`.
- Les poids, l’entrée destructive, les puissances, la sortie réduite et le dernier état respectent l’alignement renforcé sous simd. Le scratch et le spectre sont des Vec de realfft avec leur alignement naturel. `fft::million_windows` contrôle six adresses. `fft::overlap_wrap` contrôle le recouvrement.
- `src/simd.rs` vérifie les longueurs avant les appels aux intrinsèques. Les chargements tolèrent des entrées non alignées, les boucles ne traitent que des groupes complets et les queues sont scalaires. AVX2 nécessite une cible compatible ou une détection positive. `src/reduction.rs` emprunte la représentation C de Complex<f32> comme paires de deux f32 sans modifier les données. Revalider cette disposition lors des mises à jour de num-complex. Voir `simd::scalar_parity`.
- Limiter N et D selon les ressources disponibles avant construction. Les allocations internes du plan et des Vec tiers peuvent interrompre le processus en cas d’épuisement. Les valeurs NaN, infinies ou d’amplitude excessive ne sont pas filtrées. Les entrées non fiables nécessitent une validation métier.

## Protocole SPSC et invariants de src/spsc.rs

Les deux extrémités ne sont pas clonables. Les appels de publication et de drainage exigent un emprunt exclusif de leur extrémité. Le partage interne de l’allocation brute est limité à T Copy + Send entre threads. Les pointeurs exposés servent au diagnostic. Les déréférencer pendant une écriture est interdit.

1. Chaque compteur est un usize sur une ligne distincte de 64 octets. La géométrie vérifiée borne 2C et 2K. Le masque vaut 2K − 1, la sentinelle usize::MAX ne peut donc désigner une case. Le producteur est l’unique auteur de tail. Il écrit valeurs, temps éventuels et métadonnées avant le store Release. Le load Acquire de tail rend ces écritures visibles au lecteur.
2. Le lecteur publie pin en Release. Un CAS AcqRel de head de h vers h valide ce candidat avant la lecture de tail, même après une longue suspension et un tour du compteur. Un saut concurrent postérieur acquiert cette publication. Les écritures suivantes ne peuvent franchir la base épinglée et provoquer un nouveau tour complet entre validation et prise. Le CAS AcqRel de h vers t détache uniquement un préfixe publié. Un échec Acquire relance la prise sans exposer de tranche.
3. Pour une concession de m ≤ K lots, le producteur avance séquentiellement vers la première collision possible en h + 2K. Tant que cette concession vit, aucun second drainage ne peut avancer la tête. À la collision, au moins K admissions après la concession ont rempli la file. Le producteur contrôle donc la base épinglée avant de réutiliser la première case. Le load Acquire de head voit la prise ou les sauts qui la suivent, puis celui de pin voit l’épinglage ou sa libération. Si la base correspond, Full précède toute écriture. Une prise concurrente portant sur les lots encore en file ne peut inclure la case d’écriture, située hors de ce préfixe.
4. SkipOldest tente un CAS AcqRel après écriture dans la case libre et avant publication. Un succès retire un seul lot et incrémente le compteur saturant. Un échec signifie que le lecteur a déjà libéré de la place. La garde Pin publie FREE en Release après la dernière lecture, sur retour, erreur ou déroulement de pile. Les indicateurs de vie sont publiés en Release et consultés en Acquire. Lire la fermeture avant tail empêche de manquer une dernière publication.
5. Les tests de stress contrôlent chaque paire livrée, les identifiants et la conservation comptable. Les tests ciblés couvrent collision, erreur, panique et débordement de usize. Ils ne constituent pas une exploration exhaustive des entrelacements. Une interruption définitive du lecteur pendant un prêt peut provoquer des refus Full persistants.
