# Maquette retenue de la console

Base de la refonte de l'interface, retenue le 22 décembre 2026 : React, Tailwind et [Kumo](https://github.com/cloudflare/kumo), moteur Rust inchangé. La maquette ne parle pas au moteur, toutes ses données sont fictives.

```bash
npm ci
npm run build
```

Le résultat est un fichier autonome, `dist/maquette.html`, à ouvrir dans un navigateur.

Elle fixe l'organisation, le style et les parcours. Son code n'est pas encore celui de l'interface.

## À régler avant d'en faire l'interface

- Après « Clôturer le suivi », l'appareil repasse « Prêt à installer » alors que l'installation continue peut-être.
- Garder les réglages d'origine du menu latéral de Kumo (durée, courbe, largeur, opacité des icônes).
- Trancher les [questions ouvertes](src/maquette/NOTES.md#questions-à-trancher) et lire ce qui reste à développer dans le moteur.

Les polices et les logos sont des copies de fichiers déjà publiés dans ce dépôt ; leurs licences sont dans `third_party/licenses/`.
