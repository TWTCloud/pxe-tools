// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from "./outils/essai.ts";
import { ouvrir } from "./outils/controles.ts";
import { jouer } from "./outils/reponses.ts";

const PARTAGE = "/settings/iso-share";

test("un administrateur règle le partage et ajoute une ISO par URL et empreinte", async ({ page }) => {
  await jouer(page, "GET", PARTAGE + "/images", {
    share: { enabled: false, clients: [], export: "/var/lib/pxe-tools-share", mount_options: "vers=4.2",
      keep_debian_iso: false, unavailable: null, job: null },
    images: [],
    published: [],
  });
  const reglages = await jouer(page, "POST", PARTAGE, {});
  const imports = await jouer(page, "POST", PARTAGE + "/images", { id: "14" });

  await ouvrir(page, "/reglages/partage-iso", "Réglages");
  const section = page.locator("#s-partage-iso");
  const enregistrer = section.getByRole("button", { name: "Enregistrer le partage" });
  await section.getByRole("switch", { name: "Activer le partage NFS en lecture seule" }).click();
  await expect(enregistrer).toBeDisabled();
  await section.getByLabel("Adresses IPv4 et sous-réseaux autorisés").fill("192.0.2.10 198.51.100.0/24");
  await section.getByRole("switch", { name: "Conserver les ISO Debian téléchargées" }).click();
  await enregistrer.click();
  await expect.poll(() => new URLSearchParams(reglages[0]).toString()).toBe(new URLSearchParams([
    ["enabled", "on"], ["keep_debian_iso", "on"], ["clients", "192.0.2.10"], ["clients", "198.51.100.0/24"],
  ]).toString());

  const sha256 = "0123456789abcdef".repeat(4);
  await section.getByLabel("Nom du fichier ISO").fill("alpine.iso");
  await section.getByLabel("Adresse HTTPS de l’ISO").fill("https://mirror.example/alpine.iso");
  await section.getByLabel("Empreinte SHA-256").fill(sha256);
  await section.getByRole("button", { name: "Télécharger l’ISO" }).click();
  await expect.poll(() => Object.fromEntries(new URLSearchParams(imports[0]))).toEqual({
    name: "alpine.iso", url: "https://mirror.example/alpine.iso", sha256,
  });
});
