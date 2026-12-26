# Plan : intégrer la console React

**But.** Remplacer la console écrite en HTML par le serveur par une interface React, Tailwind et Kumo, claire pour
quelqu'un qui ne connaît pas l'outil, en gardant le moteur Rust de `server/`.

**Références.** La maquette et ses captures ([`reference/`](reference/README.md),
[`captures/`](reference/captures/README.md)), ses [notes](reference/src/maquette/NOTES.md), et la comparaison
avec le moteur ([`API.md`](API.md)).

**Plan validé le 22 décembre 2026.** Les abandons proposés dans [`PARITE.md`](PARITE.md) restent à confirmer.

## Décisions du 22 décembre 2026

1. La nouvelle console ne remplace l'ancienne qu'**à fonctions égales** : les écrans absents de la maquette sont
   dessinés avant d'être codés.
2. Après « Clôturer le suivi », le moteur accepte encore la fin d'installation.
3. Les tests de disque qui écrivent vont avec « Effacer un disque ».
4. Les modèles restent sous « Systèmes ».

Retenu par défaut, validé avec le plan :

- quand le moteur fait autrement que la maquette, **le texte s'adapte au moteur** ; il ne change que pour la
  clôture et les causes d'échec en français ;
- connexion, premier démarrage (`/init/*`) et confirmation d'un nouveau port **passent au nouveau style** (décision
  du 26 décembre 2026, qui remplace « restent des pages du serveur, inchangées »). Leurs écrans sont proposés dans
  la maquette et attendent la validation de l'auteur ; d'ici là, les pages du serveur restent en service. Voir
  « Connexion et premier démarrage » ;
- jusqu'à la bascule, `/app/` n'est servie que si `PXE_TOOLS_CONSOLE_APP=1` ;
- l'installation groupée reste derrière la sélection, les mots de confirmation ne changent pas, les tailles sont
  en Go, JetBrains Mono reste. La police de texte est Hanken Grotesk depuis le 23 décembre 2026 ; les captures de
  référence antérieures montrent encore Mona Sans.

## Règles pour toutes les tâches

- Une tâche, une session neuve, une branche partant de `main`. Commits locaux ; **ni push ni PR sans demande
  explicite**. Dépôt public : aucune donnée personnelle, aucun secret.
- Aucun essai contre un serveur PXE ou une machine réelle, aucun banc QEMU (`ci:pxe-*`).
- **Moteur : Opus 5.6. Interface : Sonnet 5.6, relu par Opus 5.6** avant d'être déclarée finie.
- Interface : partir des composants de la maquette, ne rien redessiner. Réglages d'origine du menu latéral de
  Kumo (durée, courbe, largeur, opacité des icônes). Bleu réservé à l'action, rouge à ce qui efface, une seule
  bannière à la fois, pas de jargon sans explication, aucune décoration qui ne sert à rien. `useEffect`
  seulement pour se brancher à l'extérieur, avec un commentaire qui dit pourquoi.
- Chaque écran : 1440 px et 390 px, clair et sombre, au clavier.
- Les routes, les droits et les pages de l'ancienne console ne changent pas, sauf indication de la tâche.

## Transition : les deux consoles côte à côte

| Période | `/` et `/admin/…` | `/app/` |
|---|---|---|
| Construction (phases 0 à 2) | ancienne console, inchangée | nouvelle, derrière `PXE_TOOLS_CONSOLE_APP=1` |
| Bascule (B2) | `/` ouvre la nouvelle ; l'ancienne reste à `/admin/…`, liée en pied de menu | nouvelle |
| Après une version stable (B3) | pages anciennes retirées, redirections | nouvelle |

Les deux partagent la session, les droits et la base : on peut passer de l'une à l'autre sans rien perdre. La
comparaison visuelle de la CI (`tools/ui-audit/`) reste **sans aucun écart** pendant les phases 1 et 2 : c'est la
preuve que l'ancienne n'a pas bougé. Revenir en arrière après la bascule consiste à annuler le commit B2.

## Architecture

- `console/` (nouveau) : Vite en plusieurs fichiers (`base: "/app/"`, `assetsInlineLimit: 0`, sans
  `vite-plugin-singlefile`), React 19, Tailwind 4, Kumo 2.22.0, adresses après `#`, Node 26 (`.node-version`).
- `console/src/api/types.ts` est le **contrat** entre interface et moteur ; `client.ts` parle au serveur ;
  `demo/` sert les données de la maquette (avec `?parc=vide`, `?service=arrete` et les commandes
  « Maquette ») quand `VITE_DEMO=1`, et n'entre jamais dans une construction publiée.
- `console/contract/*.json` : une réponse d'exemple par lecture, vérifiée par TypeScript côté interface et par
  un test Rust (mêmes clés) côté moteur.
- `server/build.rs` embarque `console/dist` s'il existe. `PXE_TOOLS_REQUIRE_CONSOLE=1` fait échouer une
  construction publiée sans lui ; `cargo test` reste possible sans Node.
- API sous `/admin/api/`, règles au §2 d'[`API.md`](API.md).

## Points de vigilance

| Cas | Attendu | Test, tâche |
|---|---|---|
| La session expire pendant une saisie | retour à la connexion avec une phrase, pas d'écran vide | `redirige_vers_la_connexion_sur_401`, S1 |
| Le serveur redémarre (réglages réseau) | « Le serveur redémarre », puis reprise seule | `reprend_apres_une_coupure`, S1 |
| Compte aux droits limités | menus et boutons absents ; un 403 explique | `masque_ce_que_le_compte_ne_peut_pas_faire`, U1 |
| Double clic ou retour arrière sur une action qui efface | un seul envoi | `n_envoie_qu_une_fois`, U2 |
| L'inventaire change entre le choix du disque et la validation | refus lisible, retour au choix du disque | `revient_au_disque_sur_409`, U3 |

## Vérifier

```bash
cargo +1.96.0 test --locked --manifest-path server/Cargo.toml
```

```bash
cd console && npm ci && npm test && npm run build
```

Comparer des écrans à la maquette, l'interface tournant en mode démo **construit** : le serveur de
développement ne transpile pas `light-dark()`, ce qui crée de faux écarts en sombre.

```bash
cd console && VITE_DEMO=1 npm run build && VITE_DEMO=1 npm run preview -- --host 127.0.0.1
```

Puis, depuis `docs/maquettes/console-react/reference/` :

```bash
npm run captures -- --base=http://127.0.0.1:4173/app/ --seulement=1 --sortie=dist/essai
```

```bash
npm run comparer -- dist/essai
```

Deux passes d'un même écran, avec le même Chrome, sont identiques à l'octet près. Une tâche d'interface est reçue quand ses captures
sont identiques, ou quand chaque différence est montrée et expliquée. Les scénarios cherchent les boutons par
leur libellé : un libellé changé se voit tout de suite.

## Tâches

Ordre : **S4** peut partir tout de suite. **M1 → M2** avant tout écran. **S1 → S2** et **S3** ensuite. Puis les
tranches de la phase 2 dans l'ordre : le moteur (`A`) une à la fois, car il touche le même aiguillage ;
l'interface (`U`) d'une tranche peut avancer pendant le moteur de la suivante, dès que son contrat existe.

### Phase 0 : compléter la maquette

**M1. Aligner la maquette sur le moteur** — Sonnet 5.6, relu par Opus 5.6.
- Fichiers : `reference/src/maquette/**`, `reference/captures/`.
- Réussi quand : les 34 écarts du §5 d'[`API.md`](API.md) sont traités ou renvoyés à M2, chacun coché ; à
  390 px, l'onglet actif d'une fiche n'est plus rogné par la flèche de défilement (capture `43`) ; les captures
  sont refaites ; les écrans modifiés sont montrés et validés.
- Tests : `npm run build`, parcours des captures sans erreur.

**M2. Dessiner les écrans absents** — Opus 5.6 (c'est de la conception, pas du code d'écran). Une session par
domaine : appareils et installation, systèmes et modèles, réglages et Ansible, comptes.
- Fichiers : `reference/src/maquette/**`, `reference/captures/scenarios.mjs` et les images.
- À concevoir, pas seulement à recopier : les tâches du serveur sous « Activité », le suivi d'un effacement et
  d'un test, la présence des appareils, les 18 droits rangés en lots lisibles.
- Réussi quand : chaque ligne de [l'inventaire de parité](PARITE.md) a sa place à l'écran ou est proposée à
  l'abandon avec sa raison ; les fonctions rares sont rangées sous « Avancé » sans alourdir le parcours simple ;
  les nouveaux écrans ont leurs captures et **sont validés avant tout code**.
- Tests : `npm run build`, `npm run captures`.

### Phase 1 : le socle

**S1. Socle de l'interface** — Sonnet 5.6, relu par Opus 5.6. Dépend de M1.
- Fichiers : `console/` (créer), `THIRD-PARTY.md`, `third_party/licenses/`.
- Contenu : construction, thème, coquille, adresses, recherche, aide, client d'API (401, 503, coupure), mode
  démo, libellés des cases à cocher de Kumo en français.
- Réussi quand : `dist/` n'a ni script ni style dans la page et aucune police en `data:` ; aucune variable
  `--sidebar-*` n'est redéfinie ; les notices des paquets livrés sont ajoutées.
- Captures : `95` à `101`.
- Tests (Vitest) : `redirige_vers_la_connexion_sur_401`, `reessaie_apres_un_503`,
  `reprend_apres_une_coupure`, `lit_l_adresse_apres_le_diese`.

**S2. Le serveur sert `/app/`** — Opus 5.6. Dépend de S1.
- Fichiers : `server/build.rs` (créer), `server/src/web/console.rs` (créer), `server/src/web.rs`,
  `server/src/web/ui.rs`, `docker/pxe-tools/Dockerfile` (étape `node:26-trixie-slim`), `.dockerignore`,
  `packaging/native/build-local-package.py`, `.github/workflows/application-ci.yml`,
  `.github/workflows/apt-package-candidate.yml`, `.node-version`.
- Réussi quand : sans la variable, `/app/` répond 404 ; avec elle, il faut une session ; la politique de contenu
  ajoute seulement `script-src 'self'; connect-src 'self'` et le navigateur ne signale **aucune violation**
  (`CSPProvider disableStyleElements` de Kumo, règles de Base UI recopiées) ; image Docker et paquet `.deb`
  contiennent l'interface ; la comparaison visuelle de l'ancienne console est sans écart.
- Captures : aucune nouvelle (celles de l'ancienne console restent identiques).
- Tests (Rust) : `app_inactive_par_defaut`, `app_exige_une_session`, `app_envoie_sa_politique_de_contenu`,
  `fichiers_de_app_mis_en_cache`.

**S3. Socle de l'API** — Opus 5.6.
- Fichiers : `server/src/web/console_api.rs` (créer), `server/src/web.rs`, `server/src/web/admin.rs`,
  `console/src/api/types.ts`, `console/contract/me.json`.
- Produit : lecture JSON bornée, erreurs communes, droits, `GET /admin/api/me`, lectures simultanées admises.
- Captures : aucune.
- Tests : `api_refuse_une_origine_etrangere`, `api_refuse_un_corps_non_json`, `api_applique_les_droits`,
  `api_sert_des_lectures_simultanees`, `me_ne_contient_aucun_secret`.

**S4. Accepter la fin d'installation après une clôture** — Opus 5.6. Indépendante, utile dès maintenant.
- Fichiers : `server/src/install.rs`, `server/src/web/activity.rs`.
- Règle : la fin est acceptée si la dernière installation de l'appareil a été close par un administrateur et que
  l'appareil est toujours « en installation ». Après une correction d'état ou une annulation, elle reste refusée.
- Réussi quand : l'installateur reçoit 200 ; l'appareil devient installé ou en échec ; les autres signaux
  restent refusés et il est vérifié qu'ils ne font pas échouer l'installateur.
- Captures : aucune (les écrans `35` à `37` montrent déjà le résultat attendu).
- Tests : `fin_acceptee_apres_cloture`, `fin_refusee_apres_correction_d_etat`,
  `fin_refusee_apres_annulation`.
- Livrée par la PR #377 : la clôture pose `_closed_action_id` (`install::CLOSED`) dans
  `machines.install_config_json`. **A1** : clé présente sur un appareil « en installation » = « Résultat
  inconnu ». **A2** : la correction d'état doit continuer à la retirer. **A4** : la route
  `/installations/{id}/cancel` ne journalise toujours rien.

### Phase 2 : par tranches

Chaque tranche a une tâche moteur (`A`, **Opus 5.6**) et une tâche interface (`U`, **Sonnet 5.6 relu par
Opus 5.6**).

**Commun aux `A`.** Fichier neuf `server/src/web/console_api/<domaine>.rs`, le module HTML dont la logique est
extraite, `console/src/api/types.ts` et `console/contract/`. Le contrat est écrit et commité **en premier**.
Reçue quand les lignes d'[`API.md`](API.md) portant son numéro répondent, avec les droits et les refus de
l'ancienne page, et que la comparaison visuelle de l'ancienne console est sans écart. Tests : par écriture, un
succès, un refus et un droit manquant ; par lecture, un test de contrat.

**Commun aux `U`.** Fichiers `console/src/pages/<écran>.tsx`, repris de la maquette. Dépend de S1 et du contrat
de sa tranche. Reçue quand ses captures sont comparées en mode démo et que ses parcours sont rejoués contre un
serveur local à base fictive (`tools/ui-audit/seed.py`). Ses écrans dessinés en M2 ajoutent leurs captures.

#### 1. Appareils, en lecture — captures `10`, `12`–`15`, `40`–`50`
- **A1** `console_api/devices.rs`, d'après `web/fleet.rs`, `web/devices/{readiness,inventory}.rs`.
  L'état affiché est calculé par le serveur (13 états, dont « Résultat inconnu » quand le suivi est clos) ; le
  système installé n'est rendu que pour un appareil installé ; le dernier démarrage réseau vient des sessions de
  démarrage ; la présence (en ligne, hors ligne, récupération) est rendue à part de l'état. Tests : `etat_affiche_par_statut`, `resultat_inconnu_apres_cloture`, `liste_filtree_et_paginee`,
  `fiche_sans_secret`.
- **U1** `appareils.tsx`, `fiche.tsx`, `schema.tsx`. Actualisation toutes les 5 s, suspendue quand l'onglet est
  caché. Tests : `masque_ce_que_le_compte_ne_peut_pas_faire`, `suspend_l_actualisation_en_arriere_plan`.

#### 2. Actions sur un appareil — captures `51`–`55`
- **A2** `console_api/device_actions.rs`, d'après `web/device_operations.rs`, `web/device_settings.rs`,
  `web/devices/{diagnostics,wipe,removal}.rs`. Annuler une demande retire aussi la tâche serveur ; la
  correction d'état n'accepte que « prêt », « installé », « échec » ou « à inventorier » (écrans validés le
  22 décembre 2026). Tests : `effacement_exige_le_mot`, `annuler_la_demande_retire_la_tache`,
  `correction_limitee_aux_quatre_etats`, `suppression_signale_les_operations_en_cours`.
- **U2** `actions.tsx`, onglet Réglages de `fiche.tsx`. Aucun « Annuler » pour un effacement ou un inventaire ;
  les tests qui écrivent sont dans « Effacer un disque » ; on ne promet pas un redémarrage. Tests :
  `n_envoie_qu_une_fois`.

#### 3. Installation — captures `11`, `16`, `20`–`28`
- **A3** `console_api/install.rs`, d'après `web/devices.rs` (`plan_installation`) et
  `web/devices/{systems,linux,windows,advanced,bulk}.rs`. Programmer ne redémarre rien. Debian demande image et
  modèle ; l'adresse fixe n'existe que pour Debian ; Windows n'a qu'une affectation à la fois, d'une heure ; les
  refus d'image tiennent compte de l'architecture et du numéro de série du disque. Tests :
  `programmer_ne_redemarre_rien`, `adresse_fixe_refusee_hors_debian`, `windows_une_seule_affectation`,
  `disque_change_donne_409`, `groupee_verifie_les_empreintes`.
- **U3** `installer.tsx`, `groupee.tsx`. La dernière étape liste les partitions perdues ; l'installation groupée
  commence par la vérification du serveur, redémarrage décoché. Tests : `revient_au_disque_sur_409`.

#### 4. Suivi, activité, tâches, accueil, notifications — captures `01`–`03`, `30`–`38`, `60`–`61`, `98`
- **A4** `console_api/activity.rs`, `web/failure.rs` (créer : cause et marche à suivre par étape), d'après
  `web/{activity,overview,notifications,worker_status}.rs`. La clôture est journalisée par les deux routes ; les
  inventaires entrent dans l'activité ; les tâches du serveur ont leur liste, leur détail et leur relance ; le
  suivi couvre aussi l'effacement et le test de disque ; chaque étape de `checkpoints.json` a son explication, avec une phrase de
  repli. Tests : `chaque_etape_a_une_explication`, `cloture_journalisee_des_deux_routes`,
  `activite_contient_les_inventaires`, `accueil_selon_les_droits`.
- **U4** `accueil.tsx`, `suivi.tsx`, `activite.tsx`, notifications de la coquille. L'actualisation s'arrête sur
  401, 403 ou 404. Tests : `arrete_l_actualisation_quand_le_suivi_disparait`.

#### 5. Systèmes et catalogue — captures `70`–`75`
- **A5** `console_api/systems.rs`, d'après `images.rs`, `web/{images,winpe,linux_boot,media_upload,jobs}.rs`.
  La liste réunit distributions, Windows, Red Hat et Proxmox, avec pour chaque action si elle est permise et
  pourquoi ; la suppression répond 202. Tests : `liste_reunit_les_sources`, `suppression_refusee_dit_pourquoi`.
- **U5** `systemes.tsx`. Envoi d'ISO avec progression, type `application/octet-stream` imposé, un à la fois ;
  pas de taille ni d'octets inventés. Tests : `envoi_impose_son_type`.

#### 6. Modèles — captures `76`, `77`
- **A6** `console_api/presets.rs`, d'après `web/presets.rs`, `web/presets/`, `preset_import.rs`. Jamais
  d'empreinte ni de mot de passe chiffré, y compris à l'export ; compte `root` refusé ; 12 à 128 caractères.
  Tests : `aucun_secret_dans_un_modele`, `export_sans_secret`, `import_de_meme_nom_met_a_jour`.
- **U6** `modeles.tsx`. Les neuf familles ; les réglages Debian avancés rangés sous « Avancé ». Tests :
  `mot_de_passe_vide_conserve_l_ancien`.

#### 7. Réglages — captures `80`–`82`, `84`
- **A7** `console_api/settings.rs`, d'après `web/{settings,onboarding,certificates,acme,console_port,updates}.rs`.
  Réutiliser la validation réseau existante ; certificat et clé séparés ; port à l'essai puis confirmé ; ajouter
  la date et le mode de la recherche de mises à jour. Tests : `dhcp_sans_confirmation_refuse`,
  `certificat_exige_la_cle`, `remise_a_zero_exige_le_mot`.
- **U7** `reglages.tsx`, `sections.ts`. L'écran survit au redémarrage de la console après un réglage réseau.
  Tests : `reprend_apres_application_reseau`.

#### 8. Ansible — captures de M2
- **A8** `console_api/ansible.rs`, d'après `web/{ansible_settings,device_ansible,preset_ansible}.rs`. Le mot de
  passe du coffre sert une fois et n'est jamais relu. Tests : `coffre_jamais_relu`, `approbation_perimee_409`.
- **U8** écrans de M2. Tests : `approbation_montre_ce_qui_change`.

#### 9. Comptes et jetons — captures `83`, `90`, `91`
- **A9** `console_api/accounts.rs`, d'après `web/{access,profile,groups,oidc}.rs`. Modifier un compte ne perd
  aucun des 18 droits non affichés ; secret d'un jeton rendu une seule fois ; un administrateur et un compte de
  secours restent toujours. Tests : `modification_preserve_les_droits`, `secret_rendu_une_fois`,
  `dernier_administrateur_conserve`.
- **U9** `compte.tsx`, section Comptes de `reglages.tsx`. Désactiver, pas supprimer. Tests :
  `secret_copiable_puis_oublie`.

### Connexion et premier démarrage

Proposition du 26 décembre 2026. **Rien n'est codé avant que l'auteur ait validé les écrans** (captures `84`, `85` et
`110` à `197`, notes dans [`NOTES.md`](reference/src/maquette/NOTES.md)). Deux façons de les réaliser :

| | Pages du serveur rhabillées | Écrans React |
|---|---|---|
| Interface | recopier en HTML et CSS les composants Kumo utilisés (cartes à choix, champ secret, avancement, fenêtre du dossier des ISO), puis les tenir à jour à la main | reprendre la maquette telle quelle, avec les composants que la console a déjà |
| Moteur | aucune réponse nouvelle ; les gabarits de `setup.rs`, `startup_updates.rs`, `onboarding.rs`, `onboarding/options.rs`, `sessions.rs`, `oidc.rs`, `console_port.rs` sont réécrits | une réponse JSON pour le code, la mise à jour, le compte, le réseau, les options, la fin, la connexion et le port ; les contrôles existants sont gardés |
| Sécurité | rien ne change | une seconde page d'entrée, servie sans session : elle ne contient que ces écrans, ni données ni routes de la console. À relire par un auditeur |
| Sans JavaScript | possible | impossible, comme pour la console |
| Coût | trois tâches d'interface, puis une double maintenance à chaque évolution du style | deux tâches de moteur, deux d'interface, une relecture de sécurité ; ensuite, une seule base à tenir |

**Recommandation : les écrans React.** Le coût de départ est plus élevé, mais ces écrans se servent des mêmes composants
que la console et n'en divergeront pas. Trois points restent au serveur : les redirections de l'annuaire (OIDC), la pose
des cookies et les limites d'essais, qui répondent en JSON avec `Retry-After`.

Ordre conseillé, chaque étape étant utilisable seule :

1. page d'entrée sans session, connexion et ses refus. L'ancienne page de connexion reste accessible tant que la bascule
   n'est pas faite, pour ne jamais enfermer un administrateur dehors ;
2. confirmation du nouveau port, avec la correction de l'écran des réglages (capture `85`) ;
3. premier démarrage et réinitialisation. L'étape « Usage » n'est qu'un regroupement à l'écran : le moteur garde le rôle
   `console` ;
4. arrivée dans la console.

### Phase 3 : bascule

**B1. Vérifier la parité** — Opus 5.6. Chaque ligne de [`PARITE.md`](PARITE.md) est rejouée ou abandonnée avec
accord ; toutes les captures sont comparées ; parcours au clavier. Livrable : `PARITE.md` coché.

**B2. Basculer** — Opus 5.6, sur accord explicite.
- Fichiers : `server/src/web.rs`, `web/sessions.rs`, `web/oidc.rs`, `web/admin.rs`, `web/ui.rs`, `console/`.
- Réussi quand : `/` et la fin de connexion ouvrent `/app/` ; l'ancienne console reste accessible par un lien ;
  la variable d'activation disparaît. Tests : `la_racine_ouvre_la_nouvelle_console`,
  `l_ancienne_console_reste_servie`.

**B3. Retirer l'ancienne console** — plus tard, après une version stable ; à planifier à ce moment-là.
