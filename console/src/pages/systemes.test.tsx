import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import contrat from "../../contract/systems.json";
import { resumerSystemes } from "../api/systemes-prets.ts";
import moi from "../../contract/me.json";
import type { MediaImporte, Moi, Permission, Systemes } from "../api/types.ts";
import { MoiContexte } from "../droits.ts";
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

test("l’annulation se propose avant la préparation finale", () => {
  const liste = contrat as Systemes;
  const vue = (state: Systemes["images"][number]["state"], can_cancel_download: boolean) => renderToStaticMarkup(
    <VueSystemes donnees={{
      ...liste,
      images: [{ ...liste.images[0]!, state, can_cancel_download, actions: null }],
    }} />,
  );
  expect(vue("downloading", true)).toContain("Annuler le téléchargement…");
  expect(vue("downloading", false)).not.toContain("Annuler le téléchargement…");
  expect(vue("finalizing", false)).toContain("Préparation finale");
  expect(vue("finalizing", false)).not.toContain("Annuler le téléchargement…");
  expect(vue("cancelling", false)).toContain("Annulation en cours");
  expect(vue("cancelled", false)).toContain("Téléchargement annulé");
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

test("qui_gere_les_images_ouvre_la_tache_d_un_import", () => {
  const vue = (followable: boolean, ...permissions: Permission[]) => renderToStaticMarkup(
    <MoiContexte.Provider value={{ ...(moi as Moi), permissions }}>
      <VueSystemes donnees={{ ...(contrat as Systemes), preparations: [{ job: "20", title: "Média", source: null, followable, state: "running", message: null, received_bytes: null, total_bytes: null }] }} />
    </MoiContexte.Provider>,
  );
  const tache = 'href="#/activite/serveur/20"';
  expect(vue(true, "images.read", "images.write")).toContain(tache);
  expect(vue(false, "images.read", "images.write")).not.toContain(tache);
  expect(vue(false, "images.read", "logs.read")).toContain(tache);
  expect(vue(true, "images.read")).not.toContain(tache);
});
