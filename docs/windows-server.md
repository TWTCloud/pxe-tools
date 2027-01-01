# Windows Server dans TWT Deploy

TWT Deploy installe Windows Server 2025 et 2022 sur un client UEFI x86-64
inventorié, sans écran, puis peut lancer un playbook Ansible sur le serveur
installé, par SSH.

## Sources d'ISO et licences

Dans **Images → Ajouter des images → Windows**, cochez les versions de
Windows Server, puis cliquez sur **Télécharger la sélection**. Choisissez
une langue pour les ISO sélectionnées. TWT Deploy télécharge l'ISO de l'Evaluation Center de
Microsoft (environ 8 Go pour 2025, 5 Go pour 2022). Microsoft ne publie pas
d'empreinte pour ces ISO : TWT Deploy calcule l'empreinte SHA-256 et l'affiche à
la fin de la tâche. Comparez-la, si vous le pouvez, avec celle d'une ISO
téléchargée par un autre chemin.

L'évaluation dure 180 jours et ne convient pas à la production. Elle doit être
activée en ligne dans les 10 jours, sinon Windows s'arrête régulièrement. Pour
la production, importez votre propre ISO (volume ou retail) depuis votre
ordinateur ou depuis le serveur, avec son empreinte SHA-256.

Chaque ISO propose quatre éditions : Standard et Datacenter, chacune en Server
Core ou avec l'Expérience de bureau. Créez un modèle Windows par édition voulue.

## Installation sans écran

Sur la fiche d'une machine, ouvrez **Windows**, choisissez le modèle, le disque à
effacer et **Configurer Windows automatiquement**. Le disque est reconnu par son
numéro de série ou, pour un disque virtuel Hyper-V, par son WWID. Un disque sans
l'un ni l'autre n'est proposé que s'il est le seul de la machine : WinPE refuse
alors de l'effacer s'il voit un autre disque (clé USB comprise), une autre taille
ou un identifiant. Renseignez :

- le nom du serveur (15 caractères au plus : lettres, chiffres et tirets) ;
- le mot de passe du compte Administrator, que la stratégie de Windows Server
  exige complexe : au moins 8 caractères, trois catégories parmi majuscules,
  minuscules, chiffres et ponctuation ASCII, sans le nom du compte ;
- la langue du média ;
- la clé de produit, facultative. Laissez-la vide pour une évaluation. Une ISO
  retail sans clé peut s'arrêter sur l'écran de clé.

Le mot de passe et la clé sont chiffrés dans la base et servis à WinPE par HTTPS
épinglé. Ils sont effacés dès que l'image est appliquée.

## Secure Boot

Avec le démarrage par défaut (iPXE), le micrologiciel doit accepter deux
autorités de Microsoft : celle des chargeurs tiers (« Microsoft UEFI CA »), qui
signe le shim d'iPXE et `wimboot`, et celle de Windows, qui signe
`bootmgfw.efi`.

### Sur Hyper-V

Chaque modèle Secure Boot d'une VM de génération 2 n'accepte qu'une des deux :
`MicrosoftWindows` refuse le shim, et `MicrosoftUEFICertificateAuthority` refuse
le chargeur de Windows. Installez donc avec Secure Boot désactivé, puis
activez-le :

1. VM éteinte, désactivez Secure Boot :

   ```powershell
   Set-VMFirmware -VMName "PXE-SRV-01" -EnableSecureBoot Off
   ```

2. Installez Windows par le réseau, jusqu'à la fin du provisionnement s'il y en
   a un.
3. Éteignez la VM, puis activez Secure Boot avec le modèle de Windows :

   ```powershell
   Set-VMFirmware -VMName "PXE-SRV-01" -EnableSecureBoot On -SecureBootTemplate MicrosoftWindows
   ```

4. Placez le disque en premier dans l'ordre de démarrage, puis démarrez Windows
   depuis ce disque.

Avec iPXE, toute réinstallation par le réseau demande de désactiver de nouveau
Secure Boot.

### Démarrer avec le chargeur de Microsoft (à l'essai)

TWT Deploy peut aussi démarrer Windows sans shim, iPXE ni `wimboot`, à la manière
de WDS : le micrologiciel ne charge que `bootmgfw.efi`, signé par l'autorité de
Windows. Ce démarrage vise les machines qui n'acceptent que cette autorité, comme
une VM Hyper-V avec le modèle `MicrosoftWindows`.

Le parcours a réussi le 27 décembre 2026 avec Windows Server 2025 sur Hyper-V et
Secure Boot actif, avec le DHCP de TWT Deploy et en proxy DHCP. Le
[tableau des essais](#ce-qui-est-vérifié) indique pourquoi l'ACK après
l'installation reste à observer et quel essai reste à faire sur matériel physique.

Le réglage vaut pour toutes les installations de Windows du serveur :

- paquet APT ou RPM : `sudo systemctl edit pxe-tools-worker.service`, ajoutez les
  lignes ci-dessous, puis `sudo systemctl restart pxe-tools-worker.service` ;

  ```ini
  [Service]
  Environment=PXE_WINDOWS_LOADER=microsoft
  ```

- Docker : `PXE_WINDOWS_LOADER=microsoft` dans `.env`, puis recréez le conteneur.

Pour revenir au démarrage par iPXE, retirez le réglage ou mettez `ipxe`.

Ensuite :

1. Inventoriez la machine avant d'activer Secure Boot avec `MicrosoftWindows` : la
   découverte démarre Linux, que ce modèle refuse.
2. Programmez l'installation de Windows comme d'habitude.
3. Attendez la ligne `[windows-pxe] Démarrage Microsoft prêt` dans le journal du
   worker. TWT Deploy prépare une copie de `boot.wim`, ce qui demande de l'espace
   libre dans le dossier TFTP : deux fois sa taille.
4. Activez Secure Boot, puis démarrez la machine sur le réseau.

`boot.wim` est envoyé par TFTP, plus lent que HTTP : comptez plusieurs minutes avant
WinPE. Il ne contient ni mot de passe ni clé privée. WinPE utilise la clé publique
incluse dans l’image pour vérifier le script de cette installation. Si la
vérification échoue, l’installation s’arrête et WinPE envoie l’erreur au serveur.

Une fois l'image appliquée, TWT Deploy ne propose plus de chargeur à cette machine,
même si elle démarre d'abord sur le réseau : le micrologiciel doit passer au disque.
Si l'ISO ne contient pas les fichiers attendus, rien n'est publié et le journal du
worker en donne la raison.

Avec un serveur DHCP externe et le proxy DHCP désactivé, indiquez vous-même le
fichier `windows-x64/bootmgfw.efi` pour cette machine, puis retirez-le après
l'installation.

### Ce qui est vérifié

| Parcours | État |
| --- | --- |
| Hyper-V, installation de Windows Server 2025 avec Secure Boot désactivé | essayé avec succès |
| Hyper-V, démarrage réseau avec `MicrosoftUEFICertificateAuthority` | échec constaté avant WinPE |
| Hyper-V, Secure Boot activé après l'installation avec `MicrosoftWindows` | essai réel à faire |
| Hyper-V, chargeur de Microsoft, Secure Boot actif de bout en bout avec `MicrosoftWindows` | essayé avec succès le 27 décembre 2026 : Windows Server 2025, avec le DHCP de TWT Deploy et en proxy DHCP. Après l'installation, le micrologiciel n'a envoyé aucun `DHCPREQUEST` : son ACK n'a pas pu être observé |
| Machine physique qui accepte les deux autorités, Secure Boot actif de bout en bout | essai réel à faire |

La cause de l'échec est déduite des signatures des fichiers et de la
[description des modèles par Microsoft](https://learn.microsoft.com/en-us/archive/blogs/dubaisec/secure-boot-on-virtual-machines).
Il reste à la confirmer en démarrant l'ISO de Windows seule, sans TWT Deploy, avec
`MicrosoftUEFICertificateAuthority` : elle doit être refusée.

## Provisionnement par Ansible

### Ce que fait TWT Deploy

Si le modèle porte un playbook, que le module Ansible est activé et qu'il connaît
la clé publique et le compte technique, WinPE dépose dans l'image un
`SetupComplete.cmd`. Windows l'exécute une seule fois, en SYSTEM, avant l'écran
de connexion. Le script :

1. crée le compte technique, membre des Administrateurs, avec un mot de passe
   aléatoire jamais utilisé ;
2. écrit la clé publique Ansible dans
   `C:\ProgramData\ssh\administrators_authorized_keys`, lisible par SYSTEM et
   les Administrateurs seulement ;
3. installe le serveur OpenSSH s'il manque, puis fait de PowerShell son shell ;
4. désactive les autres règles de pare-feu entrantes du port 22 et n'ouvre ce
   port qu'à l'adresse du serveur TWT Deploy ;
5. démarre `sshd`, puis envoie à TWT Deploy sa clé d'hôte Ed25519 par HTTPS
   épinglé.

Le worker enregistre cette clé dans le `known_hosts` du compte Ansible, pour le
nom du serveur et son adresse, puis lance le playbook. La vérification stricte
des clés d'hôte reste active. Si une étape échoue, l'installation passe en
échec avec cette étape dans son journal, et le playbook n'est pas lancé. Un
réessai Ansible est alors refusé : réinstallez la machine.

Tant que le provisionnement est en cours, l'affectation Windows ne peut pas
être remplacée, et une cible qui démarre d'abord sur le réseau est renvoyée
vers son disque : un playbook peut redémarrer Windows.

Sans playbook sur le modèle, ou avec **Installer sans Ansible**, aucun compte
n'est créé et SSH reste fermé.

### Prérequis

- Le module Ansible activé, avec la clé publique et le compte technique. Pour
  Windows, ce nom de compte doit faire 20 caractères au plus.
- `ansible-core` 2.18 ou plus récent et la collection `ansible.windows` dans le
  dépôt de playbooks, par exemple dans `collections/requirements.yml`.
- Un inventaire dont l'hôte porte exactement le nom du serveur saisi dans la
  console (le worker lance `--limit <nom>`, sensible à la casse).
  `ansible_host` doit être l'adresse IP du serveur ou son nom court :
  `known_hosts` ne connaît pas un nom de domaine complet.
- `ansible_shell_type: powershell` pour cet hôte (variable d'hôte ou de groupe).
  TWT Deploy ne la passe pas en `-e` : elle s'appliquerait aussi aux tâches
  exécutées sur `localhost`.
- Pour Windows Server 2022, un accès à Windows Update (ou à un WSUS qui sert les
  fonctionnalités à la demande) : OpenSSH Server n'y est pas installé
  d'origine. Sans cet accès, l'installation échoue à l'étape « installation ou
  démarrage du service OpenSSH ». Windows Server 2025 l'inclut déjà.

### Exemple d'inventaire et de playbook

```ini
[windows]
PXE-SRV-01 ansible_host=192.0.2.50

[windows:vars]
ansible_shell_type=powershell
```

```yaml
- hosts: PXE-SRV-01
  gather_facts: false
  tasks:
    - ansible.windows.win_feature:
        name: Web-Server
```

TWT Deploy n'accepte comme succès qu'un playbook qui a réellement agi sur la
machine : une tâche limitée à `win_ping` ou à la collecte des faits ne suffit
pas.

## Essai réel

Sur un hôte Hyper-V relié au réseau PXE :

1. Créez une VM de génération 2, avec 4 Go de mémoire, un disque de 64 Go au
   moins et Secure Boot désactivé (voir [Secure Boot](#secure-boot)).
   Inventoriez-la par un démarrage PXE.
2. Importez Windows Server 2025 (fr-FR) depuis l'Evaluation Center, puis créez
   un modèle « Datacenter Server Core » avec un playbook qui installe une
   fonctionnalité.
3. Programmez l'installation automatique avec un nom de serveur et un mot de
   passe Administrator, puis redémarrez la VM sur le réseau.
4. Attendu : aucun écran jusqu'à l'écran de connexion, Administrator
   utilisable, puis l'installation passe « provisionnée » dans la console avec
   le journal du playbook. Depuis une autre machine du réseau, le port 22 du
   serveur reste fermé.
5. Éteignez la VM, activez Secure Boot avec le modèle « Microsoft Windows », puis
   démarrez depuis le disque. Attendu : Windows démarre.
6. Recommencez avec 2022 Standard (Expérience de bureau). Puis, sur une VM sans
   accès à Internet, vérifiez que l'échec remonte avec l'étape OpenSSH.
