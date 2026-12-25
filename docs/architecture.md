# Architecture de pulsr

## Flux synchrone

Le moteur aval possède le temps, l’acquisition, les entrées-sorties et l’allocateur. Le canal valide les trames et appelle le consommateur sur la pile courante. Il n’ouvre aucun descripteur et ne démarre aucun thread. La capacité du pipeline décrit la géométrie du tampon optionnel. Construire le pipeline seul ne réserve aucune file.

1. `build` vérifie B et C puis appelle `allocate(B)` dans l’ordre du chaînage. B reste la référence d’ingestion. Chaque étape choisit sa propre dimension et réserve sa mémoire de travail.
2. `push` vérifie une longueur positive divisible par B via `Validate`. Une région forme une trame, même si elle contient plusieurs lots. `process` peut produire zéro, une ou plusieurs trames. Une étape souhaitant traiter chaque lot séparément découpe son entrée en blocs de B.
3. Le GAT `FrameFamily::Frame<'a>` décrit la même représentation pour chaque emprunt. Le HRTB `for<'a> FnMut(...)` permet de prêter un tampon de sortie pendant l’appel sans lier sa durée de vie à celle de l’entrée. `Chain` et `Pipeline` transmettent directement une fermeture à `process`. Aucune boîte dynamique. La borne `T: 'static` porte sur le type des éléments, la tranche reste temporaire.

## Arène locale

B = 2^k et C = 2^q avec q ≥ k. La tête et la longueur restent multiples de B. La prochaine écriture commence à `(head + len) & (C - 1)`, au plus à C − B. Une seule copie de B éléments remplit un emplacement sans trou. La région A contient `min(len, C - head)` éléments, la région B le reste depuis zéro. Avancer la tête au bord promeut automatiquement B. Le curseur est conservé à vide.

Un seul `Layout` juxtapose C valeurs et C/B enregistrements alignés. Seule la base est garantie alignée à 64 octets avec `simd`. Les lots suivants conservent cet alignement si leur taille en octets en est multiple. Le tampon est local, sans synchronisation.

`RejectNewest` conserve l’état sur refus. `SkipOldest` libère exactement un lot et incrémente un compteur saturant. Les identifiants partent de zéro et suivent les admissions réussies. Après `u64::MAX` toute nouvelle admission renvoie `Full` pour éviter la réutilisation. Les horodatages viennent de l’appelant. `front` fusionne les bornes de la première et de la dernière métadonnée de A.

Le drainage renvoie le nombre d’éléments livrés en cas de succès. Chaque région est retirée après `Ok`. Une erreur conserve la région refusée et la suite. Les effets déjà produits dans une étape ou un consommateur ne sont pas annulés. Prévoir un traitement idempotent si une reprise est nécessaire.

## Portabilité

Indices, longueurs et pertes utilisent `usize`. Les données 64 bits restent dans `BatchMeta`, sans atomiques. Les limites de `Layout` et le rejet des types de taille nulle bornent C à `isize::MAX` au plus, donc la somme de deux indices bornés par C tient dans `usize`. Desktop x86_64 et ARM64, mobile ARMv7 et ARM64, IoT Thumb et RISC-V 32/64 partagent le noyau. Un contrôle croisé de bibliothèque vérifie la compilation. L’édition de liens, le budget mémoire et les mesures temporelles sur matériel appartiennent à l’intégrateur.
