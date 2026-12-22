import { Collapsible, InputGroup, LayerCard, Select, Toolbar, cn } from "@cloudflare/kumo";
import { ArrowsDownUpIcon, CaretRightIcon, FunnelSimpleIcon, MagnifyingGlassIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { BadgeIssue, Details, EnTete, Page } from "../composants.tsx";
import type { Activite as TypeA } from "../donnees.ts";
import { nomAppareil, useMaquette } from "../magasin.ts";
import { lien } from "../route.ts";

export function Activite() {
  const { activites, appareils } = useMaquette();
  const [texte, setTexte] = useState("");
  const [type, setType] = useState("tous");
  const [issue, setIssue] = useState("toutes");
  const cherche = texte.trim().toLowerCase();
  const visibles = activites.filter((a) => {
    const appareil = appareils.find((x) => x.id === a.appareil);
    return (type === "tous" || a.type === type) && (issue === "toutes" || a.issue === issue) && (!cherche || `${a.titre} ${appareil ? nomAppareil(appareil) : ""}`.toLowerCase().includes(cherche));
  });
  return (
    <Page>
      <EnTete titre="Activité" texte="Tout ce que PXE Tools a fait : installations, inventaires, effacements et téléchargements." />
      <div className="relative mb-4">
        <div aria-hidden="true" className="absolute top-1/2 left-[-100vw] h-px w-[300vw] bg-kumo-hairline" />
        <div className="double-bordure relative">
          <Toolbar className="w-full">
            <Toolbar.InputGroup aria-label="Rechercher dans l’activité" className="min-w-0 flex-1">
              <InputGroup.Addon><MagnifyingGlassIcon /></InputGroup.Addon>
              <InputGroup.Input placeholder="Appareil ou système" value={texte} onChange={(e) => setTexte(e.target.value)} />
            </Toolbar.InputGroup>
            <Select aria-label="Type d’opération" value={type} onValueChange={(v) => setType(String(v))} render={<Toolbar.Button icon={FunnelSimpleIcon} className="max-sm:[&>span]:hidden" />}
              items={{ tous: "Toutes les opérations", Installation: "Installations", Inventaire: "Inventaires", Effacement: "Effacements", "Test de disque": "Tests de disque", Image: "Téléchargements", Serveur: "Tâches du serveur" }} />
            <Select aria-label="Résultat" value={issue} onValueChange={(v) => setIssue(String(v))} render={<Toolbar.Button icon={ArrowsDownUpIcon} className="max-md:hidden" />}
              items={{ toutes: "Tous les résultats", encours: "En cours", attente: "En attente", reussie: "Réussies", echec: "En échec", annulee: "Annulées", cloturee: "Suivi clôturé" }} />
          </Toolbar>
        </div>
      </div>
      <ListeActivites activites={visibles} vide={activites.length === 0 ? "Rien pour le moment. La première installation apparaîtra ici." : "Aucune opération ne correspond."} />
    </Page>
  );
}

export function ListeActivites({ activites, sansAppareil, vide = "Aucune opération pour le moment." }: { activites: TypeA[]; sansAppareil?: boolean; vide?: string }) {
  return (
    <LayerCard>
      <LayerCard.Primary className="overflow-hidden p-0">
        {activites.length === 0 ? (
          <p className="m-0 px-6 py-14 text-center text-base text-kumo-subtle">{vide}</p>
        ) : (
          <ul className="m-0 list-none p-0">{activites.map((a) => <Ligne key={a.id} a={a} sansAppareil={sansAppareil ?? false} />)}</ul>
        )}
      </LayerCard.Primary>
      {activites.length > 0 && <LayerCard.Secondary className="chiffres min-h-[52px] py-3 text-sm font-normal text-kumo-subtle">{activites.length} {activites.length > 1 ? "opérations" : "opération"}</LayerCard.Secondary>}
    </LayerCard>
  );
}

function Ligne({ a, sansAppareil }: { a: TypeA; sansAppareil: boolean }) {
  const { appareils, installations } = useMaquette();
  const [ouvert, setOuvert] = useState(false);
  const appareil = appareils.find((x) => x.id === a.appareil);
  const suivi = a.type === "Installation" && appareil && installations[appareil.id] && ["attente", "encours", "echec"].includes(a.issue);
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
                ...(a.detail ? [{ libelle: a.issue === "echec" ? "Cause signalée" : "Précision", valeur: a.detail }] : []),
                ...(appareil && !sansAppareil ? [{ libelle: "Appareil", valeur: <a className="text-kumo-link" href={lien(`/appareils/${appareil.id}`)}>{nomAppareil(appareil)}</a> }] : []),
              ]}
            />
            {suivi && appareil && <a className="mt-3 inline-block text-sm text-kumo-link" href={lien(`/appareils/${appareil.id}/suivi`)}>Ouvrir le suivi de l’installation</a>}
          </div>
        </Collapsible.Panel>
      </Collapsible.Root>
    </li>
  );
}
