# Parité : ce que la console actuelle fait et que la maquette ne dessine pas

Inventaire du 22 décembre 2026, établi en lisant `server/src/web/` et la maquette ; rien n'a été exécuté. La
bascule ([`PLAN.md`](PLAN.md), B2) attend que chaque ligne soit reprise, ou abandonnée avec accord.

Une ligne est cochée quand elle est **dessinée (M2), codée et rejouée**. Entre parenthèses : fichier de
l'ancienne console sous `server/src/web/`, puis droit requis. « Partiel » : la maquette en montre une version
incomplète. Le titre de chaque partie donne sa tranche du plan.

## Connexion et premier démarrage

Hors périmètre le 22 décembre 2026, dessinés et validés le 26 : connexion locale, annuaire (OIDC) et
compte de secours, échec OIDC et « accès à demander », expiration de session, limite d'essais, premier démarrage (code,
mise à jour, administrateur, réseau et options, réinitialisation en cours), confirmation d'un nouveau port. Chaque
fonction a sa ligne dans [`NOTES.md`](reference/src/maquette/NOTES.md). Jusqu'à leur réalisation, la nouvelle console
renvoie proprement aux pages du serveur (401, déconnexion).

## Commun à toute la console (S1, S3)

- [ ] Sonde de santé `GET /api/health` (`web.rs`, sans compte) : servie par le serveur, commune aux deux consoles ;
      rien à porter
- [ ] Déconnexion réelle ; masquée pour un compte externe (`sessions.rs`, `web.rs`)
- [ ] Maintien de session à l'activité et expiration annoncée (`ui/console-request.js`, `/admin/session`)
- [ ] États communs : accès refusé, appareil introuvable, serveur occupé, authentification indisponible
      (`admin.rs`)
- [ ] Menus, recherche et boutons selon les droits (`admin.rs`, `ui.rs`)
- [ ] Notifications : non lues, alertes du navigateur, messages à l'arrivée (`notifications.rs`,
      `ui/navigation.js`)

## Appareils (tranches 1 et 2)

- [ ] Filtre « Échecs » et filtre par état précis (`fleet.rs`, devices.read)
- [ ] Actualisation automatique ; dernière opération et son lien sur la ligne (`fleet.rs`, devices.read)
- [ ] Présence : en ligne, hors ligne depuis une heure, mode récupération (`device_settings.rs`, devices.read)
- [ ] Compte rendu d'une suppression par lot : en cours, déjà absents, 100 au plus (`devices/removal.rs`,
      devices.delete)
- [ ] Demande en attente avec compte à rebours, envoi et absence de confirmation
      (`devices/command_status.rs`, devices.power) — partiel
- [ ] Sessions de démarrage réseau : menu servi, entrée lancée (`devices/inventory.rs`, devices.read)
- [ ] Journal des événements de l'appareil (`devices/inventory.rs`, devices.read)
- [ ] Matériel détaillé : BIOS, noyau, processeur, barrettes, adresses, pilotes, sorties vidéo, USB
      (`devices/inventory.rs`, devices.read) — partiel
- [ ] Disques détaillés : transport, série et WWID, erreurs, systèmes de fichiers, eMMC et SD
      (`devices/inventory.rs`, devices.read) — partiel
- [ ] Historique des tests par disque, note A à D, conseil d'emploi (`devices/disk_history.rs`, devices.read)
- [ ] Tests de disque : quatre en lecture et trois qui écrivent, plusieurs disques, en parallèle ou non, action
      après, annulation (`devices/diagnostics.rs`, disks.diagnose, disks.wipe) — partiel
- [ ] Réparer un disque noté D : écriture de toute la surface choisie d'avance, confirmation saisie
      (`devices/diagnostics.rs`, disks.wipe) — codé, à rejouer
- [ ] Effacement de plusieurs disques, mode par disque, arrêter ou redémarrer après (`devices/wipe.rs`,
      disks.wipe) — partiel
- [ ] Réservation DHCP : voir et retirer (`devices.rs`, deployments.write)
- [ ] Démarrage local à trois états ; correction vers chacun des états utiles (`device_settings.rs`,
      devices.write) — partiel
- [ ] Sur la fiche, accès de la configuration prévue (compte, root, clés publiques) et systèmes repérés à
      l'inventaire sous le démarrage local (`devices/inventory.rs`, `device_settings.rs`, devices.read) — codé,
      à rejouer
- [ ] Ansible sur un appareil : synchroniser, redéployer, réessayer, automatique (`device_ansible.rs`,
      ansible.run)

## Installation (tranche 3)

- [ ] Debian : version, architecture (amd64, arm64), autre image que celle du modèle (`devices.rs`) — partiel
- [ ] Réseau : préfixe, DNS, réservation DHCP (`devices.rs`) — partiel
- [ ] Réseau par installation, carte par carte : carte principale, adresse fixe, VLAN, agrégats, avertissements
      à la revue (`devices/network.rs`) — codé dans « Partitionner à la main », à rejouer
- [ ] Surcharge Ansible pour une installation (`preset_ansible.rs`)
- [ ] Domaine, compte et réglages Debian propres à une installation (`devices/overrides.rs`) — codé, à rejouer
- [ ] Dernière configuration de l'appareil proposée à la réinstallation (`devices/saved.rs`) — codé en guidé, à
      rejouer
- [ ] Installer après le diagnostic en cours (`devices.rs`)
- [ ] Configurateur avancé puis revue : partitions, RAID, LVM, VLAN, agrégation, pré-effacement, sources
      approuvées (`devices/advanced.rs`) — partiel : VLAN et agrégats par la ligne « carte par carte »
- [ ] Partitionnement à la main à l’installation, avec ou sans modèle, et pré-effacement disque par disque
      (`devices/manual.rs`) — codé, à rejouer
- [ ] Enregistrer la configuration d’une installation comme modèle, depuis la fiche (`devices/model.rs`,
      presets.write) — codé, à rejouer
- [ ] Disques d’une recette choisis à chaque installation, effacement et série exigée compris
      (`devices/recipe.rs`) — codé dans « Partitionner à la main », à rejouer
- [ ] Capacités, espace libre et capacité RAID pendant la composition d’une recette, exemples posés sur les
      disques connus (`ui/debian-configurator.js`) — codé, à rejouer
- [ ] Autres Linux : modèle facultatif, architecture, mot de passe confirmé (`devices/linux.rs`) — partiel
- [ ] Windows : édition, langue, clé de produit, règles Server, playbook (`devices/windows.rs`) — partiel
- [ ] Affectation Windows : suivi, retrait, unicité, expiration (`devices/windows.rs`)
- [ ] Groupée : revue par appareil, pré-effacement, réseau, résultats (`devices/bulk.rs`) — partiel

Droit pour toute la partie : deployments.write.

## Suivi, activité et tâches du serveur (tranche 4)

- [ ] Tâches du serveur : liste filtrée, détail, journal, relance (`jobs.rs`, jobs.read, logs.read,
      administrateur) — nouvel écran sous « Activité »
- [ ] Résultat de l'application réseau et retour aux réglages (`jobs.rs`, administrateur)
- [ ] Activité : auteur, dernier message, tous les statuts, filtre par appareil, pagination (`activity.rs`,
      activity.read) — partiel
- [ ] Suivi d'un effacement : avancement par disque, à extraire du journal en texte ; le moteur n'a ni blocs
      défectueux ni fin estimée, réservés aux tests (`activity.rs`)
- [ ] Suivi d'un test de disque (`activity.rs`)
- [ ] Journaux : installation et post-installation à télécharger, effacement et test à l'écran (`activity.rs`,
      logs.read) — partiel
- [ ] Annuler ou clôturer un effacement ou un test (`activity.rs`, deployments.write, activity.close) — partiel
- [ ] Reprogrammer après un échec d'effacement ou de test (`activity/steps.rs`)
- [ ] Étapes « supposée », « non signalée », « non atteinte » (`activity/steps.rs`) — partiel
- [ ] Accueil : réseaux écoutés, fichiers de démarrage, tâche en attente depuis 5 min, prochaine étape
      (`overview.rs`, settings.read) — partiel

## Systèmes, catalogue et modèles (tranches 5 et 6)

- [ ] Dernière image de récupération par architecture : ni désactivable ni supprimable (`images.rs`)
- [ ] Usages : modèles en plus des appareils (`images.rs`) — partiel
- [ ] Relancer un téléchargement ; états « en attente » et « fichiers manquants » ; transferts (`images.rs`)
- [ ] Téléchargement sans progression depuis cinq minutes : le dire et le relancer (`images.rs`,
      images.write pour relancer) — codé, à rejouer
- [ ] Préparation du système de service (`images.rs`) — partiel
- [ ] Sélection multiple au catalogue (`images.rs`, images.write)
- [ ] arm64, canaux, versions archivées (`images.rs`) — partiel
- [ ] Windows : lien Microsoft, Server d'évaluation et langues (`images/windows_catalog.rs`, images.write)
- [ ] Import WIM, ESD, WinPE ; empreinte ; préparations récentes (`images.rs`, images.write)
- [ ] Red Hat : plusieurs DVD, import par lien (`images/rhel.rs`, images.write) — partiel
- [ ] Proxmox : états, média à repréparer après un changement de port (`proxmox.rs`)
- [ ] Envoi depuis le navigateur avec progression (`media_upload.rs`, images.write) — partiel
- [ ] Dossier d'import : parcourir et créer (`images.rs`, administrateur) — partiel
- [ ] Édition WinPE du client Windows (`winpe.rs`) — abandonnée le 24 décembre 2026
- [ ] Modèle sans média : avertissement et téléchargement (`images.rs`)
- [ ] Voir, exporter et importer le JSON d'un modèle, sans secret (`presets.rs`, presets.write) — partiel
- [ ] Git : synchroniser, résoudre un conflit, publier (`presets.rs`, presets.write)
- [ ] Modèles des neuf familles, dont l'édition Windows (`presets/native.rs`) — partiel
- [ ] Debian : versions 11 à 14, description, noms, groupes, root, clés, réseau (`presets/debian_fields.rs`)
      — partiel
- [ ] Debian avancé : langue, clavier, horloge, miroir, paquets, dépôts, GRUB, fin (`presets/options.rs`)
- [ ] Debian avancé : stockage, interfaces, blocs JSON, appareil de référence (`presets/options.rs`)
- [ ] Playbook d'un modèle (`preset_ansible.rs`)
- [ ] Liste : type de déploiement, pagination, suppression bloquée (`presets.rs`) — partiel

## Réglages et Ansible (tranches 7 et 8)

Administrateur sauf mention.

- [ ] Serveur DHCP : passerelle, DNS, confirmation (`onboarding/dhcp_form.rs`) — partiel
- [ ] Sous-réseau des annonces proxy, revue et suivi de l'application (`onboarding.rs`) — partiel
- [ ] Plusieurs DNS de préremplissage (`settings.rs`, settings.write) — partiel
- [ ] Appliquer la configuration, reconstruire GRUB, suivi (`settings.rs`)
- [ ] Délai d'inactivité libre, de 1 à 480 minutes (`settings.rs`) — partiel
- [ ] Certificat et clé, ACME complet, retour au certificat de l'instance (`certificates.rs`) — partiel
- [ ] Port de la console : essai de deux minutes, confirmer, annuler (`console_port.rs`) — partiel
- [ ] Mise à jour de PXE Tools : revue, installation, recherche automatique, redémarrage requis, blocages
      (`updates.rs`) — partiel
- [ ] Ansible : module, compte SSH, clés, playbooks, webhook, publication GitHub, approbation des sources
      (`ansible_settings.rs`) — partiel
- [ ] Réinitialisation : progression, puis code d'installation (`settings.rs`) — partiel

## Comptes (tranche 9)

- [ ] Les 18 droits, rangés en lots lisibles (`access.rs`) — partiel, **lots à concevoir en M2**
- [ ] Activer, désactiver, nouveau mot de passe (`access.rs`)
- [ ] Identités liées : délier, lier par code (`access.rs`, `oidc.rs`)
- [ ] Droits par groupe du fournisseur (`access.rs`, `groups.rs`)
- [ ] Protection du dernier administrateur et du dernier compte de secours (`access.rs`) — partiel
- [ ] Jetons de tous les comptes (`access.rs`)
- [ ] Droits fins et date d'expiration précise d'un jeton (`access.rs`) — partiel
- [ ] Journal d'accès avec la cible (`access.rs`) — partiel
- [ ] Mon compte : identité, moyens de connexion, lier un fournisseur (`profile.rs`)
- [ ] Mot de passe masqué quand le mode de connexion l'interdit (`profile.rs`)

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

## Non vérifié

Les droits sont déduits du code, pas essayés. Les messages de validation n'ont pas été comparés un à un.
L'usage des routes abandonnées et la présence de données héritées sur une vraie installation sont
inconnus.
