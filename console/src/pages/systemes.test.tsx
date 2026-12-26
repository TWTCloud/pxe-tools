import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contrat from "../../contract/systems.json";
import { resumerSystemes } from "../api/systemes-prets.ts";
import type { MediaImporte, Systemes } from "../api/types.ts";
import { consequencesRetrait, retraitConfirme, VueSystemes } from "./systemes.tsx";

test("un_transfert_muet_est_signale_et_peut_se_relancer", () => {
  const liste = contrat as Systemes;
  const libre = { allowed: true, reason: null };
  const page = renderToStaticMarkup(<VueSystemes donnees={{
    ...liste,
    images: [{ ...liste.images[0]!, state: "stalled", progress: 42, error: "Aucune progression depuis plus de 5 minutes.", actions: { enable: libre, download: libre, delete: libre } }],
  }} />);

  expect(page).toContain("Transfert sans progression");
  expect(page).toContain("Aucune progression depuis plus de 5 minutes.");
  expect(page).toContain("Arrêté à 42 %.");
  expect(page).toContain("Relancer le téléchargement");
});

const proxmox = (contrat as Systemes).media[0]!;
const seule: MediaImporte = { ...proxmox, key: `windows-image/${"c".repeat(64)}`, family: "windows", title: "Image Windows cccccccc", version: null };

test("chaque_media_importe_a_sa_carte_et_dit_la_place_qu_il_occupe", () => {
  const page = renderToStaticMarkup(<VueSystemes donnees={{
    ...(contrat as Systemes),
    images: [],
    media: [proxmox, { ...proxmox, key: "proxmox/9.2-1/arm64", arch: "arm64", state: "deleting", delete: null }, { ...proxmox, key: "proxmox/9.3-1/amd64", state: "missing" }, seule],
  }} />);

  expect(page).toContain("Proxmox VE 9.2-1");
  expect(page).toContain("1,5 Go");
  expect(page).toContain("Retrait en cours");
  expect(page).toContain("Il lui manque des fichiers.");
  expect(page).toContain("En réserve");
});

test("le_retrait_attend_le_nom_exact", () => {
  expect(retraitConfirme("", proxmox.title)).toBe(false);
  expect(retraitConfirme("proxmox ve 9.2-1", proxmox.title)).toBe(false);
  expect(retraitConfirme("Proxmox VE 9.2-1 ", proxmox.title)).toBe(true);
  expect(consequencesRetrait(proxmox)).toContain("son ISO");
  expect(consequencesRetrait({ ...proxmox, family: "windows", key: "winpe/win11" })).toContain("sauf l’image Windows");
});

test("la_recherche_ne_propose_que_les_medias_installables", () => {
  const prets = resumerSystemes({ ...(contrat as Systemes), images: [], media: [proxmox, seule, { ...proxmox, key: "proxmox/9.3-1/amd64", state: "deleting" }] });
  expect(prets).toEqual([{ id: proxmox.key, family: "proxmox", version: "9.2-1" }]);
});
