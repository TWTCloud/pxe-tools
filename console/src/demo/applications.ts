import nextcloud from "../../../modules/applications/catalogue/nextcloud/application.json";
import dolibarr from "../../../modules/applications/catalogue/dolibarr/application.json";
import docuseal from "../../../modules/applications/catalogue/docuseal/application.json";
import paperless from "../../../modules/applications/catalogue/paperless-ngx/application.json";
import umami from "../../../modules/applications/catalogue/umami/application.json";
import { ErreurApi } from "../api/client.ts";
import type { Source } from "../api/source.ts";
import type { ApplicationCatalogue, ApplicationInstallee, ApplicationServeur, CibleApplication, EvenementApplication, SaisieApplication, VersionProposee } from "../api/types.ts";

const MANIFESTES = [nextcloud, dolibarr, docuseal, paperless, umami];
export const catalogueApplicationsDemo = [nextcloud, dolibarr, docuseal].map(({ id, name, description, version, fields, field_groups, recommended }) =>
  ({ id, name, description, version, fields, field_groups, recommended }) as ApplicationCatalogue);

let prochain = 1;
const dossier = (application: string, version: string, exemple: Partial<ApplicationInstallee> = {}): ApplicationInstallee => ({
  id: prochain++, application, name: MANIFESTES.find((app) => app.id === application)?.name ?? application, version, address: null, operation: "install", status: "pending",
  step: null, step_status: null, reason: null, last_backup: null, last_backup_at: null,
  target_version: null, kept: false, steps: [], ended_at: null, ...exemple,
});
const succes = { status: "success", step: "controle", step_status: "ok" } as const;
const echeanceAccess = () => new Date(Date.now() + 24 * 60 * 60_000).toISOString();
const archives = { last_backup: "/var/lib/pxe-tools-applications/backups/exemple.tar", last_backup_at: "2026-12-27T15:00:00Z" };
const ilYA = (minutes: number) => Math.floor(Date.now() / 1000) - minutes * 60;
const cibles = new Map<string, ApplicationInstallee[]>([
  ["devices/atelier-01", [dossier("nextcloud", nextcloud.previous_version, {
    ...succes, ...archives, address: "https://fichiers.exemple.test",
    initial_access_available: true, access_expires_at: echeanceAccess(),
  })]],
  ["devices/atelier-03", [
    dossier("docuseal", docuseal.version, { status: "running", step: "application", step_status: "en_cours", steps: [["machine", "ok", ilYA(2)], ["base", "ok", ilYA(1)], ["application", "en_cours", ilYA(1)]] }),
    dossier("dolibarr", dolibarr.version, { status: "interrupted", step: "application", step_status: "en_cours" }),
  ]],
  ["remote-hosts/1", [dossier("dolibarr", dolibarr.version, { ...succes, ...archives, address: "https://gestion.exemple.test" }),
    dossier("umami", umami.previous_version, {
      ...archives, operation: "update", status: "failed", step: "retour", step_status: "ok", address: "https://mesure.exemple.test", target_version: umami.version,
      reason: "L’application n’a pas répondu au contrôle.", ended_at: new Date(ilYA(25) * 1000).toISOString(),
      steps: [["machine", "ok", ilYA(31)], ["base", "sauvegardee", ilYA(30)], ["application", "sauvegardee", ilYA(30)], ["application", "demarree", ilYA(28)],
        ["controle", "en_cours", ilYA(28)], ["controle", "echec", ilYA(26)], ["retour", "en_cours", ilYA(26)], ["retour", "ok", ilYA(25)]],
    }),
    dossier("paperless-ngx", paperless.previous_version, { ...succes, ...archives, address: "https://documents.exemple.test", kept: true }),
  ]],
]);

const evenement = (id: number, plus: Partial<EvenementApplication>): EvenementApplication => ({
  id, operation: "install", status: "success", from_version: null, to_version: null, recovery: null, actor: "admin", started_at: null, ended_at: "2026-12-12T09:30:00Z", ...plus,
});
const historiques = new Map<number, EvenementApplication[]>();

function historique(app: ApplicationInstallee) {
  const connu = historiques.get(app.id);
  if (connu) return connu;
  const debut = app.status === "success" || app.ended_at ? [evenement(1, { to_version: app.version })] : [];
  if (app.status === "failed") debut.unshift(evenement(2, { operation: app.operation, status: "failed", from_version: app.version, to_version: app.target_version, recovery: "ok", ended_at: app.ended_at! }));
  historiques.set(app.id, debut);
  return debut;
}
const noter = (app: ApplicationInstallee, plus: Partial<EvenementApplication>) =>
  historique(app).unshift(evenement(historique(app).length + 1, { to_version: app.version, ended_at: new Date().toISOString(), ...plus }));

const fiches = (application: string) => MANIFESTES.find((app) => app.id === application);
const fiche = (application: string, version: string) =>
  (fiches(application)?.releases as Record<string, { published: string; data_compatible_from?: string; notes: VersionProposee["notes"] }> | undefined)?.[version];

function proposee(app: ApplicationInstallee): VersionProposee | null {
  const version = fiches(app.application)?.version;
  if (!app.address || !version || version === app.version) return null;
  const neuve = fiche(app.application, version);
  return { version, published_at: neuve?.published ?? null, notes: neuve?.notes ?? null, changes_data: neuve?.data_compatible_from !== app.version };
}

const surServeur = (cle: string, app: ApplicationInstallee): ApplicationServeur => {
  const [kind, id] = cle.split("/") as [CibleApplication, string];
  return { ...app, host: { kind, id, name: kind === "devices" ? id : "Serveur de gestion" }, available: proposee(app) };
};
const CATALOGUE_LU = { read_at: new Date(ilYA(190) * 1000).toISOString(), refused_at: null };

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

export const applicationsDemo: Pick<Source, "catalogueApplications" | "applications" | "installerApplication" | "applicationsInstallees" | "application" | "commanderApplication" | "garderVersion" | "accesApplication" | "serveursExistants"> = {
  catalogueApplications: async () => ({ items: catalogueApplicationsDemo }),
  applications: async (cible, id) => ({
    items: (cibles.get(`${cible}/${id}`) ?? []).map((a) => ({ ...a })),
    ready: cible === "remote-hosts" ? id === "1" : ["atelier-01", "atelier-03"].includes(id),
  }),
  installerApplication: async (cible, id, saisie) => programmerApplicationsDemo(cible, id, [saisie]),
  applicationsInstallees: async () => ({
    items: [...cibles].flatMap(([cle, apps]) => apps.map((app) => surServeur(cle, app))), catalogue: CATALOGUE_LU,
  }),
  application: async (id) => {
    const app = trouver(Number(id));
    const [cle] = [...cibles].find(([, apps]) => apps.includes(app))!;
    const passe = historique(app);
    const quittee = passe.find((e) => e.status === "success" && e.from_version && e.to_version === app.version);
    const avant = quittee?.from_version;
    return {
      ...surServeur(cle, app), ready: true, catalogue: CATALOGUE_LU, history: passe,
      release: { published_at: fiche(app.application, app.version)?.published ?? null, digest: null },
      previous: avant ? [{ version: avant, backup_at: quittee.ended_at, keeps_data: fiche(app.application, app.version)?.data_compatible_from === avant }] : [],
    };
  },
  garderVersion: async (id, kept) => {
    const app = trouver(id);
    app.kept = kept;
    noter(app, { operation: kept ? "keep" : "release" });
  },
  commanderApplication: async (id, operation, { confirm, version } = {}) => {
    const app = trouver(id);
    if ((operation === "restore" || operation === "remove") && confirm !== app.application) throw new ErreurApi(422, "Saisissez le nom de l’application.");
    if (operation === "retry") {
      Object.assign(app, { status: "pending", step: null, step_status: null, reason: null });
      return;
    }
    const from_version = app.version;
    Object.assign(app, { operation, status: "success", step: null, step_status: null, steps: [], target_version: null });
    if (operation === "backup") Object.assign(app, archives, { last_backup_at: new Date().toISOString() });
    if (operation === "update") app.version = fiches(app.application)?.version ?? app.version;
    if (operation === "rollback") app.version = version ?? app.version;
    noter(app, { operation, from_version });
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
