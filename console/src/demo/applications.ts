import nextcloud from "../../../modules/applications/catalogue/nextcloud/application.json";
import dolibarr from "../../../modules/applications/catalogue/dolibarr/application.json";
import docuseal from "../../../modules/applications/catalogue/docuseal/application.json";
import { ErreurApi } from "../api/client.ts";
import type { Source } from "../api/source.ts";
import type { ApplicationCatalogue, ApplicationInstallee, CibleApplication, SaisieApplication } from "../api/types.ts";

export const catalogueApplicationsDemo = [nextcloud, dolibarr, docuseal].map(({ id, name, description, version, fields, field_groups, recommended }) =>
  ({ id, name, description, version, fields, field_groups, recommended }) as ApplicationCatalogue);

let prochain = 1;
const dossier = (application: string, version: string, exemple: Partial<ApplicationInstallee> = {}): ApplicationInstallee => ({
  id: prochain++, application, name: catalogueApplicationsDemo.find((app) => app.id === application)?.name ?? application, version, address: null, operation: "install", status: "pending",
  step: null, step_status: null, reason: null, last_backup: null, last_backup_at: null, ...exemple,
});
const succes = { status: "success", step: "controle", step_status: "ok" } as const;
const echeanceAccess = () => new Date(Date.now() + 24 * 60 * 60_000).toISOString();
const archives = { last_backup: "/var/lib/pxe-tools-applications/backups/exemple.tar", last_backup_at: "2026-12-27T15:00:00Z" };
const cibles = new Map<string, ApplicationInstallee[]>([
  ["devices/atelier-01", [dossier("nextcloud", nextcloud.previous_version, {
    ...succes, ...archives, address: "https://fichiers.exemple.test",
    initial_access_available: true, access_expires_at: echeanceAccess(),
  })]],
  ["devices/atelier-03", [
    dossier("docuseal", docuseal.version, { status: "running", step: "base", step_status: "en_cours" }),
    dossier("dolibarr", dolibarr.version, { status: "interrupted", step: "application", step_status: "en_cours" }),
  ]],
  ["remote-hosts/1", [dossier("dolibarr", dolibarr.version, { ...succes, ...archives, address: "https://gestion.exemple.test" })]],
]);

export function programmerApplicationsDemo(cible: CibleApplication, id: string, saisies: SaisieApplication[]) {
  const cle = `${cible}/${id}`;
  cibles.set(cle, [...(cibles.get(cle) ?? []), ...saisies.map(({ application }) =>
    dossier(application, catalogueApplicationsDemo.find((app) => app.id === application)?.version ?? ""))]);
}

function trouver(id: number) {
  const app = [...cibles.values()].flat().find((item) => item.id === id);
  if (!app) throw new ErreurApi(404, "Application introuvable.");
  return app;
}

export const applicationsDemo: Pick<Source, "catalogueApplications" | "applications" | "installerApplication" | "commanderApplication" | "accesApplication" | "serveursExistants"> = {
  catalogueApplications: async () => ({ items: catalogueApplicationsDemo }),
  applications: async (cible, id) => ({
    items: (cibles.get(`${cible}/${id}`) ?? []).map((a) => ({ ...a })),
    ready: cible === "remote-hosts" ? id === "1" : ["atelier-01", "atelier-03"].includes(id),
  }),
  installerApplication: async (cible, id, saisie) => programmerApplicationsDemo(cible, id, [saisie]),
  commanderApplication: async (id, operation, confirm) => {
    const app = trouver(id);
    if ((operation === "restore" || operation === "remove") && confirm !== app.application) throw new ErreurApi(422, "Saisissez le nom de l’application.");
    if (operation === "retry") {
      Object.assign(app, { status: "pending", step: null, step_status: null, reason: null });
      return;
    }
    Object.assign(app, { operation, status: "success", step: null, step_status: null });
    if (operation === "backup") Object.assign(app, archives, { last_backup_at: new Date().toISOString() });
    if (operation === "update") app.version = catalogueApplicationsDemo.find((item) => item.id === app.application)?.version ?? app.version;
    if (operation === "reset-access") Object.assign(app, {
      initial_access_available: false, console_reset_available: true, access_expires_at: echeanceAccess(),
    });
    if (operation === "remove") app.address = null;
    if (operation === "restore") app.address ??= `https://${app.application}.exemple.test`;
  },
  accesApplication: async (id) => {
    const app = trouver(id);
    if ((!app.initial_access_available && !app.console_reset_available) || Date.parse(app.access_expires_at ?? "") <= Date.now()) {
      throw new ErreurApi(409, "Cet accès n’est plus disponible.");
    }
    app.initial_access_available = false;
    app.console_reset_available = false;
    app.access_expires_at = null;
    return { login: "exemple", password: "exemple-demonstration" };
  },
  serveursExistants: async () => ({ items: [{ id: 1, name: "Serveur de gestion", address: "192.0.2.40", state: "ready" }] }),
};
