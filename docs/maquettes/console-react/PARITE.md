# Parité : ce que la console actuelle fait et que la maquette ne dessine pas

Inventaire du 22 décembre 2026, établi en lisant `server/src/web/` et la maquette ; rien n'a été exécuté. La
bascule ([`PLAN.md`](PLAN.md), B2) attend que chaque ligne soit reprise, ou abandonnée avec accord.

Une ligne est cochée quand elle est **dessinée (M2) et codée**, vérifiée le 25 décembre 2026 en lisant les écrans
de `console/src/` face à l'ancienne page et à l'API. Les essais navigateur et sur machine réelle sont suivis
ci-dessous. Entre parenthèses figure le fichier de l'ancienne console sous
`server/src/web/`, puis droit requis. Une ligne non cochée dit ce qui lui manque. Le titre de chaque partie donne sa
tranche du plan.

## Connexion et premier démarrage

Hors périmètre le 22 décembre 2026, dessinés et validés le 26 : connexion locale, annuaire (OIDC) et
compte de secours, échec OIDC et « accès à demander », expiration de session, limite d'essais, premier démarrage (code,
mise à jour, administrateur, réseau et options, réinitialisation en cours), confirmation d'un nouveau port. Chaque
fonction a sa ligne dans [`NOTES.md`](reference/src/maquette/NOTES.md). Jusqu'à leur réalisation, la nouvelle console
renvoie proprement aux pages du serveur (401, déconnexion).

## Commun à toute la console (S1, S3)

- [x] Sonde de santé `GET /api/health` (`web.rs`, sans compte) : servie par le serveur, commune aux deux consoles ;
      rien à porter
- [x] Déconnexion réelle ; masquée pour un compte externe (`sessions.rs`, `web.rs`)
- [x] Maintien de session à l'activité et expiration annoncée (`ui/console-request.js`, `/admin/session`)
- [x] États communs : accès refusé, appareil introuvable, serveur occupé, authentification indisponible (`admin.rs`)
- [x] Menus, recherche et boutons selon les droits (`admin.rs`, `ui.rs`)
- [x] Notifications : non lues, alertes du navigateur, messages à l'arrivée (`notifications.rs`, `ui/navigation.js`)

## Appareils (tranches 1 et 2)

- [x] Filtre « Échecs » et filtre par état précis (`fleet.rs`, devices.read)
- [x] Actualisation automatique ; dernière opération et son lien sur la ligne (`fleet.rs`, devices.read)
- [x] Présence : en ligne, hors ligne depuis une heure, mode récupération (`device_settings.rs`, devices.read)
- [x] Compte rendu d'une suppression par lot : en cours, déjà absents, 100 au plus (`devices/removal.rs`,
      devices.delete)
- [x] Demande en attente avec compte à rebours, envoi et absence de confirmation (`devices/command_status.rs`,
      devices.power)
- [x] Sessions de démarrage réseau : menu servi, entrée lancée (`devices/inventory.rs`, devices.read)
- [x] Journal des événements de l'appareil (`devices/inventory.rs`, devices.read)
- [x] Matériel détaillé : BIOS, noyau, processeur, barrettes, adresses, pilotes, sorties vidéo, USB
      (`devices/inventory.rs`, devices.read)
- [x] Disques détaillés : transport, série et WWID, erreurs, systèmes de fichiers, eMMC et SD
      (`devices/inventory.rs`, devices.read)
- [x] Historique des tests par disque, note A à D, conseil d'emploi (`devices/disk_history.rs`, devices.read)
- [x] Tests de disque : quatre en lecture et trois qui écrivent, plusieurs disques, en parallèle ou non, action
      après, annulation (`devices/diagnostics.rs`, disks.diagnose, disks.wipe)
- [x] Réparer un disque noté D : écriture de toute la surface choisie d'avance, confirmation saisie
      (`devices/diagnostics.rs`, disks.wipe)
- [x] Effacement de plusieurs disques, mode par disque, arrêter ou redémarrer après (`devices/wipe.rs`, disks.wipe)
- [x] Réservation DHCP : voir et retirer (`devices.rs`, deployments.write)
- [x] Démarrage local à trois états ; correction vers chacun des états utiles (`device_settings.rs`, devices.write)
- [x] Sur la fiche, accès de la configuration prévue (compte, root, clés publiques) et systèmes repérés à
      l'inventaire sous le démarrage local (`devices/inventory.rs`, `device_settings.rs`, devices.read)
- [x] Ansible sur un appareil : synchroniser, redéployer, réessayer, automatique (`device_ansible.rs`, ansible.run)

## Installation (tranche 3)

- [x] Debian : version, architecture (amd64, arm64), autre image que celle du modèle (`devices.rs`)
- [x] Réseau : préfixe, DNS, réservation DHCP (`devices.rs`)
- [x] Réseau par installation, carte par carte : carte principale, adresse fixe, VLAN, agrégats, avertissements à la
      revue (`devices/network.rs`) — codé dans « Partitionner à la main »
- [x] Surcharge Ansible pour une installation (`preset_ansible.rs`)
- [x] Domaine, compte et réglages Debian propres à une installation (`devices/overrides.rs`)
- [x] Dernière configuration de l'appareil proposée à la réinstallation (`devices/saved.rs`) — codé en guidé
- [x] Installer après le diagnostic en cours (`devices.rs`)
- [x] Configurateur avancé puis revue : partitions, RAID, LVM, VLAN, agrégation, pré-effacement, sources approuvées
      (`devices/advanced.rs`) — VLAN et agrégats par la ligne « carte par carte »
- [x] Partitionnement à la main à l’installation, avec ou sans modèle, et pré-effacement disque par disque
      (`devices/manual.rs`)
- [x] Enregistrer la configuration d’une installation comme modèle, depuis la fiche (`devices/model.rs`,
      presets.write)
- [x] Disques d’une recette choisis à chaque installation, effacement et série exigée compris (`devices/recipe.rs`)
      — codé dans « Partitionner à la main »
- [x] Capacités, espace libre et capacité RAID pendant la composition d’une recette, exemples posés sur les disques
      connus (`ui/debian-configurator.js`)
- [x] Autres Linux : modèle facultatif, architecture, mot de passe confirmé (`devices/linux.rs`)
- [x] Kickstart : langue, clavier, fuseau, clés SSH et journal Anaconda. Partitionnement simple,
      LVM ou RAID 1 avec vérification des disques à effacer. Le serveur indique les images
      compatibles avec Ansible et le refus d’un disque sans identifiant.
- [x] Applications selon la compatibilité serveur. Fedora 43 à 45 permet de les choisir avec
      les réglages Kickstart et le partitionnement manuel.
- [x] Windows : édition, langue, clé de produit, règles Server, playbook (`devices/windows.rs`)
- [x] Affectation Windows : suivi, retrait, unicité, expiration (`devices/windows.rs`)
- [x] Groupée : revue par appareil, pré-effacement, réseau, résultats (`devices/bulk.rs`)

Droit pour toute la partie : deployments.write.

## Suivi, activité et tâches du serveur (tranche 4)

- [x] Tâches du serveur : liste filtrée, détail, journal, relance (`jobs.rs`, jobs.read, logs.read, administrateur)
      — nouvel écran sous « Activité »
- [x] Résultat de l'application réseau et retour aux réglages (`jobs.rs`, administrateur)
- [x] Activité : auteur, dernier message, tous les statuts, filtre par appareil, pagination (`activity.rs`,
      activity.read)
- [x] Suivi d'un effacement : avancement par disque, à extraire du journal en texte ; le moteur n'a ni blocs
      défectueux ni fin estimée, réservés aux tests (`activity.rs`)
- [x] Suivi d'un test de disque (`activity.rs`)
- [x] Journaux : installation et post-installation à télécharger, effacement et test à l'écran (`activity.rs`,
      logs.read)
- [x] Annuler ou clôturer un effacement ou un test (`activity.rs`, deployments.write, activity.close)
- [x] Reprogrammer après un échec d'effacement ou de test (`activity/steps.rs`)
- [x] Étapes « supposée », « non signalée », « non atteinte » (`activity/steps.rs`)
- [x] Accueil : réseaux écoutés, fichiers de démarrage, tâche en attente depuis 5 min, prochaine étape
      (`overview.rs`, settings.read)

## Systèmes, catalogue et modèles (tranches 5 et 6)

- [x] Dernière image de récupération par architecture : ni désactivable ni supprimable (`images.rs`)
- [x] Usages : modèles en plus des appareils (`images.rs`)
- [x] Relancer un téléchargement ; états « en attente » et « fichiers manquants » ; transferts (`images.rs`)
- [x] Téléchargement sans progression depuis cinq minutes : le dire et le relancer (`images.rs`, images.write pour
      relancer)
- [x] Préparation du système de service (`images.rs`)
- [x] Sélection multiple au catalogue (`images.rs`, images.write)
- [x] arm64, canaux, versions archivées (`images.rs`)
- [x] Windows : lien Microsoft, Server d'évaluation et langues (`images/windows_catalog.rs`, images.write)
- [x] Import WIM, ESD, WinPE ; empreinte ; préparations récentes (`images.rs`, images.write)
- [x] Red Hat : plusieurs DVD, import par lien (`images/rhel.rs`, images.write)
- [x] Proxmox : états, média à repréparer après un changement de port (`proxmox.rs`)
- [x] Envoi depuis le navigateur avec progression (`media_upload.rs`, images.write)
- [x] Dossier d'import : parcourir et créer (`images.rs`, administrateur)
- [x] Édition WinPE du client Windows (`winpe.rs`) — abandonnée le 24 décembre 2026
- [x] Modèle sans média : avertissement et téléchargement (`images.rs`)
- [x] Voir, exporter et importer le JSON d'un modèle, sans secret (`presets.rs`, presets.write)
- [x] Git : synchroniser, résoudre un conflit, publier (`presets.rs`, presets.write)
- [x] Modèles des neuf familles, dont l'édition Windows (`presets/native.rs`)
- [x] Debian : versions 11 à 14, description, noms, groupes, root, clés, réseau (`presets/debian_fields.rs`)
- [x] Debian avancé : langue, clavier, horloge, miroir, paquets, dépôts, GRUB, fin (`presets/options.rs`)
- [x] Debian avancé : stockage, interfaces, blocs JSON, appareil de référence (`presets/options.rs`)
- [x] Playbook d'un modèle (`preset_ansible.rs`)
- [x] Liste : type de déploiement, pagination, suppression bloquée (`presets.rs`)

## Réglages et Ansible (tranches 7 et 8)

Administrateur sauf mention.

- [x] Serveur DHCP : passerelle, DNS, confirmation (`onboarding/dhcp_form.rs`)
- [x] Sous-réseau des annonces proxy, revue et suivi de l'application (`onboarding.rs`)
- [x] Plusieurs DNS de préremplissage (`settings.rs`, settings.write)
- [x] Appliquer la configuration, reconstruire GRUB, suivi (`settings.rs`)
- [x] Délai d'inactivité libre, de 1 à 480 minutes (`settings.rs`)
- [x] Certificat et clé, ACME complet, retour au certificat de l'instance (`certificates.rs`)
- [x] Port de la console : essai de deux minutes, confirmer, annuler (`console_port.rs`)
- [x] Mise à jour de TWT Deploy : revue, installation, recherche automatique, redémarrage requis, blocages
      (`updates.rs`)
- [x] Ansible : module, compte SSH, clés, playbooks, webhook, publication GitHub, approbation des sources
      (`ansible_settings.rs`)
- [x] Ansible : approbation des variables supplémentaires (`ansible_settings.rs`) ; bilan avec settings.read
- [x] Réinitialisation : progression, puis code d'installation (`settings.rs`)

## Comptes (tranche 9)

- [x] Les 18 droits, rangés en lots lisibles (`access.rs`)
- [x] Activer, désactiver, nouveau mot de passe (`access.rs`)
- [x] Identités liées : délier, lier par code (`access.rs`, `oidc.rs`)
- [x] Droits par groupe du fournisseur (`access.rs`, `groups.rs`)
- [x] Protection du dernier administrateur et du dernier compte de secours (`access.rs`)
- [x] Jetons de tous les comptes (`access.rs`)
- [x] Droits fins et date d'expiration précise d'un jeton (`access.rs`)
- [x] Journal d'accès avec la cible (`access.rs`)
- [x] Mon compte : identité, moyens de connexion, lier un fournisseur (`profile.rs`)
- [x] Mot de passe masqué quand le mode de connexion l'interdit (`profile.rs`)

## Abandons validés le 22 décembre 2026

| Candidate | Raison |
|---|---|
| Pastille « En ligne » de la fiche | c'est seulement l'état « installé » : aucun signal de l'appareil ne la fonde |
| Correction forcée vers un état « en cours » ou « configuré » | ne lance rien et affiche une opération qui n'existe pas ; restent Prêt, Installé, Échec, À inventorier |
| Changer l'action après un test déjà lancé (`disktest-post-action`) | aucun écran ne l'appelle |

## Abandons validés le 24 décembre 2026

« Aucun appelant » : cherché dans `server/src` seulement ; un favori ou un script extérieur reste possible.

| Candidate | Constat |
|---|---|
| Redirections `/machines`, `/admin/devices`, `/settings/https` | anciennes adresses |
| Alias `wake` et `wipe` d'une fiche | aucun appelant ; les écrans utilisent `reboot` et `wipe-disks` |
| `GET /admin/inventaire/{id}/status`, `/api/machines/{id}/task-progress`, `/api/init-job-status` | aucun appelant (garder le `POST` de correction d'état) |
| Adresses `/tasks/{kind}-{id}`, pages `/installations`, `/wipes/{id}`, `/disktests/{id}` | en double avec `/activity` et `/tasks/{id}` ; garder les fonctions |
| État `provisioned` | lu mais plus écrit : à fondre dans « installé » |
| Sélecteur d'édition WinPE héritée | ancien dossier `winpe/amd64` |
| « Modèle historique » et son blocage | données d'avant migration ; la nouvelle console les reprend encore, à retirer à la bascule |
| Case « Supprimer l'ancienne clé privée en base » | reste de migration |

À ne pas retirer malgré les apparences : `/api/init-retry-job` et la réponse JSON de l'installation groupée.

## Vérifications B1 de la console

| Parcours | Essai dans les navigateurs | Recette sur machine réelle |
|---|---|---|
| Navigation au clavier et droits | [Menu, focus et recherche](../../../console/e2e/coquille.e2e.ts), [compte en lecture seule et refus 403](../../../console/e2e/comptes.e2e.ts) | [Connexion et droits hérités d’un groupe Keycloak](#droits-hérités-dun-annuaire), révocation dans la même session. |
| Premier démarrage et DHCP | [Choix des trois modes et envoi du formulaire au clavier](../../../console/e2e/entree-reseau.e2e.ts), avec des prises simulées pour les trois choix | Sur un réseau de recette isolé, vérifier le bail, l’annonce d’amorçage et le démarrage du client pour chaque mode. En proxy, le DHCP du banc donne le bail et TWT Deploy annonce le démarrage. En externe, le DHCP du banc fournit aussi le serveur et le fichier de démarrage. En mode serveur, TWT Deploy fournit le bail et l’annonce sur une prise à adresse fixe. |
| Mise à jour APT avant de créer le compte | [Envoi de la version proposée, coupure, reprise et nouveau code](../../../console/e2e/entree-mise-a-jour.e2e.ts), avec réponses de mise à jour simulées | Debian 13.8 AMD64, Hyper-V Gen2. L’API de l’assistant a installé depuis le dépôt APT signé la version Test `0.1.0~beta75+git.498.93a03c157312` de `twt-deploy` et du paquet de transition `pxe-tools`, à partir de Stable `0.1.0~beta73`. Le service a repris et l’assistant a annoncé la version installée en redemandant le code. |
| Changement de port de la console | [Essai depuis Réglages, confirmation au clavier et fermeture de l’ancien port](../../../console/e2e/nouveau-port.e2e.ts), avec les deux écoutes HTTPS du vrai serveur | Depuis un autre poste, vérifier que le pare-feu bloque le port d’essai et que l’ancien répond après annulation. Autoriser ensuite le nouveau port, recommencer l’essai et confirmer depuis ce port. Vérifier la fermeture de l’ancien port et la persistance du nouveau après redémarrage du service. |

Sur un paquet natif de recette, définir `PXE_TOOLS_CONSOLE_APP=1` dans l’environnement de
`pxe-tools-pxe-http.service` et redémarrer ce service. Ouvrir `/init/code` avant la configuration, puis
`/app/#/reglages/acces` pour le port. Le [plan du premier démarrage](PLAN-PREMIER-DEMARRAGE.md) détaille les étapes.

### Droits hérités d’un annuaire

Le 31 décembre 2026, Chrome sur le Mac mini ARM64 a utilisé la console React
et le binaire du DEB `0.1.0~beta75+git.515.8b36bc24f661`, extraits dans un
conteneur Debian 13 ARM64. Le vrai Keycloak 26.8.3 de recette a authentifié un
compte inconnu de TWT Deploy, qui a reçu un code de liaison. Depuis React, le
compte de secours a lié l’identité et accordé au groupe le seul droit de
consulter l’inventaire. Le compte lié accède à l’inventaire (`200`). Les API
de création d’appareil et de consultation de la bibliothèque des systèmes
répondent `403`. Après retrait du droit dans React,
la même session reçoit `403` pour l’inventaire. La console affiche le refus et
retire « Appareils » du menu.
[DEB de la recette](https://github.com/TWTCloud/twt-deploy/actions/runs/53003181482/artifacts/18346700537) ·
[Test d’intégration de Keycloak](../../../tests/integration/test_oidc_keycloak.py)

## À rejouer avant la bascule

Les essais ARM64 se font sur le Mac mini, les essais AMD64 sur Hyper-V, sans émulation.

- Actions d'un appareil : redémarrage, arrêt, inventaire, récupération, réservation DHCP retirée.
- Disques : test en lecture, test en écriture sur plusieurs disques, réparation d'un disque noté D, effacement.
- Installations : Debian guidée, partitionnée à la main, carte par carte et groupée.
  Autres Linux, dont [Kickstart](../../plan-appareils-rpm.md), et Windows.
- Après un échec : explication, journaux, reprise.

## Non vérifié

La comparaison de toutes les captures avec la maquette et la relecture de chaque message de validation
restent à terminer. L'usage des routes abandonnées et la présence de données héritées sur une vraie
installation restent à vérifier.
