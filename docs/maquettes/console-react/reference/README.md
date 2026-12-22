# Maquette retenue de la console

Base de la refonte de l'interface, retenue le 22 décembre 2026 : React, Tailwind et [Kumo](https://github.com/cloudflare/kumo), moteur Rust inchangé. La maquette ne parle pas au moteur, toutes ses données sont fictives.

```bash
npm ci
npm run build
```

Le résultat est un fichier autonome, `dist/maquette.html`, à ouvrir dans un navigateur.

Elle fixe l'organisation, le style et les parcours. Son code n'est pas encore celui de l'interface.

## Captures de référence

[`captures/`](captures/README.md) montre chaque écran à 1440 px et 390 px, en clair et en sombre. Elles servent
à comparer l'interface en cours de développement avec la maquette.

```bash
npm ci && npm run build && npm run captures
```

Le script utilise le Google Chrome installé sur le poste.

## Avant d'en faire l'interface

Le découpage en tâches, l'ordre et les API à créer sont dans [`../PLAN.md`](../PLAN.md). La maquette ne couvre
pas encore toutes les fonctions de la console actuelle : les écrans manquants sont la première tâche du plan.

Les polices et les logos sont des copies de fichiers déjà publiés dans ce dépôt ; leurs licences sont dans `third_party/licenses/`.
