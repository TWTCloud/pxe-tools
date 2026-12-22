/**
 * Captures de référence de la maquette, et de toute interface qui la reprend.
 *
 *   npm run build && npm run captures                        → la maquette, dans captures/
 *   npm run captures -- --base=http://127.0.0.1:5173/ \
 *     --sortie=dist/essai                                    → une autre interface (--routes=chemin sans « # »)
 *   npm run captures -- --seulement=3                        → les scénarios dont l'id commence par 3
 *
 * Demande Google Chrome installé ; aucun navigateur n'est téléchargé.
 */
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { chromium } from "playwright-core";
import { SCENARIOS } from "./scenarios.mjs";

const ici = dirname(fileURLToPath(import.meta.url));
const options = Object.fromEntries(process.argv.slice(2).map((a) => a.replace(/^--/, "").split(/=(.*)/s)));
const base = options.base ?? pathToFileURL(resolve(ici, "../dist/maquette.html")).href;
const routes = options.routes ?? "hash";
const sortie = resolve(options.sortie ?? ici);
const choisis = SCENARIOS.filter((s) => !options.seulement || s.id.startsWith(options.seulement));

const LARGEURS = { 1440: 900, 390: 844 };
const MODES = { clair: "light", sombre: "dark" };
/** L'heure à laquelle les données d'exemple sont écrites : les dates ne bougent pas d'une capture à l'autre. */
const MAINTENANT = new Date("2026-12-22T10:14:00+01:00");

const adresse = (route) => (routes === "hash" ? `${base}#${route}` : new URL(route.replace(/^\//, ""), base).href);

/** Les commandes en pointillés marquées « Maquette » ne font pas partie de la console. */
const retirerCommandes = () => {
  for (const bouton of document.querySelectorAll("button")) if (bouton.textContent.trim().startsWith("Maquette")) bouton.style.display = "none";
  for (const texte of document.querySelectorAll("p")) if (texte.textContent.trim().startsWith("Maquette : simuler")) texte.parentElement.style.display = "none";
};

const debordement = () => {
  const zone = document.getElementById("contenu");
  return zone ? zone.scrollHeight - zone.clientHeight : document.documentElement.scrollHeight - window.innerHeight;
};

/**
 * Sans transitions : le repère d'onglet saisi en route changeait d'une passe à l'autre. Une feuille construite
 * passe aussi sous une politique de contenu qui refuse les styles écrits dans la page.
 */
const sansTransitions = () => {
  const feuille = new CSSStyleSheet();
  feuille.replaceSync("*, *::before, *::after { transition: none !important; }");
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, feuille];
};

/** Un indicateur de chargement pris à un angle différent suffirait à fausser la comparaison de deux passes. */
const figer = () => {
  for (const dessin of document.querySelectorAll("svg")) {
    dessin.pauseAnimations?.();
    dessin.setCurrentTime?.(0);
  }
  for (const animation of document.getAnimations()) {
    if (animation.effect?.getComputedTiming().endTime === Infinity) {
      animation.pause();
      animation.currentTime = 0;
    } else animation.finish();
  }
};

/** Playwright ne sait pas écrire du WebP : la conversion passe par une page vide, sans outil à installer. */
const enWebp = async (atelier, png) =>
  Buffer.from(
    await atelier.evaluate(async (donnees) => {
      const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${donnees}`)).blob());
      const toile = new OffscreenCanvas(image.width, image.height);
      toile.getContext("2d").drawImage(image, 0, 0);
      const webp = await toile.convertToBlob({ type: "image/webp", quality: 0.82 });
      return new Promise((rendre) => {
        const lecteur = new FileReader();
        lecteur.onload = () => rendre(lecteur.result.split(",")[1]);
        lecteur.readAsDataURL(webp);
      });
    }, png.toString("base64")),
    "base64",
  );

async function capturer(navigateur, atelier, scenario, largeur, mode) {
  const hauteur = largeur === 1440 ? (scenario.hauteur ?? LARGEURS[largeur]) : LARGEURS[largeur];
  const contexte = await navigateur.newContext({
    viewport: { width: largeur, height: hauteur },
    colorScheme: MODES[mode],
    locale: "fr-FR",
    timezoneId: "Europe/Paris",
    reducedMotion: "reduce",
  });
  try {
    await contexte.addInitScript(sansTransitions);
    const page = await contexte.newPage();
    page.setDefaultTimeout(8000);
    const erreurs = [];
    page.on("pageerror", (e) => erreurs.push(e.message));
    if (scenario.avant || scenario.apres) await page.clock.install({ time: MAINTENANT });
    else await page.clock.setFixedTime(MAINTENANT);
    await page.goto(adresse(scenario.route));
    await page.locator("h1").first().waitFor({ state: "attached" });
    await page.evaluate(() => document.fonts.ready);
    if (scenario.avant) await page.clock.runFor(scenario.avant);
    if (scenario.gestes) await scenario.gestes(page);
    if (scenario.apres) await page.clock.runFor(scenario.apres);
    await page.waitForTimeout(350);
    await page.evaluate(retirerCommandes);
    if (scenario.entier) {
      const trop = await page.evaluate(debordement);
      if (trop > 0) await page.setViewportSize({ width: largeur, height: hauteur + trop });
      await page.waitForTimeout(150);
    }
    await page.mouse.move(0, 0);
    await page.evaluate(figer);
    const png = await page.screenshot();
    await writeFile(join(sortie, `${scenario.id}--${largeur}-${mode}.webp`), await enWebp(atelier, png));
    if (erreurs.length) throw new Error(`erreur dans la page : ${erreurs.join(" ; ")}`);
  } finally {
    await contexte.close();
  }
}

function index() {
  const lien = (s, largeur, mode) => ((s.largeurs ?? [1440, 390]).includes(largeur) ? `[voir](${s.id}--${largeur}-${mode}.webp)` : "n’existe pas");
  const lignes = SCENARIOS.map(
    (s) => `| \`${s.id}\` | ${s.titre} | \`#${s.route}\`${s.gestes ? " + gestes" : ""} | ${lien(s, 1440, "clair")} | ${lien(s, 1440, "sombre")} | ${lien(s, 390, "clair")} | ${lien(s, 390, "sombre")} |`,
  );
  return `# Captures de référence

Ce fichier est écrit par \`capturer.mjs\` : ne pas le modifier à la main. Les gestes de chaque scénario sont dans
[\`scenarios.mjs\`](scenarios.mjs).

\`\`\`bash
npm ci && npm run build && npm run captures
\`\`\`

Pour comparer une interface en cours à la maquette, rejouer les mêmes scénarios vers un autre dossier, puis
lister les images qui diffèrent :

\`\`\`bash
npm run captures -- --base=http://127.0.0.1:5173/ --seulement=3 --sortie=dist/essai
npm run comparer -- dist/essai
\`\`\`

Deux passes sur le même écran donnent le même fichier à l’octet près : une différence vient de l’interface.
Après une mise à jour de Chrome, refaire d’abord les références.

Les données sont fictives et l’heure est fixée au 22 décembre 2026 à 10:14. Les commandes « Maquette » sont
masquées : elles ne font pas partie de la console.

| Scénario | Écran | Adresse dans la maquette | 1440 clair | 1440 sombre | 390 clair | 390 sombre |
| --- | --- | --- | --- | --- | --- | --- |
${lignes.join("\n")}
`;
}

await mkdir(sortie, { recursive: true });
/* Rendu par le processeur : avec le GPU, quelques pixels d'icônes changeaient d'un niveau d'une passe à l'autre. */
const navigateur = await chromium.launch({ channel: "chrome", args: ["--disable-gpu", "--disable-partial-raster", "--disable-skia-runtime-opts"] });
const atelier = await navigateur.newPage();
const echecs = [];
let faites = 0;
try {
  for (const scenario of choisis) {
    for (const largeur of scenario.largeurs ?? [1440, 390]) {
      for (const mode of Object.keys(MODES)) {
        try {
          await capturer(navigateur, atelier, scenario, largeur, mode);
          faites += 1;
        } catch (e) {
          echecs.push(`${scenario.id} ${largeur} ${mode} : ${e.message.split("\n")[0]}`);
        }
      }
    }
    process.stdout.write(`${scenario.id} `);
  }
} finally {
  await navigateur.close();
}
if (!options.seulement && !options.base) await writeFile(join(sortie, "README.md"), index());
console.log(`\n${faites} captures, ${echecs.length} échecs`);
if (echecs.length) {
  console.log(echecs.join("\n"));
  process.exitCode = 1;
}
