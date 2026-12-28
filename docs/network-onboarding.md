# Configuration réseau au premier démarrage

## Choisir plusieurs réseaux

Dans l’assistant ou dans **Paramètres → Réseau**, cochez les interfaces qui
desservent les appareils. Choisissez une IPv4 par interface et des sous-réseaux
distincts. La liste indique l’adresse PXE que les clients utiliseront sur
chaque réseau. Avec un DHCP externe déjà configuré pour PXE, annoncez sur chaque
réseau l’adresse indiquée pour ce réseau, dans les options de démarrage du DHCP.

Les installations déjà configurées conservent leur sélection à la mise à niveau.
L’adresse peut être redétectée au démarrage dans le sous-réseau associé.

L’ISO automatique Proxmox VE embarque une adresse HTTPS et l’empreinte du
certificat. Ce média est utilisable sur le réseau pour lequel il a été préparé.

Ce parcours est un candidat de développement ; il ne modifie pas une installation existante tant que les réglages ne sont pas enregistrés et appliqués. Sa validation et sa publication dans une nouvelle version APT sont deux étapes distinctes.

## Parcours courant

Le serveur détecte les adresses IPv4 de ses interfaces et présente une proposition cohérente : interface, adresse actuelle et réseau correspondant. Ces valeurs sont lues sur la machine qui exécute TWT Deploy. Une suggestion n'atteste ni le câblage vers les clients, ni la présence d'un DHCP externe, ni l'absence d'un autre serveur PXE.

L’assistant présélectionne l’adresse lorsqu’il ne détecte qu’une seule connexion utilisable. S’il trouve plusieurs adresses, sélectionnez les interfaces qui desservent vos appareils. Si aucune adresse IPv4 n’est détectée, vérifiez l’interface dans Debian puis relancez la détection. Pour modifier la portée PXE qui découle du réseau détecté, ouvrez **Paramètres → Réseau PXE → Réglages avancés de démarrage**.

L’assistant propose quatre modes.

- **Garder mon DHCP et ajouter le démarrage PXE** est présélectionné pour une nouvelle installation. Votre DHCP continue d’attribuer les adresses IP et TWT Deploy fournit les indications de démarrage sur le réseau choisi via le proxy DHCP. L’activation dépend de la validation de la configuration.
- **Garder mon DHCP déjà configuré pour PXE** s’applique si votre DHCP fournit déjà les indications de démarrage. TWT Deploy sert les fichiers.
- **Confier le DHCP et le démarrage PXE à TWT Deploy** permet de servir à la fois le DHCP IPv4 et le démarrage PXE sur une interface choisie.
- **Tester la console** permet de configurer et consulter TWT Deploy avec le démarrage réseau désactivé.

### Serveur DHCP de TWT Deploy

Configurez une IPv4 fixe dans Debian sur l’interface qui desservira les clients. Dans l’assistant ou dans **Paramètres → Réseau PXE**, choisissez cette interface et indiquez la première et la dernière adresse libres à distribuer. Réservez hors de la plage dynamique les adresses fixes du réseau. Les baux ont une durée de 12 heures.

Pour donner accès aux autres réseaux, renseignez l’adresse IPv4 du routeur comme passerelle. Indiquez les adresses des DNS que recevront les clients. Pour un réseau isolé, la passerelle et les DNS peuvent rester vides.

Désactivez le DHCP du routeur ou de l’ancien serveur sur ce réseau avant d’appliquer la configuration. TWT Deploy s’occupe alors des baux IPv4. Le routeur peut continuer d’assurer la fonction de passerelle et, le cas échéant, de DNS.

Depuis la fiche d’un appareil découvert, programmez une installation Debian guidée et ouvrez **Réseau de l’appareil**.

- **Réservation DHCP par TWT Deploy** associe à la MAC de démarrage une adresse libre du sous-réseau, en dehors de la plage dynamique. En laissant le champ vide, vous reprenez l’IPv4 indiquée dans le modèle Debian. Au démarrage, le client doit obtenir cette adresse par DHCP avant que TWT Deploy lui serve le preseed. Debian utilise ensuite DHCP pour conserver la réservation. Vous pouvez retirer la réservation depuis la fiche de l’appareil.
- **IPv4 fixe dans Debian** configure l’adresse dans le preseed. Le client peut utiliser DHCP au tout premier démarrage PXE pour atteindre l’installateur. Celui-ci configure ensuite l’IPv4 fixe demandée.

Les deux réglages avancés de réseau ont des usages distincts : `pxe_subnet` délimite les clients autorisés à certains endpoints PXE ; `dhcp_proxy_network` et `dhcp_proxy_netmask` définissent la portée du proxy dnsmasq. Le cas courant utilise le même réseau détecté, mais une configuration existante peut avoir des valeurs différentes.

Au démarrage, TWT Deploy retrouve l’IPv4 de l’interface choisie. Si l’ancienne
adresse a disparu, le service reprend une adresse de remplacement unique sur
le même réseau et dans la portée du proxy DHCP lorsqu’il est activé. Il
reconstruit les chargeurs et les menus avant d’annoncer la nouvelle adresse.
Si l’interface est absente ou si plusieurs adresses sont possibles, la console
reste disponible et indique que le démarrage PXE est suspendu.

## Réserver un réseau au démarrage PXE

Le démarrage par le réseau n'identifie pas les appareils par un secret et ses échanges
(noyau, menus, scripts et réponses d'installation) ne sont pas chiffrés. Réservez-lui un
réseau ou un VLAN où seuls se branchent les appareils à installer et ce serveur, et
n'activez ce réseau que pendant les opérations si d'autres personnes y ont accès.

TWT Deploy compare la carte réseau qui répond avec celles relevées par l'inventaire de
l'appareil. En cas d'écart, la demande est refusée et le journal de l'appareil l'indique :

- après un changement de carte réseau, supprimez la fiche puis relancez l'inventaire ;
- pour un appareil ajouté à la main, saisissez la MAC de la carte qui démarre sur le réseau :
  le premier inventaire n'est accepté que de cette carte ;
- avec un relais DHCP, cette comparaison ne s'applique pas : réservez un réseau séparé.

Les appareils découverts sans nom ni opération sont limités à 5 000 fiches et à 128 Mio
d'inventaires, relevés gardés compris. Au-delà, les nouveaux appareils ne sont plus enregistrés et
ceux de cette liste ne sont plus mis à jour : supprimez les fiches inutiles. Les autres appareils
continuent de fonctionner.

## Console et services de démarrage

Sur une instance neuve, `sudo twt-deploy setup` fournit un lien HTTPS vers
l’assistant. Le code se trouve dans le fragment du lien (`#code=…`) et reste
dans le navigateur jusqu’à la validation du formulaire. Vous pouvez aussi
saisir le code manuellement. Après la création du compte, choisissez le mode
de démarrage réseau, puis les options de stockage et d’intégration. Le bouton
**Passer les options** conserve les réglages actuels. La vérification récapitule
les choix avant **Appliquer la configuration**.

La console Rust en APT et Docker utilise le port HTTPS TCP 443 par défaut.
Le démarrage utilise TCP 80 en HTTP, UDP 69 pour TFTP et UDP 67/4011 pour le proxy DHCP.

Dans **Paramètres → Accès à la console**, autorisez le nouveau port dans votre
pare-feu, puis cliquez sur **Tester le port**. Ouvrez le lien proposé et
confirmez sur le nouveau port dans les deux minutes. Si le lien est
inaccessible, l’ancien port reste utilisable et l’essai expire.
Préparez de nouveau les médias Proxmox VE qui incorporent l’ancienne URL HTTPS.

Si le port 443 est occupé lors d’une installation APT, le paquet déballé permet
d’enregistrer un autre port avec `sudo twt-deploy web-port 8443` lorsque le
service web est arrêté ou en échec. Reprenez ensuite la configuration du paquet
avec `sudo dpkg --configure twt-deploy`. Sur Docker, définissez
`PXE_HTTPS_PORT=8443` avant le premier démarrage. Le port confirmé dans la
console est conservé dans le volume de configuration et devient prioritaire.

Le réglage `pxe_enabled` sépare l'activation des services de démarrage de la configuration conservée. Il utilise la table `settings` existante, sans migration de schéma :

- Une base nouvellement créée reçoit `pxe_enabled=off` avant d'être utilisée.
- Une instance sans base reste inactive, même si d'anciennes variables réseau sont présentes dans l'environnement.
- Une base héritée sans cette clé conserve son comportement antérieur ; une clé explicite `off` reste prioritaire sur les variables d'environnement.
- Une valeur illisible ou invalide ne doit pas être interprétée comme une demande d'activation.

Pour les anciennes configurations natives, PHP, le worker, dnsmasq et le service HTTP de démarrage chargent le même environnement dans l’ordre `default.env`, `network.env`, puis `runtime.env`. L’assistant affiche ainsi les valeurs effectivement utilisées lorsque les clés réseau sont absentes de SQLite. Une valeur déjà enregistrée dans SQLite, même vide, garde la priorité. Aucun élargissement des droits du service web n’est ajouté.

En mode console seule, le rendu dnsmasq est inerte. L'application native arrête ses propres services HTTP de démarrage et dnsmasq et retire le démarrage automatique de sa propre target PXE. La console et le worker restent indépendants. Dans Docker, nginx continue à servir la console et sa configuration HTTP de démarrage est retirée ; dnsmasq est arrêté lors de l'application explicite. Les modèles de configuration conservés restent disponibles pour une activation ultérieure.

## Port 80 et diagnostic

L'absence du marqueur de disponibilité ne prouve pas un conflit de port. Le diagnostic doit distinguer un port libre, une réponse HTTP de démarrage attendue, une occupation concurrente confirmée et une vérification indéterminée. L'interface ne doit pas présenter un nom de processus comme une preuve suffisante de conflit : nginx peut être le serveur attendu ou partager d'autres services.

L'adresse de liaison, IPv4/IPv6 et les droits de lecture disponibles limitent le diagnostic. Quand l'identité d'un concurrent ne peut pas être établie, une vérification manuelle reste nécessaire. Aucun élargissement des permissions n'est prévu pour obtenir ces détails.

Si le service concurrent peut être identifié avec certitude et qu'une action contrôlée est disponible, l'interface présente l'interruption attendue et demande confirmation. L'action revalide l'occupant, effectue un arrêt propre et vérifie le résultat. Elle ne doit ni tuer arbitrairement un PID, ni désactiver ou masquer durablement un service tiers. Un refus de confirmation ne change aucun service.

## Retour à une version antérieure

Une version antérieure au candidat ne connaît pas `pxe_enabled` : cette seule valeur ne garantit donc pas qu'elle gardera le réseau arrêté. Avant un retour arrière, arrêter les services de démarrage et conserver une sauvegarde cohérente des réglages et de leurs fichiers associés. Reprendre la configuration et la supervision adaptées à la version restaurée, puis vérifier les écoutes effectives avant toute activation. Le candidat ne déclenche aucune rétrogradation automatique.

## Changement d'hôte et sauvegardes

Il n'existe actuellement aucun export portable complet d'instance ; les modèles JSON et l'inventaire de migration ne sont pas un tel transfert. L'archive de récupération complète reste une sauvegarde fidèle, avec la base et ses paramètres d'origine.

La copie préparée pour restauration est séparément mise en veille : `wizard_completed=0`, `pxe_enabled=off` et proxy DHCP désactivé. Les valeurs historiques d'interface, d'adresse et de réseau restent présentes pour comparaison, mais ne constituent pas une identité réseau valable sur la destination. Le parcours doit proposer et revalider les adresses de l'hôte de destination avant toute activation. L'archive d'origine n'est pas réécrite.

Une restauration de contrôle en laboratoire ne vaut pas autorisation de remplacer une instance de production. Aucune mise à niveau de la machine utilisateur ni publication APT n'est déclenchée par ce candidat.

## Références

- [Manuel dnsmasq : mode proxy DHCP et interfaces](https://thekelleys.org.uk/dnsmasq/docs/dnsmasq-man.html).
- [Sauvegarde et restauration](backup-restore.md).
- [Préparation du paquet natif](native-preparation.md).
