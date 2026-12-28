/** Les tâches du serveur, sous « Activité » : la liste, puis le détail et son journal. */
import { source } from "@donnees";
import { Badge, Banner, Button, Collapsible, LayerCard, LinkButton, Loader, Meter, Select, cn } from "@cloudflare/kumo";
import { ArrowClockwiseIcon, CaretLeftIcon, CaretRightIcon } from "@phosphor-icons/react";
import { useCallback, useState } from "react";
import { ErreurApi } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import type { AlerteService, DetailTache, RequeteTaches } from "../api/types.ts";
import { BadgeIssue, Carte, Details, ISSUES } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { lien } from "../route.ts";
import { depuis, quandExact } from "../temps.ts";

const FILTRES = { toutes: "Toutes", running: "En cours", failed: "En échec", success: "Réussies", pending: "En attente", needs_confirmation: "Confirmation requise" };

/** Un état que la console ne connaît pas est montré tel quel. */
function BadgeTache({ etat }: { etat: string }) {
  return Object.hasOwn(ISSUES, etat) ? <BadgeIssue issue={etat as keyof typeof ISSUES} /> : <Badge variant="outline">{etat}</Badge>;
}

export function AlerteTraitement({ alerte, className }: { alerte: AlerteService; className?: string }) {
  return (
    <Banner className={cn("mb-4", className)} variant={alerte.kind === "silent" ? "error" : "alert"} title={alerte.title} description={alerte.text} />
  );
}

export function TachesServeur({ numero }: { numero: string | undefined }) {
  if (numero !== undefined) return <Detail key={numero} id={numero} />;
  return <Liste />;
}

function Liste() {
  const [filtre, setFiltre] = useState("toutes");
  const [page, setPage] = useState(1);
  const lire = useCallback(() => source.taches({ page, ...(filtre === "toutes" ? {} : { filter: filtre as NonNullable<RequeteTaches["filter"]> }) }), [page, filtre]);
  const { donnees, erreur } = useLecture(lire, 5000);

  return (
    <>
      {donnees?.worker && <AlerteTraitement alerte={donnees.worker} />}
      <div className="mb-3 flex justify-end">
        <Select aria-label="Filtrer les tâches" size="sm" value={filtre} onValueChange={(v) => { setFiltre(String(v)); setPage(1); }} items={FILTRES} />
      </div>
      {erreur && <p role="alert" className="mt-0 mb-3 text-base text-kumo-danger">{erreur.message}</p>}
      {donnees ? (
        <LayerCard>
          <LayerCard.Primary className="overflow-hidden p-0">
            {donnees.items.length === 0 ? (
              <p className="m-0 px-6 py-14 text-center text-base text-kumo-subtle">{filtre === "toutes" ? "Aucune tâche pour le moment." : "Aucune tâche dans cet état."}</p>
            ) : (
              <ul className="m-0 list-none p-0">
                {donnees.items.map((t) => (
                  <li key={t.id} className="relative flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-kumo-hairline px-4 py-3 first:border-t-0 hover:bg-kumo-tint">
                    <span className="min-w-0 flex-1 basis-60">
                      <a href={lien(`/activite/serveur/${t.id}`)} className="block text-base text-kumo-default no-underline after:absolute after:inset-0 focus-visible:outline-none focus-visible:after:ring-2 focus-visible:after:ring-kumo-brand focus-visible:after:ring-inset">{t.title}</a>
                      {t.message && <span className="block text-sm text-pretty text-kumo-subtle">{t.message}</span>}
                    </span>
                    <BadgeTache etat={t.status} />
                    <span className="w-28 text-sm text-kumo-subtle sm:text-right">{t.updated_at && depuis(t.updated_at)}</span>
                  </li>
                ))}
              </ul>
            )}
          </LayerCard.Primary>
        </LayerCard>
      ) : !erreur && <div className="flex justify-center py-14"><Loader aria-label="Chargement des tâches" /></div>}
      {donnees && (page > 1 || donnees.has_more) && (
        <div className="mt-4 flex justify-between gap-2">
          <Button variant="secondary" size="sm" disabled={page === 1} onClick={() => setPage(page - 1)}>Plus récentes</Button>
          <Button variant="secondary" size="sm" disabled={!donnees.has_more} onClick={() => setPage(page + 1)}>Plus anciennes</Button>
        </div>
      )}
    </>
  );
}

export function Retour() {
  const [adresse, texte] = peut(useMoi(), "jobs.read") ? ["/activite/serveur", "Toutes les tâches"] : ["/systemes", "Systèmes"];
  return <LinkButton href={lien(adresse)} variant="ghost" size="sm" className="mb-3 -ml-2.5"><CaretLeftIcon size={12} />{texte}</LinkButton>;
}

function Detail({ id }: { id: string }) {
  const lire = useCallback(() => source.tache(id), [id]);
  const { donnees, erreur } = useLecture(lire, 5000);
  return (
    <>
      <Retour />
      {erreur && <p role="alert" className="mt-0 mb-3 text-base text-kumo-danger">{erreur instanceof ErreurApi && erreur.statut === 404 ? "Cette tâche n’existe pas." : erreur.message}</p>}
      {donnees ? <VueTache t={donnees} /> : !erreur && <div className="flex justify-center py-14"><Loader aria-label="Chargement de la tâche" /></div>}
    </>
  );
}

export function VueTache({ t }: { t: DetailTache }) {
  const moi = useMoi();
  const [journal, setJournal] = useState(t.status === "failed" || t.status === "needs_confirmation");
  const [envoi, setEnvoi] = useState(false);
  const relancer = () => {
    setEnvoi(true);
    void executer(source.relancerTache(t.id), "Tâche relancée").finally(() => setEnvoi(false));
  };
  return (
    <Carte titre={`Tâche n° ${t.id}`} commande={<BadgeTache etat={t.status} />} corps="p-0">
      <div className="px-4 py-4">
        <h2 className="m-0 text-lg font-semibold text-kumo-default">{t.title}</h2>
        {t.message && <p className="mt-1 mb-0 text-base text-pretty text-kumo-default">{t.message}</p>}
        {t.network && (
          <p className="mt-2 mb-0 text-base text-pretty text-kumo-default">
            <strong className="font-medium">{t.network.title}.</strong> {t.network.detail}
            {t.network.failure && <span className="mt-1 block text-kumo-danger">{t.network.failure}</span>}
          </p>
        )}
        {(t.status === "running" || t.status === "failed") && t.progress > 0 && (
          <Meter label="Avancement" value={t.progress} customValue={`${t.progress} %`} className="mt-3 w-full max-w-md" indicatorClassName="bg-kumo-contrast bg-none" />
        )}
        <Details className="mt-4 max-w-md" lignes={[
          ...(t.started_at ? [{ libelle: "Début", valeur: quandExact(t.started_at) }] : []),
          ...(t.ended_at ? [{ libelle: "Fin", valeur: quandExact(t.ended_at) }] : []),
        ]} />
        {t.network && t.status === "failed" && moi?.admin && <p className="mt-3 mb-0 text-sm"><a className="text-kumo-link" href={lien("/reglages/demarrage-reseau")}>Revenir aux réglages réseau</a></p>}
        {t.preset && <p className="mt-3 mb-0 text-sm"><a className="text-kumo-link" href={lien(`/systemes/modeles/${t.preset}`)}>Choisir la version du modèle</a></p>}
        {t.redhat_token && <p className="mt-3 mb-0 text-sm text-kumo-subtle">Elle demande de nouveau un jeton Red Hat. <a className="text-kumo-link" href={lien("/systemes/catalogue?media=rhel")}>Ajouter de nouveau Red Hat</a></p>}
        {t.retryable && (
          <div className="mt-4">
            <Button variant="primary" icon={ArrowClockwiseIcon} disabled={envoi} onClick={relancer}>Relancer la tâche</Button>
          </div>
        )}
      </div>
      <Collapsible.Root open={journal} onOpenChange={setJournal} className="border-t border-kumo-hairline">
        <Collapsible.Trigger render={<button type="button" className="flex h-11 w-full cursor-pointer items-center gap-2 px-4 text-left text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset"><CaretRightIcon size={12} className={cn("transition-transform duration-200", journal && "rotate-90")} />Journal technique</button>} />
        <Collapsible.Panel>
          {t.log
            ? <pre className="m-0 max-h-96 overflow-auto bg-kumo-elevated px-4 py-4 font-mono text-xs whitespace-pre-wrap text-kumo-default">{t.log}</pre>
            : <p className="m-0 bg-kumo-elevated px-4 py-4 text-sm text-kumo-subtle">Aucune ligne de journal pour le moment.</p>}
        </Collapsible.Panel>
      </Collapsible.Root>
    </Carte>
  );
}
