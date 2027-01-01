# Plan : images retirables, Alpine exigée pour PXE, usage sans PXE

Date : 26 décembre 2026. Le serveur couvre les lots 1 à 4. Dans **Systèmes → Système de service**, la
console permet de préparer Alpine à l’avance, de suivre le téléchargement, de le relancer après un
échec et de demander le retrait quand le serveur PXE est désactivé.

## Règles décidées

1. Toute image peut être retirée depuis la console, y compris Proxmox VE, Windows et Red Hat.
2. L'image Alpine de découverte est la seule exception : elle ne se retire que si le serveur PXE est désactivé.
3. Activer le serveur PXE exige qu'Alpine soit téléchargée et vérifiée. Tant qu'elle ne l'est pas, le serveur
   ne répond à aucune machine. Cela vaut pour l'assistant de premier démarrage comme pour les réglages.
4. TWT Deploy peut servir sans PXE : seulement pour appliquer des playbooks à des machines déjà installées,
   y compris des serveurs distants (plan `docs/plan-provisionnement-sans-pxe.md`, PR 453, voie A retenue).

Pourquoi la règle 3 : un serveur PXE sans image de découverte laisse une machine inconnue sans rien à démarrer.

## Ce que le code faisait avant les lots 1 à 4 (lecture de `main` au commit `09b770f`, rien n'a été exécuté)

- Alpine est téléchargée par le worker, avec contrôle de l'empreinte SHA-256 et de la signature
  (`docker/worker/scripts/prepare-alpine-service.py`). Ensuite, seule la présence des fichiers est contrôlée
  (`server/src/alpine.rs`, `all_ready()`).
- L'assistant attend Alpine avant d'activer le réseau PXE (`server/src/web/onboarding.rs`).
- Les réglages activent PXE sans ce contrôle (`server/src/web/settings.rs`), et enregistrer depuis les réglages
  efface le plan en attente : on peut donc activer PXE après un échec de téléchargement.
- Sans Alpine, une machine inconnue reçoit un menu de repli Debian, qui échoue si aucune image Debian n'est
  présente.
- Les images Debian, Ubuntu, CentOS Stream, Fedora, AlmaLinux et Rocky se retirent déjà, avec leurs refus
  (transfert en cours, opération active, modèle qui en dépend).
- Proxmox VE, Windows, Red Hat et Alpine n'ont aucun retrait.
- En console seule, la carte Alpine est masquée : aucun bouton ne permet de la télécharger à l'avance.

## Lots

| Lot | Contenu | Dépend de |
|---|---|---|
| 1. Alpine exigée | Même contrôle dans les réglages, dans « Appliquer la configuration » et dans la tâche réseau que dans l'assistant. Refus clair, avec le bouton de téléchargement. | `main` |
| 2. Alpine vérifiée | À l'activation, recalculer l'empreinte des fichiers d'Alpine au lieu de tester leur seule présence. | 1 |
| 3. Télécharger Alpine à l'avance | Carte Alpine visible en console seule, avec téléchargement, progression et relance après un échec. | 1 |
| 4. Retirer Alpine | Retrait permis seulement si PXE est désactivé, sans activation en attente ni application en cours. Confirmation par saisie du nom. | 3 |
| 5. Retirer Proxmox VE, Windows et Red Hat | Tâche de retrait pour ces médias, avec les mêmes refus que les autres images (modèle qui en dépend, opération active). | `main` |
| 6. Écrans | Boutons « Retirer » et messages dans la console React. | 4, 5 et pile de la console |
| 7. Sans PXE | Dire dans l'assistant et les réglages que l'outil peut servir au seul provisionnement ; masquer ou refuser ce qui a besoin du réseau PXE (nouvel inventaire, secours). Suite : serveurs distants, PR 453. | 6 |

### État des lots 1 à 4

| Lot | Fusionné dans `main` |
|---|---|
| 1. Alpine exigée | PR 470 : contrôle avant chaque démarrage de dnsmasq (réglages, « Appliquer la configuration », tâche réseau, assistant, redémarrage). Sans image vérifiée, ni DHCP ni TFTP, et la tâche échoue en disant de télécharger Alpine. |
| 2. Alpine vérifiée | PR 470 : empreintes SHA-256 enregistrées à la préparation, recalculées à chaque démarrage du réseau PXE. |
| 3. Télécharger Alpine à l'avance | PR 474 : API d'état et de téléchargement, progression, raison d'un échec, relance. En mode console seule, l’API permet de préparer une image absente. |
| 4. Retirer Alpine | PR 474 : API de retrait, refus prévus, nom vérifié par le serveur, conditions revérifiées par le worker. |

La console affiche la raison d’un retrait bloqué. Quand le retrait est possible, elle demande de
saisir `Alpine`. Le service de traitement revérifie les conditions au moment du retrait.

Choix retenu : le refus se fait dans la tâche réseau, pas à l'enregistrement des réglages. PXE reste noté
« activé », mais le serveur ne répond à aucune machine. Raison : le worker lance alors lui-même le
téléchargement d'Alpine, sauf si le précédent a échoué, puis reprend l'activation une fois l'image vérifiée.
Un refus à l'enregistrement supprimerait cette reprise, et ne couvrirait pas un redémarrage du service.

## Points à trancher en codant

- Mise à jour qui change la version d'Alpine alors que PXE est actif : garder l'ancienne image en service
  jusqu'à ce que la nouvelle soit vérifiée, plutôt que couper le serveur. Tranché ainsi (PR 470).
- Nettoyage des anciennes versions d'Alpine. Tranché (PR 474) : rien n'est effacé automatiquement, le retrait
  efface toutes les versions.
- Retrait d'un média Windows ou Red Hat utilisé par une installation en cours : refus, comme pour les autres.

## Recettes Alpine sur machine

- Sur Debian 13 AMD64 sous Hyper-V, les clients BIOS Gen1 et UEFI Gen2 en mode standard ne reçoivent ni DHCP ni
  TFTP quand Alpine manque, pendant son premier téléchargement ou après la coupure de ce transfert. La console
  répond et le téléchargement vérifié réactive le réseau. Lors de la rotation, les deux clients démarrent sur
  Alpine 3.24.3 pendant le téléchargement de 3.24.4, puis sur 3.24.4 après sa vérification. La recette couvre
  également une mise à niveau du paquet avec PXE actif. [Recette Hyper-V de #470](https://github.com/TWTCloud/twt-deploy/pull/470#issuecomment-8088252529)
- Le 29 décembre, le rejeu sous Hyper-V confirme le refus au redémarrage de dnsmasq avec le `modloop` de l’image
  officielle Alpine 3.24.4 absent ou tronqué. La remise en place du fichier d’origine puis, lors d’un second
  essai, son téléchargement vérifié par le worker rétablissent DHCP et TFTP.
- Sur Hyper-V, le retrait par API est refusé avec PXE actif. Après désactivation et confirmation du nom, il
  retire les deux versions préparées et préserve le fichier témoin. Après le nouveau téléchargement vérifié,
  le worker réactive PXE et les deux clients terminent leur découverte. [Recette Hyper-V de #474](https://github.com/TWTCloud/twt-deploy/pull/474#issuecomment-8088800506)
- Sur le Mac mini, Debian 13 ARM64 a vérifié le redémarrage d’un téléchargement interrompu et la reprise d’un
  retrait interrompu dans la même tâche. AlmaLinux 10.3 ARM64 a confirmé le cycle de retrait et de réactivation
  avec SELinux en mode `Enforcing`. [Recette APT ARM64](https://github.com/TWTCloud/twt-deploy/pull/474#issuecomment-8088564503) · [Recette RPM ARM64](https://github.com/TWTCloud/twt-deploy/pull/474#issuecomment-8088659360)

Il reste à essayer un démarrage PXE sur une machine ARM64 physique et à mesurer la durée de vérification sur disque lent.

## Direction du produit (précisée le 26 décembre 2026)

TWT Deploy est un outil tout en un : il installe une machine physique ou virtuelle par le réseau, puis la
configure par Ansible, et il configure aussi des machines qu'il n'a pas installées. Il n'y a pas de second
outil à côté pour jouer les playbooks. Tout ce qui se fait dans la console doit pouvoir se faire par l'API,
pour qu'un script ou un autre service commande une installation ou une configuration à partir d'un modèle.

Ce que cela change pour les serveurs distants (plan `docs/plan-provisionnement-sans-pxe.md`) :

- L'identité d'un serveur ne peut pas dépendre d'un copier-coller, puisqu'un script doit pouvoir l'ajouter.
- Ordre des moyens, du plus automatique au plus manuel :
  1. Machine installée par TWT Deploy : l'installateur déclare son empreinte, comme aujourd'hui.
  2. Machine virtuelle créée par TWT Deploy sur un hyperviseur : TWT Deploy fournit lui-même la clé d'hôte à la
     création, il la connaît donc avant la première connexion.
  3. Serveur existant qui peut joindre TWT Deploy : la commande de préparation déclare l'empreinte avec un code
     à usage unique.
  4. Serveur existant qui ne peut pas joindre TWT Deploy : la commande affiche une ligne à recoller dans la
     console, ou l'empreinte est passée dans l'appel d'API.
- Jamais de vérification coupée par défaut. La confiance au premier contact reste un choix explicite, par
  serveur, noté dans le journal.

Hors périmètre tant que ce n'est pas demandé : planification des playbooks, Terraform, création de machines
virtuelles chez un fournisseur tiers.

### Ajouter un serveur existant : parcours sans friction

TWT Deploy doit toujours pouvoir joindre le serveur en SSH ; l'inverse n'est jamais exigé, car une console de
gestion n'a pas à être exposée sur Internet. L'écran d'ajout pose deux choix, avec le plus sûr présélectionné.

Donner l'accès à TWT Deploy :

1. Coller la commande de préparation sur le serveur (présélectionné).
2. Déposer la clé publique de TWT Deploy chez l'hébergeur à la création du serveur : rien à coller ensuite.
3. Saisir une fois le mot de passe du serveur, quand ni l'un ni l'autre n'est possible. Il sert à installer la
   clé, n'est jamais enregistré ni journalisé, et l'écran conseille de le changer ensuite.

Vérifier l'identité du serveur :

1. Automatique, quand la commande de préparation a pu joindre TWT Deploy.
2. Coller la ligne affichée par la commande.
3. Saisir l'empreinte, si on la possède déjà (panneau de l'hébergeur, autre outil), ou la passer par l'API.
4. Accepter l'empreinte présentée à la première connexion. L'écran l'affiche et dit ce que ce choix laisse
   sans protection ; le choix est noté dans le journal avec son auteur. Par l'API, il doit être demandé
   explicitement pour chaque serveur.

Dans tous les cas, l'empreinte retenue ne change plus : un changement bloque les playbooks jusqu'à une
nouvelle validation par un administrateur.

## TWT Deploy comme source unique des images pour un hyperviseur (décidé le 26 décembre 2026)

Idée du 26 décembre 2026 : ne stocker chaque ISO qu'une fois. TWT Deploy les télécharge et les vérifie déjà ;
il les exposerait en lecture seule (NFS) pour qu'un hyperviseur Proxmox VE s'en serve comme stockage d'ISO.

Le partage NFS est désactivé à l’installation. Dans la bibliothèque d’images PXE, Ubuntu conserve son ISO
pour l’installateur. Les téléchargements Debian depuis une ISO suivent le réglage de conservation, accessible
dans **Réglages → Partage des ISO**. Une image ajoutée par URL suit le cycle du partage, de son téléchargement
vérifié jusqu’au retrait demandé dans cette rubrique.

Deux voies pour une machine virtuelle, complémentaires :

- Démarrage réseau de la machine virtuelle : elle s'installe comme une machine physique, sans ISO sur
  l'hyperviseur. C'est déjà le fonctionnement actuel et la voie la plus automatisable.
- Partage d'ISO en lecture seule : utile pour les installations faites à la main dans l'hyperviseur et pour
  les systèmes qui ne démarrent pas par le réseau.

À vérifier par un essai réel avant de décider : Proxmox VE accepte-t-il un stockage NFS en lecture seule dont
l'arborescence `template/iso/` existe déjà ; quels systèmes gardent une ISO complète utilisable telle quelle ;
qui a le droit de monter le partage (restriction par adresse, jamais ouvert à tout le réseau).

Ce qui est décidé :

- TWT Deploy expose ses ISO conservées par un partage NFS en lecture seule. L'hyperviseur n'a jamais de droit
  d'écriture : c'est TWT Deploy qui ajoute les images.
- On peut ajouter une ISO quelconque depuis la console, comme dans Proxmox VE : une adresse de téléchargement
  et son empreinte, vérifiée avant que l'image soit publiée sur le partage. Une image dont l'empreinte ne
  correspond pas n'est jamais visible.
- L'accès au partage se règle dans la console par adresses ou par sous-réseau (par exemple le réseau réservé
  aux hyperviseurs), jamais ouvert par défaut.

Lots, après les lots 1 à 7 :

| Lot | Contenu | Dépend de |
|---|---|---|
| 8. Essai préalable | Proxmox VE monté sur un partage NFS en lecture seule déjà rempli : lecture, création d'une machine virtuelle, comportement quand le partage est absent. | rien |
| 9. Partage | Service NFS optionnel, désactivé par défaut, arborescence attendue par Proxmox VE, liste d'adresses et de sous-réseaux autorisés, pare-feu. | 8 |
| 10. ISO libre | Ajout par adresse et empreinte, progression, retrait (lot 5), place disponible vérifiée avant le téléchargement. | 9 |
| 11. Écrans et API | Réglages du partage, liste des images partagées, mêmes actions par l'API. | 10 et pile de la console |

Le partage reste désactivé par défaut. La recette Hyper-V avec Proxmox VE 9.3.1 a confirmé le lot 8 pour une ISO
Debian et relevé qu’un démontage explicite peut être nécessaire au retrait du stockage. Le guide indique la
procédure et les essais restants. [Partage des ISO](partage-nfs-images.md)

## Repérer une machine en découverte (demandé le 26 décembre 2026)

Besoin : dix machines virtuelles démarrent en découverte en même temps ; l'opérateur doit retrouver dans la
console celle qu'il a sous les yeux, sans copier-coller possible depuis l'écran de la machine.

Le relevé initial du 26 décembre reposait sur la lecture de `main`. La recherche rapide comparait le nom,
l'adresse MAC, l'adresse IP, le constructeur, le modèle et le numéro de série, sur cent appareils au plus. Le
script de découverte écrivait l'adresse MAC à l'écran. Le contenu exact de l'écran d'attente restait à relever.

Le lot 12 est intégré à `main` depuis le 27 décembre 2026. [PR #471](https://github.com/TWTCloud/twt-deploy/pull/471)

- L’écran d’attente affiche en grand le numéro existant de l’appareil dès que le serveur le renvoie, avec les
  adresses MAC et IP.
- La console React affiche `#42` dans la liste et dans les résultats, et « Appareil 42 » sur la fiche.
- Dans la recherche rapide et le filtre de la liste, `42` place l’appareil exact devant les correspondances
  sur la MAC, l’IP ou le numéro de série. `#42` limite les résultats à cet appareil. La recherche couvre aussi
  le nom d’hôte enregistré.
- Sur la fiche, le bouton « Identifier » est proposé pour un appareil en découverte avec le droit
  `devices.power`. La machine ciblée affiche un bandeau pendant environ une minute.
- Le tri par « Dernière apparition » place en tête les appareils vus le plus récemment, lors d’une observation
  ou d’un démarrage réseau.

La recette après fusion a vérifié le repérage sur Hyper-V AMD64 avec des clients BIOS et UEFI, ainsi que
l’identification sur le Mac mini ARM64 avec chargement direct du noyau Alpine. L’amorçage par le micrologiciel
PXE sur un appareil ARM64 physique reste à vérifier.
[Recette après fusion](https://github.com/TWTCloud/twt-deploy/pull/471#issuecomment-8128008087)

Plus tard, avec le raccordement à un hyperviseur : relier automatiquement l'appareil au nom de la machine
virtuelle grâce à son adresse MAC, ce qui rend la saisie inutile.
