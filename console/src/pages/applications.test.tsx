import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import type { ApplicationCatalogue, ApplicationInstallee, SaisieApplication } from "../api/types.ts";
import { source as demo } from "../demo/source.tsx";
import { ChoixApplications, demandesApplications, ProgressionApplication } from "./applications.tsx";

const CATALOGUE: ApplicationCatalogue[] = [{
  id: "exemple", name: "Application exemple", version: "1.0", recommended: { memory_mib: 1024, disk_gib: 10 },
  description: { fr: "Gérer vos devis", en: "Manage your quotes" },
  field_groups: { reglages: { fr: "Réglages de l’application", en: "Application settings" } },
  fields: [
    { name: "jeton", group: null, label: { fr: "Clé d’exemple", en: "Example key" }, type: "string", required: true, secret: true, default: null },
    { name: "quota", group: "reglages", label: { fr: "Quota", en: "Quota" }, type: "integer", required: false, secret: false, default: 10, min: 0 },
    { name: "choix", group: "reglages", label: { fr: "Réglages", en: "Settings" }, type: "list", required: false, secret: false, default: [], choices: ["devis"], choice_labels: { devis: { fr: "Devis", en: "Quotes" } } },
  ],
}];

test("une description suffit à afficher les recommandations et les champs au bon type", () => {
  const page = (saisies: SaisieApplication[]) => renderToStaticMarkup(<ChoixApplications catalogue={CATALOGUE} saisies={saisies} changer={() => {}} />);
  const nonCochee = page([]);
  expect(nonCochee).toContain("Gérer vos devis");
  expect(nonCochee).toContain("1 Go de mémoire et 10 Go de disque conseillés");
  expect(nonCochee).not.toContain("moins de mémoire");
  expect(nonCochee).not.toContain("Clé d’exemple");
  const cochee = page([{ application: "exemple", settings: {}, facade: { mode: "lan" } }]);
  expect(cochee).toContain("Clé d’exemple");
  expect(cochee).toMatch(/type="password"[^>]*required=""/);
  expect(cochee).toMatch(/type="number"[^>]*value="10"/);
  expect(cochee).toMatch(/aria-expanded="false"[^>]*>.*Réglages de l’application/);
  expect(cochee).toContain("Devis");
  expect(cochee).toContain("Adresse locale de la machine");
  expect(demandesApplications([{ application: "exemple", settings: { quota: 0, jeton: "", choix: [] }, facade: { mode: "behind" } }])[0]?.settings)
    .toEqual({ quota: 0, choix: [] });
});

test("l’inventaire déclenche un conseil pour chaque ressource connue et insuffisante", () => {
  const page = (memoire: number | null, disque: number | null) => renderToStaticMarkup(
    <ChoixApplications catalogue={CATALOGUE} saisies={[]} changer={() => {}}
      inventaire={{ memory_bytes: memoire, memory_modules: [] }} disque={{ size_bytes: disque }} />,
  );
  expect(page(2 ** 29, null)).toContain("La machine a moins de mémoire que conseillé.");
  expect(page(null, 9 * 2 ** 30)).toContain("Le disque est plus petit que conseillé.");
  expect(page(2 ** 29, 9 * 2 ** 30)).toContain("La machine a moins de mémoire et le disque est plus petit que conseillé.");
  expect(page(2 ** 30, 10 * 2 ** 30)).not.toContain("moins de mémoire");
  expect(page(2 ** 30, 10 * 2 ** 30)).not.toContain("plus petit");
});

const APP: ApplicationInstallee = {
  id: 1, name: "Exemple", application: "exemple", address: null, version: "1.0", operation: "install", status: "pending",
  last_backup: null, last_backup_at: null, step: null, step_status: null, reason: null,
  target_version: null, kept: false, steps: [], ended_at: null,
};

test("seules les opérations en attente, en cours ou interrompues affichent une barre", () => {
  const page = (app: Partial<ApplicationInstallee>) => renderToStaticMarkup(<ProgressionApplication app={{ ...APP, ...app }} />);
  expect(page({})).toContain("En attente de démarrage");
  const interrompue = page({ status: "interrupted", step: "base", step_status: "en_cours" });
  expect(interrompue).toContain("Arrêtée à l’étape Base de données");
  expect(interrompue).toContain('aria-valuenow="20"');
  expect(page({ status: "running", step: "controle", step_status: "ok" })).toContain('aria-valuenow="80"');
  expect(page({ status: "success", step: "controle", step_status: "ok" })).toBe("");
  expect(page({ status: "failed" })).toBe("");
});

test("la démonstration programme aussi l’application choisie avec Ubuntu", async () => {
  const id = "atelier-02";
  await demo.installer(id, { systeme: "linux", corps: {
    system: "ubuntu", image: "ubuntu-24.04", hostname: id, disk: "/dev/nvme0n1:EX-256-02", confirm: true,
    applications: [{ application: "nextcloud", settings: {}, facade: { mode: "behind" } }],
  } });
  const { items } = await demo.applications("devices", id);
  expect(items).toMatchObject([{ application: "nextcloud", status: "pending" }]);
});
