# Windows Server : installation PXE et provisionnement automatique

Statut : proposition du 18/12/2026, à valider par William avant toute implémentation.

## Intention

Installer une machine sous Windows Server depuis la console, sans intervention :
importer une ISO, programmer l'installation automatique d'une cible, puis la voir
provisionnée par Ansible, comme une cible Linux.

## Ce qui existe

- **Import d'ISO** (`server/src/web/images.rs`, `docker/worker/scripts/windows-netboot.py`).
  Le worker lit les éditions de `install.wim` avec `wimlib-imagex` (index,
  `EDITIONID`, `DISPLAYNAME`), extrait `boot.wim` et publie `media.json`.
  Une ISO Windows Server s'importe déjà par fichier local ou fichier serveur.
  Le lien « Microsoft » n'accepte que `software*.download.prss.microsoft.com/dbazure/<fichier>.iso`
  (`media.rs::allowed_url`, `windows-netboot.py::microsoft_iso_path`) et exige une empreinte SHA-256.
- **Installation** (`server/src/web/winpe.rs`, `winpe/stock.rs`, `tools/windows-pxe/start.cmd`).
  wimboot démarre le WinPE de l'ISO. `start.cmd` vérifie le disque par numéro de série
  (64 Go minimum), partitionne en GPT, applique l'index choisi avec `dism /Apply-Image`,
  dépose `Unattend.xml` dans `Panther`, lance `bcdboot`, signale `installed`, redémarre.
  Le démarrage suivant passe par `sanboot` sur l'ESP.
- **Mode automatique** (PR #333, `winpe/answer.rs`). Il crée un compte local administrateur,
  nomme le poste, fixe la langue. Le fichier de réponse est servi en HTTPS épinglé, le mot de
  passe est scellé puis oublié après `installed`.
- **Premier démarrage**. `pxe-winpe.exe first-boot`, lancé en `specialize`, appelle
  `/pxe/windows/start/<clé>/first-boot`. Le serveur ne fait que journaliser.
- **Ansible** (Linux seulement). `install::end` passe `installations.ansible_status` à `pending`,
  le signal `os_first_boot` débloque `worker/ansible.rs::pending_installation` (ou 600 s),
  puis `app/worker.py::run_playbook` lance `ansible-playbook <rôle> --limit <hostname>
  -u <ansible_target_user> --private-key ~/.ssh/ansible_automation`. L'inventaire vient du
  dépôt Git de l'opérateur ; `ANSIBLE_HOST_KEY_CHECKING=True` est imposé. Les modèles
  `netboot` (dont Windows) ne peuvent pas porter de rôle Ansible.
- **Limites** : une seule cible Windows à la fois (`winpe_model_target`), UEFI amd64,
  disque identifié par numéro de série. `test_server_windows_editions.py` n'est lancé par
  aucun workflow.

## Versions visées

| Version | Support principal | Support étendu | Visée |
|---|---|---|---|
| Windows Server 2025 (LTSC) | 13/11/2029 | 14/11/2034 | oui |
| Windows Server 2022 (LTSC) | terminé le 13/10/2026 | 14/10/2031 | oui |
| Windows Server 2019 | terminé | 09/01/2029 | non |

Sources : pages *lifecycle* de Microsoft Learn. Le canal annuel (Datacenter Core,
Software Assurance) n'a plus de version supportée ; vNext reste en préversion Insider.

Les quatre images de chaque ISO sont prises en charge : Standard et Datacenter, chacune
en Server Core ou en Expérience de bureau (`INSTALLATIONTYPE` = `Server Core` ou `Server`).

## Objectifs, non-objectifs, anti-objectifs

- **Objectifs** : ISO d'évaluation téléchargée par le serveur ; ISO fournie par
  l'utilisateur ; installation sans aucun écran ; provisionnement Ansible déclenché seul.
- **Non-objectifs** : Windows Server 2019 ; plusieurs installations Windows simultanées ;
  amorçage BIOS ; pilotes tiers (RAID, cartes réseau absentes du média) ; jonction de
  domaine (laissée au playbook) ; provisionnement des postes Windows 10/11 ; modèles de
  VM Proxmox clonés.
- **Anti-objectifs** : redistribuer une ISO ou une clé ; embarquer une clé produit ;
  installer un agent tiers sur la machine ; affaiblir la vérification des clés d'hôte SSH ;
  conserver le mot de passe Administrator après l'application de l'image.

## Sources des ISO et licences

1. **Evaluation Center** (essai, banc, maquette). Licence d'évaluation de 180 jours,
   hors production. La machine doit s'activer en ligne dans les 10 jours, sinon elle
   s'arrête automatiquement. Conversion ultérieure possible avec `DISM /Set-Edition` et une
   clé retail (une évaluation Datacenter ne devient que Datacenter).
   - Au 18/12/2026, les pages Evaluation Center listent les liens ISO sans formulaire
     d'inscription : un lien par version et par langue (8 langues pour 2025 et 2022).
   - Les liens sont des `go.microsoft.com/fwlink/?linkid=…` (2025) ou `/fwlink/p/?LinkID=…`
     (2022), qui redirigent (via `aka.ms` pour 2025) vers
     `software-static.download.prss.microsoft.com/dbazure/<id>/<fichier>.iso` ou
     `…/sg/download/<id>/<fichier>.iso`. Les chemins changent à chaque mise à jour :
     il faut suivre la redirection, pas coder l'URL.
   - **Microsoft ne publie aucune empreinte SHA-256** pour ces ISO.
2. **ISO fournie par l'utilisateur** (production) : licence en volume, abonnement
   Visual Studio, OEM. Import existant par fichier local ou fichier serveur, avec empreinte.
   Le média en volume porte déjà sa clé KMS générique ; un média retail demande une clé.

TWT Deploy ne stocke aucune ISO ailleurs que chez l'utilisateur, n'embarque aucune clé et
renvoie vers la page Microsoft des clés KMS génériques. La licence (cœurs, CAL) reste
à la charge de l'utilisateur ; l'aide de l'import le rappelle en une phrase.

## Approches de provisionnement

| | A. Ansible par SSH (proposée) | B. Ansible par WinRM | C. Cloudbase-Init |
|---|---|---|---|
| Principe | même chaîne que Linux : clé `ansible_automation`, compte `ansible_target_user` | même déclenchement, transport WinRM | agent installé au premier démarrage, lit des métadonnées et un user-data |
| Côté Windows | OpenSSH : préinstallé sur 2025, capacité à ajouter sur 2022 | actif par défaut sur 2022 et 2025 | MSI tiers (Apache-2.0, 1.1.9 du 12/10/2026) |
| Secret à gérer | aucun nouveau : clé publique déjà en réglage | mot de passe d'un compte, à stocker et transmettre à Ansible | mot de passe ou clé dans les métadonnées |
| Confiance | clé d'hôte SSH épinglée | certificat auto-signé, pas d'épinglage dans pywinrm | selon la source de métadonnées |
| Dépendances worker | aucune (Ansible ≥ 2.18 pour le support officiel) | pywinrm ou pypsrp dans le runtime hors ligne | aucune côté worker ; MSI à télécharger et épingler |
| Réutilise les playbooks | oui | oui | non (user-data PowerShell ou `#cloud-config`) |
| Limite | 2022 doit joindre Windows Update (ou WSUS) au premier démarrage | NTLM, certificats | source de métadonnées HTTP non documentée hors cloud |

**Choix proposé : A.** Elle reprend le déclenchement, la clé et le compte Linux, sans
secret ni dépendance nouvelle. Ansible supporte officiellement SSH vers Windows depuis
2.18, avec l'OpenSSH livré par Windows (Server 2022 et suivants).

B ajoute un mot de passe stocké et un transport sans épinglage. C convient aux modèles de
VM clonés (méthode de l'article IT-Connect du 14/12/2026 : Sysprep, Cloudbase-Init en
ConfigDrive, onglet Cloud-Init de Proxmox), pas à une installation PXE où TWT Deploy écrit
déjà lui-même le fichier de réponse. Ce cas Proxmox reste une piste séparée.

## Conception

### 1. Import (PR 1)

- Lien « Microsoft » : accepter en plus `https://go.microsoft.com/fwlink/?linkid=<chiffres>`
  et `/fwlink/p/?LinkID=<chiffres>` (paramètres `clcid`, `culture`, `country` tolérés),
  suivre les redirections vers `aka.ms` puis `software-static.download.prss.microsoft.com`,
  et accepter les chemins `/dbazure/<id>/<fichier>.iso` et `/sg/download/<id>/<fichier>.iso`.
  Validation par couple hôte et chemin, à chaque saut, côté Rust et côté worker.
- Empreinte (**décision 1**) : pour un lien Evaluation Center seulement, le champ SHA-256
  devient facultatif. La source est authentifiée par HTTPS chez Microsoft ; le worker
  calcule l'empreinte et la console l'affiche comme « calculée, non publiée par Microsoft ».
  Les autres sources gardent l'empreinte obligatoire.
- Éditions : `windows-netboot.py` lit `INSTALLATIONTYPE` et suffixe « · Server Core » au
  libellé des images Core (le libellé Desktop porte déjà « (Desktop Experience) »).
  Une édition est « Server » quand son `EDITIONID` commence par `Server`.
- Catalogue (demande de William, 18/12/2026) : ces liens étant publics et stables, la
  console les embarque. Une source « Windows Server (évaluation) » propose la version et
  la langue, sans lien à copier, et rappelle « 180 jours, hors production, activation en
  ligne sous 10 jours ; pour la production, importez votre propre ISO ». Un lien
  Evaluation Center collé reste accepté, en secours si Microsoft change un lien.
- Le corps final du téléchargement doit venir d'un hôte de fichiers Microsoft : les
  redirecteurs (`go.microsoft.com`, `aka.ms`) ne peuvent pas servir l'ISO eux-mêmes.

### 2. Installation sans intervention (PR 2)

- Le formulaire `/admin/inventaire/<id>/install/windows` reconnaît un modèle Server et
  propose son mode automatique : nom du poste, mot de passe du compte Administrator,
  langue, clé produit facultative (format `XXXXX-XXXXX-XXXXX-XXXXX-XXXXX`, vide pour une
  évaluation ou un média en volume). Disque et confirmation d'effacement : inchangés.
- Le fichier de réponse Server (nouvelle variante de `Unattended`) :
  - `specialize` : `ComputerName`, `ProductKey` seulement si fournie ;
  - `oobeSystem` : `International-Core`, `UserAccounts/AdministratorPassword`, `OOBE`
    avec `HideEULAPage`, `HideLocalAccountScreen`, `HideOEMRegistrationScreen`,
    `HideOnlineAccountScreens`, `HideWirelessSetupInOOBE`, `ProtectYourPC=3` ;
  - pas de `LocalAccount`, pas de `SkipMachineOOBE` (déprécié).
- Mot de passe et clé scellés comme aujourd'hui, oubliés au signal `installed`.
- Le choix Core ou Expérience de bureau reste celui de l'image du modèle (index lu dans
  l'ISO, jamais codé en dur).
- Le mode interactif et le mode compte local des postes Windows 10/11 ne changent pas.

### 3. Provisionnement (PR 3)

- Un modèle Windows Server peut porter un rôle Ansible et ses variables, comme un modèle
  Linux (champ aujourd'hui refusé aux modèles `netboot`), ainsi que la surcharge par
  installation.
- Si le modèle a un rôle et qu'Ansible est configuré (clé publique, compte cible), WinPE
  récupère par le canal HTTPS épinglé un script de premier démarrage et le dépose dans
  `W:\Windows\Setup\Scripts\` (`SetupComplete.cmd` et son PowerShell). Exécuté en SYSTEM
  avant l'écran de connexion, il :
  1. crée le compte `ansible_target_user`, membre des Administrateurs, avec un mot de
     passe aléatoire jeté ;
  2. écrit la clé publique dans `C:\ProgramData\ssh\administrators_authorized_keys`
     avec les ACL attendues par OpenSSH ;
  3. active `sshd` (2025 : déjà installé ; 2022 : `Add-WindowsCapability -Online`) et
     fixe PowerShell comme shell par défaut ;
  4. limite la règle de pare-feu du port 22 à l'adresse du serveur TWT Deploy ;
  5. envoie le signal de premier démarrage, avec la clé d'hôte SSH publique, par le
     canal HTTPS épinglé ; en cas d'échec d'une étape, il envoie l'étape en échec.
- Le signal `first-boot` n'est plus lancé en `specialize` pour ce mode : il signifie
  « prête pour Ansible ».
- Côté serveur : `installed` crée la ligne `installations` (`ansible_status='pending'`)
  et fixe `machines.hostname` au nom du poste ; `first-boot` pose le jalon `os_first_boot`
  et ajoute la clé d'hôte au `known_hosts` du compte Ansible (la vérification stricte reste
  active). Un échec remonté marque l'installation en échec avec l'étape.
- Le worker attend `os_first_boot` plus longtemps pour Windows (OOBE et capacité OpenSSH),
  puis lance le même `ansible-playbook` avec `-e ansible_shell_type=powershell`.
  Les collections (`ansible.windows`…) viennent du dépôt de playbooks de l'opérateur.
- Sans rôle Ansible, rien n'est ouvert : installation sans intervention seule.

### 4. Documentation (avec la PR 3)

Une page `docs/windows-server.md` : sources d'ISO et licences, prérequis réseau
(Windows Update pour 2022, activation de l'évaluation), Ansible ≥ 2.18 et collection
`ansible.windows`, procédure d'essai réel.

## Vérifications

**En CI (cargo test, CI applicative)**
- Rust : validation des liens Evaluation Center (acceptés, refusés, redirection hors
  liste) ; rendu du fichier de réponse Server (XML bien formé, échappement, clé absente
  si vide, aucun `LocalAccount`) ; mot de passe et clé oubliés après `installed` ;
  formulaire (clé mal formée, champs en trop) ; script de premier démarrage (clé publique,
  compte, adresse du serveur) ; création de l'installation et du jalon depuis les signaux.
- Python : éditions Server avec suffixe Core (`test_windows_netboot.py`), chemins Microsoft
  par saut, commande Ansible Windows (`test_approved_ansible_provision.py`, faux
  `ansible-playbook`).
- `test_server_windows_editions.py` étendu à un média Server fictif ; lancé en local, il
  n'est branché sur aucun workflow aujourd'hui.

**Essai réel sur le réseau de William** (décrit dans chaque PR)
- Import par lien Evaluation Center de 2025 (fr-FR) et 2022 (en-US) : quatre éditions,
  libellés Core, empreinte affichée.
- Installation automatique de 2025 Datacenter Core et 2022 Standard Desktop sur une cible
  UEFI (Secure Boot actif) : aucun écran, écran de connexion, Administrator utilisable.
- Provisionnement : SSH ouvert au seul serveur TWT Deploy, playbook exécuté, cible
  « provisionnée » dans la console. Sur 2022, essai sans Internet pour voir l'échec
  remonté.
- Si une ISO en volume est disponible : installation avec et sans clé.

## Non vérifié à ce stade

Passage d'une évaluation en OOBE sans clé ; écran de clé d'un média retail sans clé ;
écran de données de diagnostic de 2025 Desktop ; listener WinRM HTTPS par défaut (sans
objet pour l'approche A) ; durée réelle de `Add-WindowsCapability` sur 2022.

## Laissé au builder

Noms des routes et des fichiers, découpage du code, format exact du signal enrichi,
durée d'attente du premier démarrage Windows, messages d'erreur.
