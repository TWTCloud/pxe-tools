# Plan : connexion, premier démarrage et nouveau port en React

Écrans et recommandations validés par l'auteur le 26 décembre 2026 (PR 481, captures `110` à `197`). Ce plan précise la
section « Connexion et premier démarrage » de [`PLAN.md`](PLAN.md) ; ses règles pour toutes les tâches restent valables.

## Ce qui est décidé

1. Le code de configuration passe avant la mise à jour ; la page de bienvenue disparaît.
2. L'étape « Usage » est séparée du réseau. Le moteur garde le rôle `console`.
3. Le premier compte demande 12 caractères, comme les autres.
4. Cinq abandons : bienvenue, « Autoriser la mise à jour », « Retour au code », étape « Options », installation
   d'Ansible pendant l'assistant.
5. L'usage sans PXE n'est affiché que lorsque le moteur sait le faire. Il ne figure dans aucun lot ci-dessous.
6. Tout reste derrière `PXE_TOOLS_CONSOLE_APP=1`. Sans cette variable, les pages actuelles sont servies telles quelles.
   La bascule demande un accord de l'auteur, à part.

## Principe

**Le serveur garde les adresses et décide de l'accès ; seul le rendu change.** Une demande de page `/init/…` ou `/login`
suit le même chemin qu'aujourd'hui : réseau privé, démarrage réseau inactif, code validé, session, redirections. Quand le
résultat serait une page et que la console React est activée, le serveur envoie la page d'entrée React à la place.

- **Une seconde page d'entrée**, `console/entree.html`, distincte de celle de `/app/`. Elle est servie sans session : elle
  ne contient aucune donnée et n'importe ni la source de données ni les écrans de la console.
- **Des réponses JSON** sous `/init/api/` et `/login/api/`, avec les contrôles des formulaires actuels : origine, réseau,
  code, limite d'essais, session. Les règles de validation sont extraites, jamais recopiées.
- **Une étape, une adresse.** Passer à l'étape suivante charge la page suivante : le serveur reste seul juge de ce qui est
  accessible, et une reprise après une coupure n'est pas un cas particulier.
- **Chaque lot est utilisable seul.** Une étape pas encore portée garde sa page actuelle, à la même adresse.
- **Aucune perte de secours.** Les formulaires actuels restent acceptés jusqu'à la bascule.

## Branche de départ

`main` suffit : la console React, son client et ses composants y sont. La PR 467 n'apporte que les réglages et les écrans
suivants, dont ces lots n'ont pas besoin. Une seule retouche en dépend : le port dans Réglages (captures `85`, `196`,
`197`), modifié à part, à la suite des Réglages (PR 414) et de leurs essais (PR 489).

La pile de code est partie de la PR 480, qui ajoute les essais dans de vrais navigateurs (`console/e2e/`), fusionnée depuis.

## Lots

Une PR par ligne, empilées dans cet ordre. Chacune apporte ses essais Rust, ses essais Vitest et son parcours Playwright.

| Lot | À l'écran | Ce que le moteur ajoute | Captures |
|---|---|---|---|
| 1. Mot de passe | rien de nouveau | 12 caractères pour le premier compte, dans le formulaire actuel aussi | 131 |
| 2. Entrée et code | « Entrez le code de configuration », refus, attente | seconde page d'entrée ; `GET /init/api/access`, `POST /init/api/code` avec `Retry-After` | 110 à 116 |
| 3. Compte | « Créez votre compte » | `POST /init/api/account`, erreurs champ par champ | 130, 131 |
| 4. Usage et réseau | choix de l'usage, adresses, prises, limites | `GET /init/api/setup`, `POST /init/api/network`, avec les réglages avancés des Réglages | 132, 133, 140 à 149 |
| 5. Vérification et arrivée | récapitulatif, options repliées, Git, accueil à l'arrivée | `POST /init/api/complete`, qui reçoit les options avec la confirmation ; état d'Alpine et du réseau pour l'accueil | 150 à 162 |
| 6. Mise à jour | proposée après le code, avancement, nouveau code | `/init/update`, état en JSON, installation et nouvelle recherche | 120 à 129 |
| 7. Connexion locale | connexion, refus, session terminée, reprise | `GET /login/api/options`, `POST /login/api/session`, 429 et 503 en JSON | 170 à 176 |
| 8. Annuaire | fournisseurs, compte de secours, accès à demander, neuf causes d'échec | causes d'échec transmises à la page au lieu d'un texte ; les redirections OIDC ne changent pas | 180 à 189 |
| 9. Nouveau port | confirmation depuis le nouveau port, refus | état et confirmation de l'essai en JSON | 190 à 195 |
| 10. Réinitialisation | attente, reconnexion, interruption | rien : `/init/reset-status` répond déjà en JSON | 165 à 168 |

| Lot | PR | Lot | PR |
|---|---|---|---|
| 1 | 483 | 6 | 495 |
| 2 | 485 | 7 | 496 |
| 3 | 487 | 8 | 497 |
| 4 | 488 | 9 | 498 |
| 5 | 490, 491, 493 | 10 | 500 |

Trois écarts avec ce tableau, décidés en codant :

- **Lot 5.** Les options se gardent une à une (`POST /init/api/options`) : un rechargement ne les perd plus, et un dossier
  refusé se dit tout de suite.
- **Lot 7.** Les boutons d'annuaire et le compte de secours (captures 180 à 184) y sont déjà : sans eux, une installation
  reliée à un annuaire aurait perdu sa connexion.
- **Lot 10.** `/init/reset-status` dit en plus si le démarrage par le réseau est encore actif : c'est ce qui décide si la
  configuration peut reprendre.

La mise à jour vient après le parcours complet : elle est facultative, et sans elle le parcours reste entier. Jusqu'au
lot 6, elle s'installe comme aujourd'hui, depuis les mises à jour de la console.

## Vérifier

- Tout ce que la CI peut vérifier y est : `cargo test`, Vitest, puis `console/e2e/` contre le vrai serveur dans Chromium,
  Firefox et WebKit, en clair et en sombre, à 320 et 390 px, au clavier, sans erreur ni demande vers l'extérieur.
- Chaque lot prouve aussi que, **sans** `PXE_TOOLS_CONSOLE_APP`, la page actuelle est inchangée.
- Le lot 2 fait l'objet d'une relecture de sécurité : page servie sans session, limite d'essais, origine.
- **Essais sur une vraie machine, pour Codex :** premier démarrage d'un paquet installé sur une VM, réseau réel avec
  chacun des trois modes DHCP, mise à jour APT pendant le premier démarrage, changement de port derrière un pare-feu.
