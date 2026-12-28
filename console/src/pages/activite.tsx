/** Ce que TWT Deploy a fait : sur les appareils, puis pour lui-même. */
import { source } from "@donnees";
import { Button, Collapsible, InputGroup, LayerCard, Loader, Select, Tabs, Toolbar, cn } from "@cloudflare/kumo";
import { ArrowsDownUpIcon, CaretRightIcon, FunnelSimpleIcon, MagnifyingGlassIcon, XIcon } from "@phosphor-icons/react";
import { useCallback, useState } from "react";
import { useLecture } from "../api/lecture.ts";
import type { Activite as Operation, GenreOperation, Issue, RequeteActivite } from "../api/types.ts";
import { BadgeIssue, Details, EnTete, GENRES, Page } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { aller, lien, remplacer, useRoute } from "../route.ts";
import { depuis, quandExact } from "../temps.ts";
import { TachesServeur } from "./taches.tsx";

export function Activite() {
  const moi = useMoi();
  const { segments, parametres } = useRoute();
  const appareils = peut(moi, "activity.read");
  const taches = peut(moi, "jobs.read");
  const serveur = segments[1] === "serveur" || (moi !== undefined && !appareils);
  return (
    <Page>
      <EnTete titre="Activité" texte={serveur ? "Ce que le serveur TWT Deploy fait pour lui-même : téléchargements, réseau, synchronisations." : "Ce que TWT Deploy a fait sur vos appareils : installations, inventaires, effacements et tests."} />
      {appareils && taches && (
        <div className="mb-4 w-fit">
          <Tabs tabs={[{ value: "", label: "Appareils" }, { value: "serveur", label: "Serveur" }]} value={serveur ? "serveur" : ""} onValueChange={(v) => aller(v ? "/activite/serveur" : "/activite")} />
        </div>
      )}
      {serveur ? <TachesServeur numero={segments[2]} /> : <ActiviteAppareils appareil={parametres.get("appareil") ?? undefined} />}
    </Page>
  );
}

const TYPES = { tous: "Toutes les opérations", install: "Installations", inventory: "Inventaires", wipe: "Effacements", disktest: "Tests de disque" };
const ISSUES_FILTRE = { toutes: "Tous les résultats", running: "En cours", pending: "En attente", success: "Réussies", failed: "En échec", cancelled: "Annulées", closed: "Suivi clôturé", skipped: "Ignorées", needs_confirmation: "Confirmation requise", aborted: "Interrompues" };

function ActiviteAppareils({ appareil }: { appareil: string | undefined }) {
  const [texte, setTexte] = useState("");
  const [type, setType] = useState("tous");
  const [issue, setIssue] = useState("toutes");
  const [page, setPage] = useState(1);
  const q = texte.trim();
  const lire = useCallback(() => {
    const requete: RequeteActivite = {
      page,
      ...(q ? { q } : {}),
      ...(type === "tous" ? {} : { type: type as Exclude<GenreOperation, "other"> }),
      ...(issue === "toutes" ? {} : { status: issue as Issue }),
      ...(appareil ? { device: appareil } : {}),
    };
    return source.activite(requete);
  }, [page, q, type, issue, appareil]);
  const { donnees, erreur } = useLecture(lire, 10_000);
  const filtre = q !== "" || type !== "tous" || issue !== "toutes" || appareil !== undefined;

  return (
    <>
      <div className="double-bordure mb-4">
        <Toolbar className="w-full">
          <Toolbar.InputGroup aria-label="Rechercher dans l’activité" className="min-w-0 flex-1">
            <InputGroup.Addon><MagnifyingGlassIcon /></InputGroup.Addon>
            <InputGroup.Input placeholder="Appareil, auteur ou message" value={texte} onChange={(e) => { setTexte(e.target.value); setPage(1); }} />
          </Toolbar.InputGroup>
          <Select aria-label="Type d’opération" value={type} onValueChange={(v) => { setType(String(v)); setPage(1); }} render={<Toolbar.Button icon={FunnelSimpleIcon} className="max-sm:[&>span]:hidden" />} items={TYPES} />
          <Select aria-label="Résultat" value={issue} onValueChange={(v) => { setIssue(String(v)); setPage(1); }} render={<Toolbar.Button icon={ArrowsDownUpIcon} className="max-sm:[&>span]:hidden" />} items={ISSUES_FILTRE} />
        </Toolbar>
      </div>
      {appareil && (
        <p className="mt-0 mb-3 flex items-center gap-2 text-sm text-kumo-default">
          Seulement {donnees?.items[0]?.device.name ?? "cet appareil"}
          <Button variant="ghost" size="xs" icon={XIcon} onClick={() => remplacer("/activite")}>Voir tous les appareils</Button>
        </p>
      )}
      {erreur && <p role="alert" className="mt-0 mb-3 text-base text-kumo-danger">{erreur.message}</p>}
      {donnees ? (
        <>
          <ListeActivites operations={donnees.items} vide={filtre || page > 1 ? "Aucune opération ne correspond." : "Rien pour le moment. La première installation apparaîtra ici."} />
          {(page > 1 || donnees.has_more) && (
            <div className="mt-4 flex justify-between gap-2">
              <Button variant="secondary" size="sm" disabled={page === 1} onClick={() => setPage(page - 1)}>Plus récentes</Button>
              <Button variant="secondary" size="sm" disabled={!donnees.has_more} onClick={() => setPage(page + 1)}>Plus anciennes</Button>
            </div>
          )}
        </>
      ) : !erreur && <div className="flex justify-center py-14"><Loader aria-label="Chargement de l’activité" /></div>}
    </>
  );
}

export function ListeActivites({ operations, vide }: { operations: Operation[]; vide: string }) {
  return (
    <LayerCard>
      <LayerCard.Primary className="overflow-hidden p-0">
        {operations.length === 0
          ? <p className="m-0 px-6 py-14 text-center text-base text-kumo-subtle">{vide}</p>
          : <ul className="m-0 list-none p-0">{operations.map((o) => <Ligne key={`${o.source} ${o.id}`} o={o} />)}</ul>}
      </LayerCard.Primary>
    </LayerCard>
  );
}

/** Seules les opérations qui ont des étapes ont un écran de suivi. */
export function adresseSuivi({ source: origine, id, kind, device }: Operation): string | undefined {
  if (origine !== "action" || (kind !== "install" && kind !== "wipe" && kind !== "disktest")) return undefined;
  return `/appareils/${device.id}/${kind === "install" ? "suivi" : "operation"}?action=${id}`;
}

function Ligne({ o }: { o: Operation }) {
  const [ouvert, setOuvert] = useState(false);
  const suivi = adresseSuivi(o);
  return (
    <li className="border-t border-kumo-hairline first:border-t-0">
      <Collapsible.Root open={ouvert} onOpenChange={setOuvert}>
        <Collapsible.Trigger
          render={
            <button type="button" className="flex min-h-12 w-full cursor-pointer flex-wrap items-center gap-x-4 gap-y-1 px-4 py-2.5 text-left hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset">
              <CaretRightIcon size={12} className={cn("shrink-0 text-kumo-subtle transition-transform duration-200", ouvert && "rotate-90")} />
              <span className="min-w-0 flex-1 basis-52 text-base text-kumo-default">
                {GENRES[o.kind]}
                <span className="text-kumo-subtle">, {o.device.name}</span>
              </span>
              <span className="flex items-center gap-4 max-sm:w-full max-sm:pl-7">
                <BadgeIssue issue={o.outcome} />
                <span className="w-28 text-sm text-kumo-subtle sm:text-right">{o.updated_at && depuis(o.updated_at)}</span>
              </span>
            </button>
          }
        />
        <Collapsible.Panel>
          <div className="border-t border-kumo-hairline bg-kumo-elevated py-3.5 pr-4 pl-11">
            <Details
              className="max-w-xl"
              lignes={[
                ...(o.created_at ? [{ libelle: "Début", valeur: quandExact(o.created_at) }] : []),
                ...(o.ended_at ? [{ libelle: "Fin", valeur: quandExact(o.ended_at) }] : []),
                ...(o.author ? [{ libelle: "Demandée par", valeur: o.author }] : []),
                ...(o.message ? [{ libelle: o.outcome === "failed" ? "Cause signalée" : "Précision", valeur: o.message }] : []),
                { libelle: "Appareil", valeur: <a className="text-kumo-link" href={lien(`/appareils/${o.device.id}`)}>{o.device.name}</a> },
              ]}
            />
            <div className="mt-3 flex flex-wrap gap-x-5 gap-y-1 text-sm empty:hidden">
              {suivi && <a className="text-kumo-link" href={lien(suivi)}>Ouvrir le suivi</a>}
              {o.kind === "disktest" && o.outcome === "success" && <a className="text-kumo-link" href={lien(`/appareils/${o.device.id}/disques`)}>Voir les résultats</a>}
            </div>
          </div>
        </Collapsible.Panel>
      </Collapsible.Root>
    </li>
  );
}
