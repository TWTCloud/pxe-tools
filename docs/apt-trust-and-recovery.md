# Dépôt APT · Reprise des instantanés

Les procédures de [renouvellement et de révocation des sous-clés](../packaging/ci/README.md#clés-de-signature)
s’appliquent à chaque canal.

## Instantanés : ce qui est vérifié

Le [run planifié 44077918347](https://github.com/williamboglietti/pxe-tools/actions/runs/44077918347)
du 17 novembre 2026 a réussi les étapes de récupération de l'instantané,
signature, conservation persistante, déploiement et contrôle public. Le script
`packaging/ci/worker-snapshot.py` sélectionne l'asset le plus récent de la
release `apt-snapshots`, exige sa concordance exacte avec l'`InRelease` public,
puis vérifie l'archive, les signatures, le manifeste et les objets ; il refuse
un retour automatique à un instantané plus ancien. Les tests
`tests/test_worker_snapshot.py` couvrent notamment les archives dangereuses,
une réponse publique ancienne et le refus d'amorcer sur erreur réseau.

Le 18 novembre, une lecture isolée a téléchargé l'asset
`snapshot-44077918347-1.tar.gz`, vérifié sa taille et son SHA-256 GitHub,
comparé son `InRelease` au document public et vérifié signatures, manifeste,
index, objets by-hash et paquets. L'essai s'est limité à des fichiers sous
`/tmp` : il ne constitue pas une restauration ou un déploiement réels. Sur le
Mac utilisé, GnuPG 2.5 a laissé le résultat clair dans un fichier `.part` ; la
validation locale a utilisé une adaptation ponctuelle pour comparer son contenu.
La procédure CI reste celle du runner Linux existant.
Les deux paquets publics bêta 8 ont aussi été téléchargés en lecture seule : leurs SHA-256 correspondent au manifeste suivi. La clé publique servie est identique à la copie suivie par le projet. Ces comparaisons ne sont pas une installation APT cliente.

En cas d'échec, conserver les preuves, vérifier les versions réellement actives,
l'`InRelease` public, son expiration et les derniers snapshots signés. Ne pas
relancer aveuglément une ancienne exécution, supprimer un snapshot ni supposer
qu'un run rouge signifie absence de déploiement. La documentation existante
`packaging/ci/README.md` décrit les garde-fous et le seuil de rotation des
assets. [Cloudflare précise](https://developers.cloudflare.com/workers/versions-and-deployments/rollbacks/)
qu'un rollback est un déploiement et que sa propagation prend du temps ; il
peut servir une ancienne collection d'assets et des métadonnées expirées. Il ne
réconcilie pas à lui seul l'archive GitHub et le dépôt public. Une restauration
réelle exige donc un scénario, une revue et une autorisation ciblée.

## Réception APT : portée des preuves

- La [CI du site](https://github.com/williamboglietti/pxetools.com/actions/runs/44358444883)
  a exécuté l'installateur contre une fixture signée isolée. Elle couvre des
  refus d'empreinte et d'objets altérés ; il s'agit d'un paquet synthétique,
  pas de la bêta 8 publiée.
- Le test `tests/integration/test_apt_release_candidate.sh` construit des
  dépôts et paquets jetables, utilise un état APT distinct, simule l'installation,
  conserve les liens immuables lors d'un changement de version et refuse les
  index ou paquets altérés. Le run planifié ci-dessus l'a exécuté en CI.
- La [réception bêta 7 sur Zorin](apt-upgrade-lifecycle.md#réception-des-paquets-canoniques-sur-zorin)
  et les essais des versions antérieures ont des périmètres propres. La bêta 8
  n'a pas bénéficié d'une nouvelle campagne native multi-OS, d'une installation
  sur client vierge de chaque plateforme ou d'une réinstallation PXE complète.

Pour une future réception, consigner pour chaque distribution l'environnement
isolé, la version exacte, la source du paquet, la signature et l'empreinte,
les étapes réellement exécutées, ainsi que le résultat et les limites. Les
fixtures synthétiques, le paquet public et un démarrage PXE réel ne sont pas
interchangeables. Ne pas utiliser les machines de William comme banc jetable.
