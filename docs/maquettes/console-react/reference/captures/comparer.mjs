/** Liste les captures d'un dossier qui diffèrent de la référence : `npm run comparer -- dist/essai`. */
import { readdir, readFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const reference = dirname(fileURLToPath(import.meta.url));
const essai = resolve(process.argv[2] ?? "dist/essai");
const images = (await readdir(essai)).filter((n) => n.endsWith(".webp")).sort();
if (!images.length) throw new Error(`aucune capture dans ${essai}`);

const differentes = [];
for (const nom of images) {
  const attendue = await readFile(join(reference, nom)).catch(() => null);
  if (!attendue?.equals(await readFile(join(essai, nom)))) differentes.push(attendue ? nom : `${nom} (sans référence)`);
}
console.log(`${images.length} captures comparées, ${differentes.length} différentes`);
if (differentes.length) {
  console.log(differentes.join("\n"));
  process.exitCode = 1;
}
