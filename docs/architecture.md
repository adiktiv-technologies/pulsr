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

Indices, longueurs et pertes utilisent `usize`. Les données 64 bits résident dans `BatchMeta` et la colonne temporelle optionnelle, sans atomiques. Les limites de `Layout` et le rejet des types de taille nulle bornent C à `isize::MAX` au plus, donc la somme de deux indices bornés par C tient dans `usize`. Desktop x86_64 et ARM64, mobile ARMv7 et ARM64, IoT Thumb et RISC-V 32/64 partagent le noyau. Un contrôle croisé de bibliothèque vérifie la compilation. L’édition de liens, le budget mémoire et les mesures temporelles sur matériel appartiennent à l’intégrateur.

## Fenêtrage et colonnes temporelles

`WindowInput::Sample` identifie le type à partir de la sortie précédente. Chaque appel à `.window(N, H)` relève le minimum de capacité du builder. Après contrôle des puissances de B et C, les étapes valident et allouent leur mémoire avant le contrôle final C ≥ max(B, N). L’ajout manuel par `.stage(WindowStage::new(...))` ne renseigne pas ce minimum. Préférer `.window` pour la validation de capacité.

Le tampon SoA contient les valeurs, puis les horodatages, puis les fiches de lots. Chaque colonne de mesures commence sur sa propre frontière d’alignement. Une seule paire tête/longueur gouverne les trois zones. Une admission vérifie les deux longueurs avant de modifier la file. `SkipOldest` laisse la position physique d’écriture inchangée.

Le tampon de fenêtre conserve N valeurs et N/G métadonnées où G = min(B, H). G divise B, N et H. Chaque ajout de G valeurs complète un nombre entier de fiches. Après émission, la copie chevauchante des N − H valeurs et des fiches correspondantes replace le premier échantillon à la base alignée. Le coût par glissement croît avec le recouvrement. `reset` oublie le préfixe sans libérer la mémoire.

Lorsque les bornes d’identifiants décrivent exactement les lots reçus, le bloc à l’offset i appartient au lot initial + ⌊i/B⌋. Sinon les bornes reçues sont conservées. Sans colonne temporelle, les heures restent celles des trames contributrices. Avec SoA, les horodatages proviennent exactement des échantillons extrêmes, sans interpolation.

`Bypassable` choisit son mode une fois par appel et fige son état en bypass. Une région multi-lots constitue un appel. Une erreur du consommateur arrête la trame après glissement de la fenêtre présentée. La file conserve la région entière. Réinjecter cette région peut donc répéter des échantillons ou des effets aval. Pour repartir à une frontière connue, réinitialiser l’étape via `stage_mut()` puis dédupliquer les sorties si nécessaire. Après une perte amont, appeler également `reset()` si les fenêtres ne doivent pas franchir la discontinuité.
