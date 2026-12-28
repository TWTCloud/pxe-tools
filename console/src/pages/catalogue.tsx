/** Le catalogue : télécharger un système libre, ou donner à TWT Deploy un fichier Windows ou Red Hat. */
import { source } from "@donnees";
import { Banner, Button, Checkbox, Collapsible, LayerCard, Loader, Select, cn } from "@cloudflare/kumo";
import {
  ArrowClockwiseIcon, CaretRightIcon, CheckCircleIcon, DownloadSimpleIcon, ListChecksIcon, PlusIcon,
} from "@phosphor-icons/react";
import { useState } from "react";
import { useLecture } from "../api/lecture.ts";
import { familleImage, nomProcesseur } from "../api/systemes-prets.ts";
import type { CaseCatalogue, Catalogue as DonneesCatalogue, FamilleCatalogue, VersionCatalogue } from "../api/types.ts";
import { Cadre, EnTete, LogoFamille, Page } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { aller, useRoute } from "../route.ts";
import { estProxmox, famille } from "../systemes.ts";
import { FenetreMedia, type Editeur } from "./media.tsx";

/** `null` hors de la sélection multiple. */
type Selection = { valeurs: string[]; basculer: (valeur: string) => void } | null;

export function Catalogue() {
  const moi = useMoi();
  const modifiable = peut(moi, "images.write");
  const [actif, setActif] = useState(false);
  const { donnees, erreur } = useLecture(source.catalogue, actif ? 4000 : undefined);
  const enCours = donnees ? catalogueEnMouvement(donnees) : actif;
  if (enCours !== actif) setActif(enCours);
  const [processeur, setProcesseur] = useState<"amd64" | "arm64">("amd64");
  const [choisies, setChoisies] = useState<string[] | null>(null);
  // Une tâche Red Hat en échec renvoie ici : la fenêtre s’ouvre aussitôt.
  const media = useRoute().parametres.get("media");
  const demande = media === "rhel" || media === "sles" ? media : null;
  const [editeur, setEditeur] = useState<Editeur | null>(demande);
  const fermerEditeur = () => {
    setEditeur(null);
    if (demande) aller("/systemes/catalogue");
  };

  const selection: Selection = choisies && {
    valeurs: choisies,
    basculer: (v) => setChoisies((l) => (l?.includes(v) ? l.filter((x) => x !== v) : [...(l ?? []), v])),
  };
  const telecharger = (valeurs: string[]) =>
    executer(source.choisirImages(valeurs), valeurs.length > 1 ? `${valeurs.length} téléchargements demandés` : "Téléchargement demandé", "Vous pouvez quitter cette page.");

  return (
    <Page className="max-w-[1000px]">
      <EnTete
        titre="Catalogue"
        texte="Choisissez un système : TWT Deploy le télécharge chez son éditeur et le garde sur ce serveur."
        actions={(
          <>
            <div>
              <Select aria-label="Processeur des appareils" className="max-sm:w-full" value={processeur} onValueChange={(v) => { setProcesseur(v as "amd64" | "arm64"); if (choisies) setChoisies([]); }} items={{ amd64: nomProcesseur("amd64"), arm64: nomProcesseur("arm64") }} />
            </div>
            {modifiable && <Button variant="secondary" icon={ArrowClockwiseIcon} disabled={donnees?.refresh.running ?? false} onClick={() => void executer(source.actualiserCatalogue(), "Recherche des nouvelles versions demandée")}>Actualiser</Button>}
          </>
        )}
      />
      {erreur && <Banner className="mb-4" variant="error" title="Le catalogue n’a pas pu être lu" description={erreur.message} />}
      {donnees?.refresh.failed && <Banner className="mb-4" variant="alert" title="La dernière recherche de versions a échoué" description="Les versions connues restent affichées." />}
      {donnees?.proxmox_unavailable && <Banner className="mb-4" variant="alert" title="La source Proxmox est indisponible" description="Les dernières images vérifiées sont affichées." />}
      {!donnees ? !erreur && <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div> : (
        <LayerCard>
          <LayerCard.Primary className="gap-0 overflow-hidden p-0">
            <ul className="m-0 list-none p-0">
              {donnees.families.filter((f) => f.series.length > 0).map((f) => (
                <LigneCatalogue key={f.code} famille={f} colonne={processeur === "amd64" ? 0 : 1} proxmoxPret={donnees.pxe_ready} selection={selection} telecharger={modifiable ? telecharger : null} />
              ))}
              {modifiable && (["windows", "rhel", "sles"] as const).filter((e) => e !== "sles" || donnees.sles_import).map((e) => (
                <li key={e} className="flex flex-wrap items-center gap-4 border-t border-kumo-hairline px-4 py-4">
                  <Cadre><LogoFamille id={e} taille={24} /></Cadre>
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-baseline gap-x-2">
                      <h2 className="m-0 text-lg leading-6 font-medium">{famille(e).nom}</h2>
                      {e !== "windows" && donnees[`${e}_import`]?.arches.includes(processeur) && (
                        <span className="chiffres text-sm text-kumo-subtle">{donnees[`${e}_import`]?.versions.join(", ")}</span>
                      )}
                    </div>
                    <p className="m-0 text-base text-pretty text-kumo-subtle">{famille(e).usage}</p>
                  </div>
                  <Button variant="secondary" icon={PlusIcon} aria-label={`Ajouter ${famille(e).nom}`} onClick={() => setEditeur(e)}>Ajouter…</Button>
                </li>
              ))}
            </ul>
          </LayerCard.Primary>
          {modifiable && (
            <LayerCard.Secondary className={cn("flex min-h-[52px] flex-wrap items-center justify-between gap-x-4 gap-y-2 py-2.5 text-sm font-normal text-kumo-subtle", choisies && "sticky bottom-0 z-10")}>
              {choisies ? (
                <>
                  <span aria-live="polite" className="text-kumo-default">{choisies.length === 0 ? "Cochez les systèmes à télécharger." : choisies.length === 1 ? "1 système choisi" : `${choisies.length} systèmes choisis`}</span>
                  <span className="flex gap-2">
                    <Button size="sm" variant="ghost" onClick={() => setChoisies(null)}>Annuler</Button>
                    <Button size="sm" variant="primary" disabled={choisies.length === 0} onClick={() => void telecharger(choisies).then((ok) => ok && setChoisies(null))}>Télécharger la sélection</Button>
                  </span>
                </>
              ) : (
                <>
                  <span>{donnees.refresh.running ? "Recherche des nouvelles versions en cours…" : donnees.auto.enabled ? "Le catalogue s’actualise tout seul." : "Le catalogue s’actualise à la demande."}</span>
                  <Button size="sm" variant="ghost" icon={ListChecksIcon} onClick={() => setChoisies([])}>Choisir plusieurs systèmes</Button>
                </>
              )}
            </LayerCard.Secondary>
          )}
        </LayerCard>
      )}
      {editeur && modifiable && <FenetreMedia editeur={editeur} fermer={fermerEditeur} />}
    </Page>
  );
}

export const catalogueEnMouvement = ({ families, refresh }: DonneesCatalogue): boolean =>
  refresh.running || families.some((f) => f.series.some((s) => s.versions.some((v) => v.cells.some((c) => c !== null && ["pending", "downloading", "preparing", "deleting"].includes(c.state)))));

/** La version mise en avant : la dernière stable, sinon la première de la liste. */
export const recommandee = (f: FamilleCatalogue): VersionCatalogue | undefined => {
  const versions = f.series.flatMap((s) => s.versions);
  return versions.find((v) => v.latest) ?? versions[0];
};

interface PropsVersion {
  nom: string;
  cellule: CaseCatalogue | null | undefined;
  /** Un média Proxmox se prépare avec l’adresse du serveur : il faut le démarrage par le réseau. */
  bloquee: boolean;
  selection: Selection;
  telecharger: ((valeurs: string[]) => unknown) | null;
}

const ATTENTES: Partial<Record<CaseCatalogue["state"], string>> = {
  pending: "En attente", downloading: "Téléchargement", preparing: "Préparation", deleting: "Suppression en cours",
};

function EtatVersion({ nom, cellule, bloquee, selection, telecharger }: PropsVersion) {
  const fixe = "flex h-8 items-center justify-end gap-2 text-sm whitespace-nowrap text-kumo-subtle";
  if (!cellule) return <span className={fixe}>Pas pour ce processeur</span>;
  const attente = ATTENTES[cellule.state];
  if (attente) return <span className={fixe}><Loader size={13} aria-hidden="true" />{attente}</span>;
  if (cellule.state === "downloaded") return <span className={fixe}><CheckCircleIcon size={15} weight="fill" className="text-kumo-success" />Sur ce serveur</span>;
  if (cellule.state === "unsupported") return <span className={fixe}>Trop ancienne pour le réseau</span>;
  if (bloquee) return <span className={fixe}>Activez d’abord le démarrage par le réseau</span>;
  if (!telecharger) return <span className={fixe}>Pas sur ce serveur</span>;
  if (selection)
    return (
      <span className="flex h-8 items-center justify-end">
        <Checkbox aria-label={`Choisir ${nom}`} checked={selection.valeurs.includes(cellule.value)} onCheckedChange={() => selection.basculer(cellule.value)} />
      </span>
    );
  return (
    <span className="flex items-center justify-end gap-3">
      {cellule.state === "failed" && <span className="text-sm text-kumo-danger">Échec</span>}
      <Button size="sm" variant="secondary" icon={DownloadSimpleIcon} aria-label={`Télécharger ${nom}`} onClick={() => void telecharger([cellule.value])}>
        {cellule.state === "failed" ? "Réessayer" : "Télécharger"}
      </Button>
    </span>
  );
}

function LigneCatalogue({ famille: entree, colonne, proxmoxPret, selection, telecharger }: {
  famille: FamilleCatalogue; colonne: 0 | 1; proxmoxPret: boolean; selection: Selection; telecharger: PropsVersion["telecharger"];
}) {
  const [ouvert, setOuvert] = useState(false);
  const [archives, setArchives] = useState(false);
  const id = familleImage(entree.code);
  const principale = recommandee(entree);
  if (!principale) return null;
  const versions = entree.series.flatMap((s) => s.versions.map((v) => ({ v, serie: s.name, canal: s.channel })));
  const autres = versions.filter(({ v }) => v !== principale);
  const rangees = autres.filter(({ v }) => v.archived).length;
  const commun = { bloquee: estProxmox(entree.code) && !proxmoxPret, selection, telecharger };
  return (
    <li className="border-t border-kumo-hairline first:border-t-0">
      <Collapsible.Root open={ouvert} onOpenChange={setOuvert}>
        <div className="flex flex-wrap items-center gap-x-4 gap-y-3 px-4 py-4">
          <Cadre><LogoFamille id={id} taille={24} /></Cadre>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-baseline gap-x-2">
              <h2 className="m-0 text-lg leading-6 font-medium">{entree.title}</h2>
              <span className="chiffres text-sm text-kumo-subtle">{principale.version}</span>
            </div>
            <p className="m-0 text-base text-pretty text-kumo-subtle">{famille(id).usage}</p>
            {autres.length > 0 && (
              <Collapsible.Trigger render={(
                <button type="button" className="mt-1 -ml-1 inline-flex h-7 cursor-pointer items-center gap-1.5 rounded px-1 text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
                  <CaretRightIcon size={11} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />
                  {autres.length > 1 ? "Autres versions" : "Autre version"}<span className="sr-only"> de {entree.title}</span>
                </button>
              )} />
            )}
          </div>
          <div className="shrink-0"><EtatVersion nom={`${entree.title} ${principale.version}`} cellule={principale.cells[colonne]} {...commun} /></div>
        </div>
        <Collapsible.Panel>
          <ul className="m-0 list-none border-t border-kumo-hairline bg-kumo-elevated py-1 pr-4 pl-4 sm:pl-[68px]">
            {autres.filter(({ v }) => archives || !v.archived).map(({ v, serie, canal }) => (
              <li key={v.version} className="flex items-center gap-4 border-t border-kumo-hairline py-2 first:border-t-0">
                <span className="min-w-0 flex-1 text-base">
                  <span className="font-medium">{entree.title} {v.version}</span>{" "}
                  <span className="text-sm text-kumo-subtle">{[serie, canal, v.archived && "archivée"].filter(Boolean).join(", ")}</span>
                </span>
                <EtatVersion nom={`${entree.title} ${v.version}`} cellule={v.cells[colonne]} {...commun} />
              </li>
            ))}
            {rangees > 0 && !archives && (
              <li className="border-t border-kumo-hairline py-2">
                <Button size="sm" variant="ghost" className="-ml-2.5" onClick={() => setArchives(true)}>{rangees > 1 ? `Afficher les ${rangees} versions archivées` : "Afficher la version archivée"}</Button>
              </li>
            )}
          </ul>
        </Collapsible.Panel>
      </Collapsible.Root>
    </li>
  );
}
