/** Les applications installées, tous serveurs confondus. */
import { source } from "@donnees";
import { Banner, Button, InputGroup, LayerCard, Select, Table } from "@cloudflare/kumo";
import { ArrowRightIcon, CaretRightIcon, MagnifyingGlassIcon, StackSimpleIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { ApplicationServeur, LectureCatalogue } from "../api/types.ts";
import { Cadre, EnTete, Page } from "../composants.tsx";
import { Attente } from "../reglages/communs.tsx";
import { lien } from "../route.ts";
import { dateListe, depuis } from "../temps.ts";
import { BadgeApplication } from "./pieces-application.tsx";
import { ORDRE, avancement, etapesDe, etatDe, retourDe, type EtatApplication } from "./suivi-application.ts";

const FILTRES: Record<string, { libelle: string; etats: EtatApplication[] | null }> = {
  toutes: { libelle: "Tous les états", etats: null },
  traiter: { libelle: "À traiter", etats: ["arretee", "interrompue", "echec"] },
  nouvelle: { libelle: "Nouvelle version", etats: ["nouvelle", "cours"] },
  figee: { libelle: "Version conservée", etats: ["figee"] },
  ajour: { libelle: "À jour", etats: ["ajour"] },
};
const simplifier = (t: string) => t.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");

export function ApplicationsInstallees() {
  const { donnees, erreur } = useLecture(source.applicationsInstallees, 5000);
  const [recherche, setRecherche] = useState("");
  const [filtre, setFiltre] = useState("toutes");
  const etats = FILTRES[filtre]?.etats;
  const toutes = donnees?.items ?? [];
  const lignes = toutes
    .filter((app) => (!etats || etats.includes(etatDe(app))) && simplifier(`${app.name} ${app.host.name} ${app.version}`).includes(simplifier(recherche.trim())))
    .sort((a, b) => ORDRE.indexOf(etatDe(a)) - ORDRE.indexOf(etatDe(b)) || a.name.localeCompare(b.name, "fr") || a.host.name.localeCompare(b.host.name, "fr"));

  return (
    <Page className="@container">
      <EnTete titre="Applications" />
      {erreur && donnees && <Banner className="mb-4" variant="alert" title="La liste n’a pas pu être actualisée" description={erreur.message} action={<Button size="sm" variant="secondary" onClick={invalider}>Réessayer</Button>} />}
      {donnees && toutes.length > 0 && <CatalogueRefuse catalogue={donnees.catalogue} />}
      {!donnees ? <><Attente erreur={erreur} />{erreur && <Button variant="secondary" onClick={invalider}>Réessayer</Button>}</> : toutes.length === 0 ? <Vide /> : (
        <>
          <div className="mb-3 flex flex-wrap gap-2">
            <InputGroup className="w-full sm:w-72"><InputGroup.Addon><MagnifyingGlassIcon size={16} /></InputGroup.Addon><InputGroup.Input aria-label="Rechercher une application ou un serveur" placeholder="Application ou serveur" value={recherche} onChange={(e) => setRecherche(e.target.value)} /></InputGroup>
            <div className="max-sm:w-full"><Select aria-label="État" className="w-full sm:w-56" value={filtre} onValueChange={(v) => setFiltre(String(v))} items={Object.fromEntries(Object.entries(FILTRES).map(([k, f]) => [k, f.libelle]))} /></div>
          </div>
          <LayerCard>
            <LayerCard.Primary className="gap-0 overflow-hidden p-0">
              {lignes.length === 0 ? <p className="m-0 px-4 py-10 text-center text-base text-kumo-subtle">Aucune application ne correspond.</p> : (
                <>
                  <div className="@max-[860px]:hidden">
                    <Table className="tableau">
                      <Table.Header variant="compact"><Table.Row>
                        <Table.Head>Application</Table.Head><Table.Head>Serveur</Table.Head><Table.Head>Version</Table.Head><Table.Head>État</Table.Head><Table.Head><span className="sr-only">Ouvrir</span></Table.Head>
                      </Table.Row></Table.Header>
                      <Table.Body>{lignes.map((app) => <LigneTableau key={app.id} app={app} />)}</Table.Body>
                    </Table>
                  </div>
                  <ul className="m-0 list-none p-0 @min-[860px]:hidden">{lignes.map((app) => <LigneMobile key={app.id} app={app} />)}</ul>
                </>
              )}
            </LayerCard.Primary>
            <LayerCard.Secondary className="chiffres min-h-[44px] py-3 text-sm font-normal text-kumo-subtle">
              {lignes.length === toutes.length ? `${toutes.length} installation${toutes.length > 1 ? "s" : ""}` : `${lignes.length} sur ${toutes.length} installation${toutes.length > 1 ? "s" : ""}`}
            </LayerCard.Secondary>
          </LayerCard>
        </>
      )}
    </Page>
  );
}

export function CatalogueRefuse({ catalogue }: { catalogue: LectureCatalogue }) {
  if (!catalogue.refused_at) return null;
  return <Banner className="mb-4" variant="alert" title="Le nouveau catalogue a été refusé"
    description={`Sa signature ou son contenu n’a pas pu être vérifié. ${catalogue.read_at ? `Le catalogue lu ${dateListe(catalogue.read_at).replace(/^(?=\d)/, "le ")} reste utilisé.` : "Le catalogue installé reste utilisé."} Les applications continuent de fonctionner.`} />;
}

/** La précision utile sous l’état : l’étape en cours, ou ce qui attend. */
function precision(app: ApplicationServeur): string | undefined {
  const etat = etatDe(app);
  if (etat === "cours") {
    if (app.status === "pending") return "En attente de démarrage";
    if (retourDe(app.steps)) return "L’état précédent est remis";
    const etapes = etapesDe(app.operation, app.target_version ?? app.version);
    const rang = Math.min(avancement(app.operation, app.steps), 3);
    return etapes && `Étape ${rang + 1} sur ${etapes.length} : ${etapes[rang]!.nom.toLowerCase()}`;
  }
  if (etat === "nouvelle") return "À lancer à la main";
  if (etat === "arretee") return "Le retour arrière a échoué";
  if (etat === "echec" || etat === "interrompue") return app.ended_at ? depuis(app.ended_at).replace(/^./, (c) => c.toUpperCase()) : undefined;
  return undefined;
}

function Numero({ app }: { app: ApplicationServeur }) {
  const etat = etatDe(app);
  const vers = etat === "cours" ? app.target_version : etat === "ajour" ? null : app.available?.version;
  return (
    <span className="chiffres inline-flex items-center gap-1.5 whitespace-nowrap">
      {app.version}{vers && vers !== app.version && <><ArrowRightIcon size={12} className="text-kumo-subtle" aria-label="vers" /><span className="text-kumo-subtle">{vers}</span></>}
    </span>
  );
}

function LigneTableau({ app }: { app: ApplicationServeur }) {
  const plus = precision(app);
  return (
    <Table.Row className="relative">
      <Table.Cell><a href={lien(`/applications/${app.id}`)} className="rounded font-medium text-kumo-default no-underline after:absolute after:inset-0 hover:underline focus-visible:outline-none focus-visible:after:ring-2 focus-visible:after:ring-kumo-brand focus-visible:after:ring-inset">{app.name}<span className="sr-only"> sur {app.host.name}</span></a></Table.Cell>
      <Table.Cell><span className="break-all">{app.host.name}</span></Table.Cell>
      <Table.Cell><Numero app={app} /></Table.Cell>
      <Table.Cell><BadgeApplication app={app} />{plus && <span className="mt-1 block text-sm text-kumo-subtle">{plus}</span>}</Table.Cell>
      <Table.Cell className="w-8 text-right"><CaretRightIcon size={14} className="inline text-kumo-subtle" aria-hidden /></Table.Cell>
    </Table.Row>
  );
}

function LigneMobile({ app }: { app: ApplicationServeur }) {
  const plus = precision(app);
  return (
    <li className="border-t border-kumo-hairline first:border-t-0">
      <a href={lien(`/applications/${app.id}`)} className="flex items-center gap-3 px-4 py-3.5 text-kumo-default no-underline hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset">
        <span className="min-w-0 flex-1">
          <span className="block text-base font-medium">{app.name}</span>
          <span className="mt-0.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-kumo-subtle"><span className="break-all">{app.host.name}</span><Numero app={app} /></span>
          <span className="mt-2 flex flex-wrap items-center gap-x-2.5 gap-y-1"><BadgeApplication app={app} />{plus && <span className="text-sm text-kumo-subtle">{plus}</span>}</span>
        </span>
        <CaretRightIcon size={14} className="shrink-0 text-kumo-subtle" aria-hidden />
      </a>
    </li>
  );
}

function Vide() {
  return (
    <LayerCard><LayerCard.Primary className="items-center gap-2 px-6 py-14 text-center">
      <Cadre><StackSimpleIcon size={18} /></Cadre>
      <h2 className="m-0 mt-2 text-lg font-medium">Aucune application installée</h2>
      <p className="m-0 max-w-md text-base text-pretty text-kumo-subtle">Installez une application du catalogue depuis la fiche d’un appareil ou d’un serveur existant.</p>
    </LayerCard.Primary></LayerCard>
  );
}
