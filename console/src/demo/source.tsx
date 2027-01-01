/** La source de la démonstration (`VITE_DEMO=1`) : les données de la maquette, sans aucun appel réseau. */
import { DropdownMenu, Tooltip } from "@cloudflare/kumo";
import { FlaskIcon } from "@phosphor-icons/react";
import { useSyncExternalStore } from "react";
import { ErreurApi } from "../api/client.ts";
import type { AffectationWindows, SystemeAppareil } from "../api/types.ts";
import { invalider } from "../api/signal.ts";
import { APPAREILS_AU_PLUS, type Source } from "../api/source.ts";
import { annoncer } from "../messages.ts";
import { aller, analyser } from "../route.ts";
import { preparerServiceDemo, retirerServiceDemo, systemeServiceDemo } from "./alpine.ts";
import { appareilsDemo, declarerDemo, historiqueDemo, listeDemo, modifierDemo, operationDemo, supprimerDemo } from "./appareils.ts";
import { MOI, SYSTEMES, notifications } from "./donnees.ts";
import { MODELES, optionsDemo, partitionDemo, verificationDemo } from "./installation.ts";
import {
  choixModelesDemo, creerModeleDemo, dupliquerModeleDemo, exporterModeleDemo, ficheModeleDemo, importerModeleDemo, modelesDemo,
  modifierModeleDemo, reglagesModeleDemo, reglerModeleDemo, resoudreModeleDemo, supprimerModeleDemo,
} from "./modeles.ts";
import {
  acmeDemo, certificatDemo, certificatImporteDemo, essaiDemo, majDemo, misesAJourDemo, portDemo, reglagesDemo, reglerDemo,
  reglerReseauDemo, reseauDemo, servicesDemo,
} from "./reglages.ts";
import { applicationsDemo, catalogueApplicationsDemo, programmerApplicationsDemo } from "./applications.ts";
import { ansibleDemo, approuverDemo, approuverVariablesDemo, coffreDemo, gitDemo, moduleDemo, secretDemo } from "./ansible.ts";
import {
  changerCompteDemo, comptesDemo, connexionDemo, creerCompteDemo, creerJetonDemo, jetonsDemo, journalDemo, renouvelerJetonDemo, revoquerJetonDemo,
} from "./comptes.ts";
import {
  accueilDemo, activiteDemo, annulerSuiviDemo, cloturerSuiviDemo, detailTacheDemo, relancerDemo, suiviDemo, tachesDemo,
} from "./suivi.ts";
import { utiliseKickstart } from "../systemes.ts";
import {
  activerDemo, annulerTelechargementDemo, automatiserDemo, bibliothequeDemo, catalogueDemo, choisirDemo, offresDemo, retirerMediaDemo, supprimerSystemeDemo, telechargerDemo, usagesDemo, usagesMediaDemo,
} from "./systemes.ts";
import { choisirStockageDemo, creationDemo, creerDossierDemo, dossiersDemo, stockageDemo } from "./stockage.ts";
import { partageIsoDemo } from "./partage-iso.ts";

type Parc = "exemple" | "vide";

const PARCS: { valeur: Parc; libelle: string }[] = [
  { valeur: "exemple", libelle: "Parc d’exemple" },
  { valeur: "vide", libelle: "Aucun appareil" },
];

let etat: { parc: Parc; traitementArrete: boolean } = { parc: "exemple", traitementArrete: false };
let lues = ["n3"];
const abonnes = new Set<() => void>();

function modifier(changement: Partial<typeof etat>) {
  etat = { ...etat, ...changement };
  abonnes.forEach((prevenir) => prevenir());
  invalider();
}

const abonner = (prevenir: () => void) => {
  abonnes.add(prevenir);
  return () => abonnes.delete(prevenir);
};

/** `?parc=vide` et `?service=arrete` dans l’adresse choisissent la situation montrée. */
function suivreAdresse() {
  const { parametres } = analyser(window.location.hash);
  const parc = parametres.get("parc");
  if ((parc === "vide" || parc === "exemple") && parc !== etat.parc) {
    lues = ["n3"];
    modifier({ parc });
  }
  if (parametres.get("service") === "arrete" && !etat.traitementArrete) modifier({ traitementArrete: true });
}

function Commandes() {
  const { parc, traitementArrete } = useSyncExternalStore(abonner, () => etat);
  return (
    <div className="ml-auto">
      <DropdownMenu>
        <Tooltip
          content="Cette commande n’existe que dans la maquette"
          render={
            <DropdownMenu.Trigger
              render={
                <button type="button" className="inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-md border border-dashed border-kumo-line px-2 text-xs text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
                  <FlaskIcon size={13} />
                  Maquette : {PARCS.find((p) => p.valeur === parc)?.libelle.toLowerCase()}
                </button>
              }
            />
          }
        />
        <DropdownMenu.Content className="min-w-64">
          <DropdownMenu.Group>
            <DropdownMenu.Label>Situation à montrer</DropdownMenu.Label>
            {PARCS.map((p) => (
              <DropdownMenu.Item key={p.valeur} selected={parc === p.valeur} onClick={() => { modifier({ parc: p.valeur }); aller("/"); }}>
                {p.libelle}
              </DropdownMenu.Item>
            ))}
          </DropdownMenu.Group>
          <DropdownMenu.Separator />
          <DropdownMenu.CheckboxItem checked={traitementArrete} onCheckedChange={(v) => modifier({ traitementArrete: v })}>
            Service de traitement arrêté
          </DropdownMenu.CheckboxItem>
        </DropdownMenu.Content>
      </DropdownMenu>
    </div>
  );
}

const tous = () => appareilsDemo(etat.parc === "vide");

const ETAT_CORRIGE = { discovered: "pret", installed: "installe", failed: "echec", unknown: "aInventorier" } as const;

function connu(id: string) {
  const appareil = tous().find((a) => a.id === id);
  if (!appareil) throw new ErreurApi(404, "Cet appareil n’existe pas.", "not_found");
  return appareil;
}

/** La vérification et l’envoi groupés doivent désigner les mêmes appareils par les mêmes nombres. */
const verifierDemo = (ids: string[]) => verificationDemo(ids.map((id) => ({ id, fiche: connu(id) })));

let windowsReserve: { id: string; affectation: NonNullable<AffectationWindows["assignment"]> } | null = null;

const programmerDemo = (id: string, systeme?: SystemeAppareil) =>
  modifierDemo(id, () => ({ display_state: "programmee", ...(systeme ? { planned_system: systeme } : {}),
    last_operation: { id: `op-install-${id}`, kind: "install", outcome: "pending", at: new Date().toISOString() } }));

export const source: Source = {
  moi: async () => MOI,
  notifications: async () => (etat.parc === "vide" ? [] : notifications()),
  lues: {
    lire: () => lues,
    marquer(cles) {
      lues = [...new Set([...lues, ...cles])];
    },
  },
  appareils: async (q) => listeDemo(tous(), { sort: "name", page: 1, per_page: APPAREILS_AU_PLUS, ...(q ? { q } : {}) }).devices,
  liste: async (requete) => listeDemo(tous(), requete),
  fiche: async (id) => connu(id),
  historique: async (id) => historiqueDemo(connu(id)),
  ajouterAppareil: async (nouveau) => {
    const cree = declarerDemo(tous(), nouveau);
    invalider();
    return cree;
  },
  changerReglages: async (id, { notes, boot_mode, local_boot_source }) =>
    modifierDemo(id, () => ({
      ...(notes === undefined ? {} : { notes: notes || null }),
      ...(boot_mode ? { boot_mode } : {}),
      ...(local_boot_source ? { local_boot_source } : {}),
    })),
  corrigerEtat: async (id, { status }) => modifierDemo(id, () => ({ display_state: ETAT_CORRIGE[status], pending_request: null })),
  supprimerAppareils: async (ids) => ({ deleted: supprimerDemo(ids), in_progress: 0, missing: 0 }),
  commander: async (id, commande) => {
    modifierDemo(id, () =>
      commande === "rescue-exit"
        ? { presence: null, pending_request: null }
        : {
            pending_request: { kind: commande, phase: "queued", job_id: null, cancellable: commande !== "rediscover" },
            ...(commande === "rescue" ? { presence: { kind: "rescue" as const } } : {}),
          });
    return { queued_for: commande === "rescue-exit" ? null : "server" };
  },
  annulerDemande: async (id) => modifierDemo(id, () => ({ pending_request: null })),
  identifier: async () => {},
  retirerReservation: async (id) => modifierDemo(id, () => ({ reservation: null })),
  testerDisques: async (id) => ({ action_id: operationDemo(id, "disktest") }),
  annulerTest: async (id) => modifierDemo(id, (a) => ({ display_state: a.system ? "installe" : "pret", last_operation: null })),
  effacerDisques: async (id) => ({ action_id: operationDemo(id, "wipe") }),
  ...applicationsDemo,
  optionsInstallation: async (id) => ({ ...optionsDemo(connu(id)), applications: catalogueApplicationsDemo }),
  affectationWindows: async (id) => ({ assignment: windowsReserve?.id === id ? windowsReserve.affectation : null }),
  retirerWindows: async () => {
    windowsReserve = null;
  },
  installer: async (id, { systeme, corps }) => {
    if (systeme !== "windows") {
      programmerApplicationsDemo("devices", id, corps.applications ?? []);
      const image = systeme === "linux" ? optionsDemo(connu(id)).linux?.images.find((i) => i.id === corps.image) : undefined;
      return programmerDemo(id, image && { family: image.family, version: image.version, installed_at: null });
    }
    const label = optionsDemo(connu(id)).windows?.models.find((m) => m.id === corps.preset)?.label ?? "Windows";
    windowsReserve = { id, affectation: { label, unattended: corps.setup_mode === "unattended", playbook: null, served: false, applied: false, first_boot: false, expires_at: new Date(Date.now() + 3_600_000).toISOString() } };
  },
  verifierPartition: async (id, demande) => partitionDemo(connu(id), demande),
  partitionner: async (id, demande) => {
    programmerApplicationsDemo("devices", id, demande.applications ?? []);
    const image = optionsDemo(connu(id)).linux?.images.find((i) => i.id === demande.image);
    return programmerDemo(id, image && { family: image.family, version: image.version, installed_at: null });
  },
  modelePropose: async (id) => {
    if (connu(id).system?.family !== "debian") throw new ErreurApi(409, "Aucune installation Debian de cet appareil à enregistrer.", "refused");
    return { series: "trixie", layout: "Disque entier", account: "admin", network: "Automatique (DHCP)", playbook: null, playbook_dropped: false, settings: false, admin_user_pubkeys: "" };
  },
  enregistrerModele: async (_id, { name }) => creerModeleDemo({ name }),
  modelesGroupes: async () => ({ models: MODELES.map(({ id, name, series, version }) => ({ id, name, series, version })) }),
  verifierGroupee: async ({ machine_ids }) => verifierDemo(machine_ids),
  installerGroupee: async ({ machine_ids }) => {
    const { targets } = verifierDemo(machine_ids);
    const results = targets.map((t) => {
      const appareil = machine_ids[t.id]!;
      if (t.state !== "ready") return { id: t.id, ok: false, reason: t.reasons.join(" ") };
      programmerDemo(appareil);
      return { id: t.id, ok: true };
    });
    return { results, started_count: 0 };
  },
  accueil: async () => accueilDemo(etat.parc === "vide", etat.traitementArrete),
  activite: async (requete) => activiteDemo(tous(), requete),
  suivi: async (action) => suiviDemo(tous(), action),
  annulerSuivi: async (action) => annulerSuiviDemo(tous(), action),
  cloturerSuivi: async (action) => cloturerSuiviDemo(tous(), action),
  telechargerJournal: (action, journal) => {
    const appareil = tous().find((a) => a.last_operation?.id === action);
    if (journal === "install" && appareil?.last_operation?.outcome === "failed" && utiliseKickstart(appareil.planned_system?.family ?? "")) {
      const url = URL.createObjectURL(new Blob(["[packaging.log]\nERROR Dépôt d’installation injoignable.\n"], { type: "text/plain" }));
      const lien = document.createElement("a");
      lien.href = url;
      lien.download = "journal-installation-exemple.txt";
      lien.click();
      window.setTimeout(() => URL.revokeObjectURL(url), 1000);
    } else {
      annoncer("Maquette", "Le journal serait téléchargé.", "info");
    }
  },
  taches: async (requete) => tachesDemo(requete, etat.traitementArrete),
  tache: async (id) => creationDemo(id) ?? detailTacheDemo(id),
  relancerTache: async (id) => {
    relancerDemo(id);
    invalider();
  },
  telechargerReleve: () => annoncer("Maquette", "Le relevé complet serait téléchargé (JSON).", "info"),
  systemes: async () => (etat.parc === "vide" ? SYSTEMES.slice(0, 1) : SYSTEMES),
  bibliotheque: async () => bibliothequeDemo(etat.parc === "vide"),
  usagesSysteme: async (id) => usagesDemo(id),
  activerSysteme: async (id, enabled) => activerDemo(id, enabled),
  telechargerSysteme: async (id) => telechargerDemo(id),
  annulerTelechargement: async (id) => annulerTelechargementDemo(id),
  supprimerSysteme: async (id) => supprimerSystemeDemo(id),
  usagesMedia: async (cle) => usagesMediaDemo(cle),
  retirerMedia: async (cle) => retirerMediaDemo(cle),
  systemeService: async () => systemeServiceDemo(),
  preparerService: async () => preparerServiceDemo(),
  retirerService: async () => retirerServiceDemo(),
  catalogue: async () => catalogueDemo(),
  choisirImages: async (valeurs) => choisirDemo(valeurs),
  actualiserCatalogue: async () => {},
  automatiserCatalogue: async (reglage) => automatiserDemo(reglage),
  importerMedia: async () => {},
  envoyerMedia: async (_fichier, _champs, progression) => progression(1),
  offresMedias: async () => offresDemo(),
  telechargerRedHat: async () => {},
  telechargerEvaluation: async () => {},
  stockage: async () => stockageDemo(),
  choisirStockage: async (directory) => choisirStockageDemo(directory),
  dossiers: async (chemin) => dossiersDemo(chemin),
  creerDossier: async (parent, nom) => creerDossierDemo(parent, nom),
  modeles: async () => modelesDemo(etat.parc === "vide"),
  dupliquerModele: async (id, nom) => {
    dupliquerModeleDemo(id, nom);
    invalider();
  },
  supprimerModele: async (id) => {
    supprimerModeleDemo(id);
    invalider();
  },
  choixModeles: async () => choixModelesDemo(),
  ficheModele: async (id) => ficheModeleDemo(id),
  creerModele: async (saisie) => creerModeleDemo(saisie),
  modifierModele: async (id, saisie) => modifierModeleDemo(id, saisie),
  reglagesModele: async (id) => reglagesModeleDemo(id),
  reglerModele: async (id, champs) => reglerModeleDemo(id, champs),
  exporterModele: async (id) => exporterModeleDemo(id),
  importerModele: async (preset) => importerModeleDemo(preset),
  synchroniserModeles: async () => ({ job_id: "1" }),
  publierModele: async () => ({ job_id: "1" }),
  resoudreModele: async (id) => {
    const tache = resoudreModeleDemo(id);
    invalider();
    return tache;
  },
  reglages: async () => reglagesDemo(),
  partageIso: partageIsoDemo,
  services: async () => servicesDemo(etat.traitementArrete),
  reglerDecouverte: async (r) => reglerDemo({
    ...(r.boot_protocol ? { boot_protocol: r.boot_protocol } : {}),
    ...(r.wait_minutes ? { discovery_wait_minutes: r.wait_minutes } : {}),
  }),
  reglerDns: async (dns) => reglerDemo({ dns }),
  reglerIpxe: async (ipxe) => {
    reglerDemo({ ipxe });
    return { job_ids: ["1"] };
  },
  reglerSession: async (idle_minutes) => reglerDemo({ session: { ...reglagesDemo().session, idle_minutes } }),
  reseau: async () => reseauDemo(),
  reglerReseau: async (saisie) => {
    reglerReseauDemo(saisie);
    return { job_ids: ["1"] };
  },
  appliquerReseau: async () => ({ job_ids: ["1"] }),
  reconstruireChargeur: async () => ({ job_ids: ["1"] }),
  renouvelerCle: async () => ({ job_ids: ["1", "2"] }),
  certificat: async () => certificatDemo(),
  importerCertificat: async () => certificatImporteDemo(true),
  retirerCertificat: async () => certificatImporteDemo(false),
  reglerAcme: async (saisie) => acmeDemo(saisie),
  portConsole: async () => portDemo(),
  essayerPort: async (port) => essaiDemo(port),
  annulerEssai: async () => essaiDemo(null),
  verifierMisesAJour: async () => {},
  misesAJour: async () => misesAJourDemo(),
  rechercherMisesAJour: async () => majDemo({ checked_at: Math.floor(Date.now() / 1000) }),
  installerMisesAJour: async () => majDemo({ phase: "installed", available: false, candidates: {} }),
  redemarrerServeur: async () => majDemo({ reboot_required: false }),
  choisirCanal: async (channel) => majDemo({ channel }),
  rechercheAutomatique: async (auto_check) => majDemo({ auto_check }),
  effacerInventaire: async () => {
    modifier({ parc: "vide" });
    return { job_ids: ["1"] };
  },
  reinitialiser: async () => annoncer("Maquette", "La réinitialisation n’est pas simulée.", "info"),
  ansible: async () => ansibleDemo(),
  reglerGit: async (saisie) => gitDemo(saisie),
  reglerModuleAnsible: async (saisie) => moduleDemo(saisie),
  nouveauSecretWebhook: async () => {
    secretDemo();
    return { secret: "exemple-de-secret-de-demonstration" };
  },
  approuverSources: async (playbook) => approuverDemo(playbook),
  approuverVariables: async (digest) => approuverVariablesDemo(digest),
  deverrouillerCoffre: async () => coffreDemo(),
  installerModuleAnsible: async () => undefined,
  commandeAnsible: async () => ({ job_id: "1", action_id: null }),
  redeploiementAutomatique: async (id, auto_deploy) => {
    modifierDemo(id, (a) => (a.ansible ? { ansible: { ...a.ansible, auto_deploy } } : {}));
  },
  connexion: async () => connexionDemo(),
  changerMotDePasse: async () => ({ signed_out: false }),
  jetons: async (tous) => jetonsDemo(tous),
  creerJeton: async (saisie) => creerJetonDemo(saisie),
  renouvelerJeton: async (id, rights) => renouvelerJetonDemo(id, rights),
  revoquerJeton: async (id) => revoquerJetonDemo(id),
  comptes: async () => comptesDemo(),
  creerCompte: async (saisie) => creerCompteDemo(saisie),
  changerCompte: async (id, changement) => changerCompteDemo(id, changement),
  activerComptes: async () => undefined,
  creerGroupe: async () => undefined,
  changerGroupe: async () => undefined,
  retirerGroupe: async () => undefined,
  journalAcces: async () => journalDemo(),
  deconnecter: () => annoncer("Maquette", "La déconnexion n’est pas simulée.", "info"),
  demarrer() {
    suivreAdresse();
    window.addEventListener("hashchange", suivreAdresse);
  },
  Commandes,
};
