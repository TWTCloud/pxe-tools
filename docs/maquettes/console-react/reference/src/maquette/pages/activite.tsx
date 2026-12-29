import { Button, Collapsible, InputGroup, LayerCard, Pagination, Select, Tabs, Toolbar, cn } from "@cloudflare/kumo";
import { ArrowsDownUpIcon, CaretRightIcon, FunnelSimpleIcon, MagnifyingGlassIcon, XIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { BadgeIssue, Details, EnTete, Page } from "../composants.tsx";
import type { Activite as TypeA } from "../donnees.ts";
import { annoncer, nomAppareil, useMaquette } from "../magasin.ts";
import { aller, lien, remplacer, useRoute } from "../route.ts";
import { TachesServeur } from "./taches.tsx";

const PAR_PAGE = 30;

export function Activite() {
  const { segments } = useRoute();
  const serveur = segments[1] === "serveur";
  return (
    <Page>
      <EnTete titre="Activité" texte={serveur ? "Ce que le serveur TWT Deploy fait pour lui-même : téléchargements, réseau, synchronisations." : "Ce que TWT Deploy a fait sur vos appareils : installations, inventaires, effacements et tests."} />
      <div className="mb-4 w-fit">
        <Tabs tabs={[{ value: "", label: "Appareils" }, { value: "serveur", label: "Serveur" }]} value={serveur ? "serveur" : ""} onValueChange={(v) => aller(v ? "/activite/serveur" : "/activite")} />
      </div>
      {serveur ? <TachesServeur numero={segments[2]} /> : <ActiviteAppareils />}
    </Page>
  );
}

function ActiviteAppareils() {
  const { activites, appareils } = useMaquette();
  const { parametres } = useRoute();
  const [texte, setTexte] = useState("");
  const [type, setType] = useState("tous");
  const [issue, setIssue] = useState("toutes");
  const [page, setPage] = useState(1);
  const cible = appareils.find((x) => x.id === parametres.get("appareil"));
  const cherche = texte.trim().toLowerCase();
  const siennes = activites.filter((a) => a.type !== "Image" && a.type !== "Serveur");
  const visibles = siennes.filter((a) => {
    const appareil = appareils.find((x) => x.id === a.appareil);
    return (!cible || a.appareil === cible.id) && (type === "tous" || a.type === type) && (issue === "toutes" || a.issue === issue)
      && (!cherche || `${a.titre} ${a.auteur ?? ""} ${a.detail ?? ""} ${appareil ? nomAppareil(appareil) : ""}`.toLowerCase().includes(cherche));
  });
  return (
    <>
      <div className="relative mb-4">
        <div aria-hidden="true" className="absolute top-1/2 left-[-100vw] h-px w-[300vw] bg-kumo-hairline" />
        <div className="double-bordure relative">
          <Toolbar className="w-full">
            <Toolbar.InputGroup aria-label="Rechercher dans l’activité" className="min-w-0 flex-1">
              <InputGroup.Addon><MagnifyingGlassIcon /></InputGroup.Addon>
              <InputGroup.Input placeholder="Appareil, système ou message" value={texte} onChange={(e) => { setTexte(e.target.value); setPage(1); }} />
            </Toolbar.InputGroup>
            <Select aria-label="Type d’opération" value={type} onValueChange={(v) => { setType(String(v)); setPage(1); }} render={<Toolbar.Button icon={FunnelSimpleIcon} className="max-sm:[&>span]:hidden" />}
              items={{ tous: "Toutes les opérations", Installation: "Installations", Inventaire: "Inventaires", Effacement: "Effacements", "Test de disque": "Tests de disque" }} />
            <Select aria-label="Résultat" value={issue} onValueChange={(v) => { setIssue(String(v)); setPage(1); }} render={<Toolbar.Button icon={ArrowsDownUpIcon} className="max-md:hidden" />}
              items={{ toutes: "Tous les résultats", encours: "En cours", attente: "En attente", reussie: "Réussies", echec: "En échec", annulee: "Annulées", cloturee: "Suivi clôturé" }} />
          </Toolbar>
        </div>
      </div>
      {cible && (
        <p className="mt-0 mb-3 flex items-center gap-2 text-sm text-kumo-default">
          Seulement {nomAppareil(cible)}
          <Button variant="ghost" size="xs" icon={XIcon} onClick={() => remplacer("/activite")}>Voir tous les appareils</Button>
        </p>
      )}
      <ListeActivites activites={visibles.slice((page - 1) * PAR_PAGE, page * PAR_PAGE)} total={visibles.length} vide={siennes.length === 0 ? "Rien pour le moment. La première installation apparaîtra ici." : "Aucune opération ne correspond."} />
      {visibles.length > PAR_PAGE && (
        <div className="mt-4">
          <Pagination page={page} setPage={setPage} perPage={PAR_PAGE} totalCount={visibles.length} labels={{ navigation: "Pages", firstPage: "Première page", previousPage: "Page précédente", nextPage: "Page suivante", lastPage: "Dernière page", pageNumber: "Numéro de page" }}>
            <Pagination.Controls />
          </Pagination>
        </div>
      )}
    </>
  );
}

export function ListeActivites({ activites, sansAppareil, total = activites.length, vide = "Aucune opération pour le moment." }: { activites: TypeA[]; sansAppareil?: boolean; total?: number; vide?: string }) {
  return (
    <LayerCard>
      <LayerCard.Primary className="overflow-hidden p-0">
        {activites.length === 0 ? (
          <p className="m-0 px-6 py-14 text-center text-base text-kumo-subtle">{vide}</p>
        ) : (
          <ul className="m-0 list-none p-0">{activites.map((a) => <Ligne key={a.id} a={a} sansAppareil={sansAppareil ?? false} />)}</ul>
        )}
      </LayerCard.Primary>
      {activites.length > 0 && <LayerCard.Secondary className="chiffres min-h-[52px] py-3 text-sm font-normal text-kumo-subtle">{total} {total > 1 ? "opérations" : "opération"}</LayerCard.Secondary>}
    </LayerCard>
  );
}

function Ligne({ a, sansAppareil }: { a: TypeA; sansAppareil: boolean }) {
  const { appareils, installations, operations } = useMaquette();
  const [ouvert, setOuvert] = useState(false);
  const appareil = appareils.find((x) => x.id === a.appareil);
  const suivi = a.type === "Installation" && appareil && installations[appareil.id] && ["attente", "encours", "echec"].includes(a.issue);
  const operation = (a.type === "Effacement" || a.type === "Test de disque") && appareil && operations[appareil.id] && ["attente", "encours", "echec"].includes(a.issue);
  return (
    <li className="border-t border-kumo-hairline first:border-t-0">
      <Collapsible.Root open={ouvert} onOpenChange={setOuvert}>
        <Collapsible.Trigger
          render={
            <button type="button" className="flex min-h-12 w-full cursor-pointer flex-wrap items-center gap-x-4 gap-y-1 px-4 py-2.5 text-left hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset">
              <CaretRightIcon size={12} className={cn("shrink-0 text-kumo-subtle transition-transform duration-200", ouvert && "rotate-90")} />
              <span className="min-w-0 flex-1 basis-52 text-base text-kumo-default">
                {a.titre}
                {!sansAppareil && appareil && <span className="text-kumo-subtle">, {nomAppareil(appareil)}</span>}
              </span>
              <span className="flex items-center gap-4 max-sm:w-full max-sm:pl-7">
                <BadgeIssue issue={a.issue} />
                <span className="w-28 text-sm text-kumo-subtle sm:text-right">{a.quand}</span>
              </span>
            </button>
          }
        />
        <Collapsible.Panel>
          <div className="border-t border-kumo-hairline bg-kumo-elevated py-3.5 pr-4 pl-11">
            <Details
              className="max-w-xl"
              lignes={[
                { libelle: "Début", valeur: a.exact.replace(/^./, (c) => c.toUpperCase()) },
                ...(a.duree ? [{ libelle: "Durée", valeur: a.duree }] : []),
                ...(a.auteur ? [{ libelle: "Demandée par", valeur: a.auteur }] : []),
                ...(a.detail ? [{ libelle: a.issue === "echec" ? "Cause signalée" : "Précision", valeur: a.detail }] : []),
                ...(appareil && !sansAppareil ? [{ libelle: "Appareil", valeur: <a className="text-kumo-link" href={lien(`/appareils/${appareil.id}`)}>{nomAppareil(appareil)}</a> }] : []),
              ]}
            />
            <div className="mt-3 flex flex-wrap gap-x-5 gap-y-1 text-sm empty:hidden">
              {suivi && appareil && <a className="text-kumo-link" href={lien(`/appareils/${appareil.id}/suivi`)}>Ouvrir le suivi de l’installation</a>}
              {operation && appareil && <a className="text-kumo-link" href={lien(`/appareils/${appareil.id}/operation`)}>Ouvrir le suivi</a>}
              {a.type === "Test de disque" && a.issue === "reussie" && appareil && <a className="text-kumo-link" href={lien(`/appareils/${appareil.id}/disques`)}>Voir les résultats</a>}
              {a.type === "Installation" && ["reussie", "echec"].includes(a.issue) && <button type="button" className="cursor-pointer text-kumo-link" onClick={() => annoncer("Maquette", "Les journaux d’installation et de configuration seraient téléchargés.", "info")}>Télécharger les journaux</button>}
            </div>
          </div>
        </Collapsible.Panel>
      </Collapsible.Root>
    </li>
  );
}
