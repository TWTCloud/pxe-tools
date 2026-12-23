/** Les tâches du serveur, sous « Activité » : la liste, puis le détail et son journal. */
import { Badge, Banner, Button, Collapsible, LayerCard, LinkButton, Meter, Select, cn } from "@cloudflare/kumo";
import { ArrowClockwiseIcon, CaretLeftIcon, CaretRightIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { BadgeIssue, Carte, Details } from "../composants.tsx";
import { TACHES, type Tache } from "../exemples.ts";
import { annoncer, useMaquette } from "../magasin.ts";
import { lien } from "../route.ts";
import { AlerteTraitement } from "./accueil.tsx";

const FILTRES = { toutes: "Toutes", encours: "En cours", echec: "En échec", reussie: "Réussies", attente: "En attente", confirmation: "Confirmation requise" };

function BadgeTache({ etat }: { etat: Tache["etat"] }) {
  return etat === "confirmation" ? <Badge variant="outline" className="rounded-lg"><span aria-hidden="true" className="size-2 rounded-full bg-kumo-warning" />Confirmation requise</Badge> : <BadgeIssue issue={etat} />;
}

/** Quand le service de traitement est arrêté, ce qui n’est pas fini attend. */
function useTaches(): Tache[] {
  const { traitementArrete, montrer } = useMaquette();
  if (!traitementArrete && !montrer.includes("tache-lente")) return TACHES;
  return TACHES.map((t) => (t.etat === "encours" ? { ...t, etat: "attente", message: "La tâche attend le service de traitement.", progression: 0, journal: [] } : t));
}

export function TachesServeur({ numero }: { numero: string | undefined }) {
  const { traitementArrete, montrer } = useMaquette();
  const taches = useTaches();
  const [filtre, setFiltre] = useState("toutes");
  const tache = taches.find((t) => String(t.numero) === numero);
  if (tache) return <Detail key={tache.numero} t={tache} />;

  const visibles = taches.filter((t) => filtre === "toutes" || t.etat === filtre);
  return (
    <>
      {traitementArrete && <AlerteTraitement className="mt-0 mb-4" />}
      {!traitementArrete && montrer.includes("tache-lente") && (
        <Banner className="mb-4" variant="alert" title="Une tâche attend depuis plus de 5 minutes" description="Le service de traitement répond, mais ne l’a pas commencée. Elle peut attendre le déverrouillage du coffre Ansible. Sinon, consultez le journal du service pxe-tools-worker sur le serveur." />
      )}
      <div className="mb-3 flex justify-end">
        <Select aria-label="Filtrer les tâches" size="sm" value={filtre} onValueChange={(v) => setFiltre(String(v))} items={FILTRES} />
      </div>
      <LayerCard>
        <LayerCard.Primary className="overflow-hidden p-0">
          {visibles.length === 0 ? (
            <p className="m-0 px-6 py-14 text-center text-base text-kumo-subtle">Aucune tâche dans cet état.</p>
          ) : (
            <ul className="m-0 list-none p-0">
              {visibles.map((t) => (
                <li key={t.numero} className="relative flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-kumo-hairline px-4 py-3 first:border-t-0 hover:bg-kumo-tint">
                  <span className="min-w-0 flex-1 basis-60">
                    <a href={lien(`/activite/serveur/${t.numero}`)} className="block text-base text-kumo-default no-underline after:absolute after:inset-0 focus-visible:outline-none focus-visible:after:ring-2 focus-visible:after:ring-kumo-brand focus-visible:after:ring-inset">{t.libelle}</a>
                    <span className="block text-sm text-pretty text-kumo-subtle">{t.message}</span>
                  </span>
                  <BadgeTache etat={t.etat} />
                  <span className="w-28 text-sm text-kumo-subtle sm:text-right">{t.quand}</span>
                </li>
              ))}
            </ul>
          )}
        </LayerCard.Primary>
        {visibles.length > 0 && <LayerCard.Secondary className="chiffres min-h-[52px] py-3 text-sm font-normal text-kumo-subtle">{visibles.length} {visibles.length > 1 ? "tâches" : "tâche"}</LayerCard.Secondary>}
      </LayerCard>
    </>
  );
}

function Detail({ t }: { t: Tache }) {
  const [etat, setEtat] = useState(t.etat);
  const [journal, setJournal] = useState(t.etat === "echec" || t.etat === "confirmation");
  const relancee = etat !== t.etat;
  return (
    <>
      <LinkButton href={lien("/activite/serveur")} variant="ghost" size="sm" className="mb-3 -ml-2.5"><CaretLeftIcon size={12} />Toutes les tâches</LinkButton>
      <Carte titre={`Tâche n° ${t.numero}`} commande={<BadgeTache etat={etat} />} corps="p-0">
        <div className="px-4 py-4">
          <h2 className="m-0 text-lg font-semibold text-kumo-default">{t.libelle}</h2>
          <p className="mt-1 mb-0 text-base text-pretty text-kumo-default">{relancee ? "La tâche est de nouveau en attente." : t.message}</p>
          {t.progression !== undefined && !relancee && t.etat !== "reussie" && (
            <Meter label="Avancement" value={t.progression} customValue={`${t.progression} %`} className="mt-3 w-full max-w-md" indicatorClassName="bg-kumo-contrast bg-none" />
          )}
          <Details className="mt-4 max-w-md" lignes={[
            { libelle: "Début", valeur: t.debut },
            ...(t.fin && !relancee ? [{ libelle: "Fin", valeur: t.fin }] : []),
          ]} />
          {((t.relancable && !relancee) || t.suite) && (
            <div className="mt-4 flex flex-wrap gap-2">
              {t.relancable && !relancee && <Button variant="primary" icon={ArrowClockwiseIcon} onClick={() => { setEtat("attente"); annoncer("Tâche relancée"); }}>Relancer la tâche</Button>}
              {t.suite && <LinkButton href={lien(t.suite.vers)} variant="secondary">{t.suite.libelle}</LinkButton>}
            </div>
          )}
        </div>
        <Collapsible.Root open={journal} onOpenChange={setJournal} className="border-t border-kumo-hairline">
          <Collapsible.Trigger render={<button type="button" className="flex h-11 w-full cursor-pointer items-center gap-2 px-4 text-left text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset"><CaretRightIcon size={12} className={cn("transition-transform duration-200", journal && "rotate-90")} />Journal technique</button>} />
          <Collapsible.Panel>
            {t.journal.length === 0 || relancee ? (
              <p className="m-0 bg-kumo-elevated px-4 py-4 text-sm text-kumo-subtle">Aucune ligne de journal pour le moment.</p>
            ) : (
              <ul className="m-0 flex list-none flex-col gap-1.5 bg-kumo-elevated px-4 py-4 font-mono text-xs break-words text-kumo-default">
                {t.journal.map((ligne) => <li key={ligne}>{ligne}</li>)}
              </ul>
            )}
          </Collapsible.Panel>
        </Collapsible.Root>
      </Carte>
    </>
  );
}
