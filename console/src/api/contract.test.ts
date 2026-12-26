import ts from "typescript";
import { expect, test } from "vitest";

/** Le type que chaque exemple de `console/contract/` doit respecter. Le moteur compare les siens aux mêmes fichiers. */
const CONTRATS: Record<string, string> = {
  "action-cancel.json": "AnnulationSuivi",
  "action-close.json": "ClotureSuivi",
  "access-events.json": "JournalAcces",
  "accounts.json": "Comptes",
  "action.json": "SuiviAction",
  "activity.json": "ListeActivite",
  "ansible-secret.json": "SecretWebhook",
  "bulk-install.json": "ResultatGroupe",
  "bulk-models.json": "ModelesGroupes",
  "bulk-preflight.json": "VerificationGroupee",
  "catalog.json": "Catalogue",
  "device-ansible.json": "TacheAnsible",
  "device-command.json": "DemandeAcceptee",
  "device-history.json": "HistoriqueAppareil",
  "device-operation.json": "OperationCreee",
  "device-settings-request.json": "ReglagesAppareil",
  "device-status-request.json": "CorrectionEtat",
  "device.json": "FicheAppareil",
  "devices-delete-request.json": "SuppressionAppareils",
  "devices-delete.json": "AppareilsSupprimes",
  "devices.json": "ListeAppareils",
  "disktest-request.json": "TestDisques",
  "home.json": "Accueil",
  "install-debian-request.json": "InstallationDebian",
  "install-options.json": "OptionsInstallation",
  "job.json": "DetailTache",
  "jobs.json": "ListeTaches",
  "me.json": "Me",
  "media-offers.json": "OffresMedias",
  "model-proposal.json": "ModelePropose",
  "notifications.json": "Notifications",
  "partition-request.json": "ConfirmationPartition",
  "partition-review.json": "VerificationPartition",
  "password-change.json": "MotDePasseChange",
  "preset-deployment.json": "ReglagesDebian",
  "preset-options.json": "ChoixModeles",
  "preset.json": "FicheModele",
  "presets.json": "Modeles",
  "settings-ansible.json": "ReglagesAnsible",
  "settings-certificate.json": "CertificatConsole",
  "settings-jobs.json": "TachesLancees",
  "settings-network.json": "ReseauPxe",
  "settings-port.json": "PortConsole",
  "settings-services.json": "ServicesServeur",
  "settings.json": "ReglagesGeneraux",
  "sign-in.json": "MoyensDeConnexion",
  "storage-creation.json": "DossierDemande",
  "storage-folders.json": "Dossiers",
  "storage.json": "Stockage",
  "systems.json": "Systemes",
  "token-secret.json": "SecretJeton",
  "tokens.json": "Jetons",
  "windows-assignment.json": "AffectationWindows",
  "wipe-request.json": "Effacement",
};

const ICI = decodeURIComponent(new URL(".", import.meta.url).pathname);
const DOSSIER = `${ICI}../../contract`;
const OPTIONS: ts.CompilerOptions = {
  strict: true,
  noEmit: true,
  skipLibCheck: true,
  allowImportingTsExtensions: true,
  target: ts.ScriptTarget.ES2023,
  module: ts.ModuleKind.ESNext,
  moduleResolution: ts.ModuleResolutionKind.Bundler,
  types: [],
};

const lire = (nom: string) => ts.sys.readFile(`${DOSSIER}/${nom}`) ?? "";

/**
 * Les erreurs du compilateur pour chaque exemple. Le JSON est posé tel quel dans le code : importé, il perdrait
 * le contrôle des propriétés en trop et des valeurs permises.
 */
function ecarts(exemples: { type: string; json: string }[]): string[][] {
  const sources = new Map(
    exemples.map(({ type, json }, rang) => [
      `${ICI}exemple-${rang}.ts`,
      `import type { ${type} } from "./types.ts";\nexport const exemple: ${type} = ${json};\n`,
    ]),
  );
  const hote = ts.createCompilerHost(OPTIONS);
  const lireSource = hote.getSourceFile;
  hote.getSourceFile = (nom, ...suite) => {
    const source = sources.get(nom);
    return source === undefined ? lireSource(nom, ...suite) : ts.createSourceFile(nom, source, ts.ScriptTarget.ES2023);
  };
  const programme = ts.createProgram([...sources.keys()], OPTIONS, hote);
  return [...sources.keys()].map((nom) =>
    ts
      .getPreEmitDiagnostics(programme, programme.getSourceFile(nom))
      .map((ecart) => ts.flattenDiagnosticMessageText(ecart.messageText, "\n")),
  );
}

test("chaque_exemple_a_son_type", () => {
  const fichiers = ts.sys.readDirectory(DOSSIER, [".json"]).map((chemin) => chemin.slice(chemin.lastIndexOf("/") + 1));
  expect(fichiers.sort()).toEqual(Object.keys(CONTRATS).sort());
});

test("les_exemples_respectent_les_types", () => {
  const noms = Object.keys(CONTRATS);
  const trouves = ecarts(noms.map((nom) => ({ type: CONTRATS[nom] as string, json: lire(nom) })));
  expect(Object.fromEntries(noms.map((nom, rang) => [nom, trouves[rang]]))).toEqual(Object.fromEntries(noms.map((nom) => [nom, []])));
});

test("un_exemple_faux_est_refuse", () => {
  const casser = (modifier: (liste: any) => void) => {
    const liste = JSON.parse(lire("devices.json"));
    modifier(liste);
    return { type: "ListeAppareils", json: JSON.stringify(liste) };
  };
  const trouves = ecarts([
    casser((liste) => (liste.devices[0].inconnue = true)),
    casser((liste) => (liste.devices[0].display_state = "perdu")),
    casser((liste) => (liste.devices[1].presence.kind = "offline")),
    casser((liste) => delete liste.counts.failed),
    casser((liste) => (liste.total = "3")),
  ]);
  for (const ecart of trouves) expect(ecart).toHaveLength(1);
});
