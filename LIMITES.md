# Limites de l'éditeur rencontrées par la refonte du design Docker

Chaque point : ce que la cible demandait, ce que l'éditeur ne permet pas, et le repli pris.

| Sujet | Limite | Repli |
|---|---|---|
| Pastille d'état colorée (vert / gris / ambre / rouge) | Une icône ou un texte d'arbre ne peut pas être coloré. | `●` (en marche), `○` (arrêté), `‖` (en pause) ; l'état anormal est porté par la pastille de santé (`Tone::Danger`/`Warn`). |
| Pictos pause, crâne (kill), conteneur, globe | Absents de la table Lucide de l'éditeur. | « Mettre en pause » sans picto ; « Tuer » avec `x` en rouge ; l'image garde `package` ; le réseau utilise `link`. |
| Menus de cellule d'une table (`grid`) | Séparateurs, pictos et `danger` ignorés. | Le menu du listing de fichiers reste plat. |
| Bouton « copier » au survol d'une valeur | Pas de survol sur les cellules. | Ctrl+C sur la cellule ; « Afficher / Masquer » pour les secrets. |
| Tables clé / valeur sans en-tête | Un `grid` a toujours une ligne de titres. | Titres « Clé / Valeur » à largeur fixe. |
| Largeur des boutons et des champs | Pas de `width` sur un nœud quelconque. | Les champs courts sont mis côte à côte dans une `row`. |
| Cartes de statistiques : « sur 8 cœurs » | Le nombre de cœurs n'est pas donné par `docker stats`. | « 100 % = un cœur ». |
| Courbes de statistiques | Une seule série par carte, échelle automatique ; réseau et disque sont des cumuls. | Courbe du total cumulé. |
| Texte des SVG (graphe réseau, courbes) | `resvg` ne trouvait aucun texte avec `font-family="sans-serif"` seul. | Liste de polices explicite (`stats::FONT`) ; les courbes ne portent plus de texte (le titre est dans la carte). |
| Fenêtres : titre + sous-titre + croix | Le cadre de la fenêtre est celui de l'éditeur. | Sous-titre (la commande) en première ligne du corps ; pied de page constant (secondaire à gauche, Fermer puis principal à droite). |
| Fenêtre de build | 12 champs : ne tient pas sans défilement à 700 px. | Champs groupés par deux, la liste défile. |
| Onglets de la console | Pas de picto d'état dans un onglet. | `●` en cours, `✓` réussi, `✗` échec avec le code. |
