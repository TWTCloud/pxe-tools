import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import type { ApplicationCatalogue, ApplicationInstallee, SaisieApplication } from "../api/types.ts";
import { ChoixApplications, demandesApplications, ProgressionApplication } from "./applications.tsx";

const CATALOGUE: ApplicationCatalogue[] = [{
  id: "exemple", name: "Application exemple", version: "1.0", recommended: { memory_mib: 1024, disk_gib: 10 },
  fields: [
    { name: "jeton", label: { fr: "Clé d’exemple", en: "Example key" }, type: "string", required: true, secret: true, default: null },
    { name: "quota", label: { fr: "Quota", en: "Quota" }, type: "integer", required: false, secret: false, default: 10, min: 0 },
    { name: "choix", label: { fr: "Réglages", en: "Settings" }, type: "list", required: false, secret: false, default: [], choices: ["devis"], choice_labels: { devis: { fr: "Devis", en: "Quotes" } } },
  ],
}];

test("une description suffit à afficher les recommandations et les champs au bon type", () => {
  const page = (saisies: SaisieApplication[]) => renderToStaticMarkup(<ChoixApplications catalogue={CATALOGUE} saisies={saisies} changer={() => {}} />);
  const nonCochee = page([]);
  expect(nonCochee).toContain("1024 Mio de mémoire et 10 Gio de disque conseillés");
  expect(nonCochee).not.toContain("Clé d’exemple");
  const cochee = page([{ application: "exemple", settings: {}, facade: { mode: "lan" } }]);
  expect(cochee).toContain("Clé d’exemple");
  expect(cochee).toMatch(/type="password"[^>]*required=""/);
  expect(cochee).toMatch(/type="number"[^>]*value="10"/);
  expect(cochee).toContain("Devis");
  expect(cochee).toContain("Adresse IPv4 de la cible");
  expect(demandesApplications([{ application: "exemple", settings: { quota: 0, jeton: "", choix: [] }, facade: { mode: "behind" } }])[0]?.settings)
    .toEqual({ quota: 0, choix: [] });
});

const APP: ApplicationInstallee = {
  id: 1, name: "Exemple", application: "exemple", address: null, version: "1.0", operation: "install", status: "pending",
  last_backup: null, last_backup_at: null, step: null, step_status: null, reason: null,
};

test("une interruption affiche la dernière étape reçue et la réussite seule affiche une barre pleine", () => {
  const page = (app: Partial<ApplicationInstallee>) => renderToStaticMarkup(<ProgressionApplication app={{ ...APP, ...app }} />);
  expect(page({})).toContain("En attente de la cible ou du worker");
  const interrompue = page({ status: "interrupted", step: "base", step_status: "en_cours" });
  expect(interrompue).toContain("Base de données · en cours");
  expect(interrompue).toContain('aria-valuenow="20"');
  expect(page({ status: "running", step: "controle", step_status: "ok" })).toContain('aria-valuenow="80"');
  expect(page({ status: "success", step: "controle", step_status: "ok" })).toContain('aria-valuenow="100"');
});
