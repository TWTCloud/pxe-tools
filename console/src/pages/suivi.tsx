/** Le suivi d’une opération sur un appareil : installation, effacement ou test de disques. */
import { source } from "@donnees";
import { Button, Collapsible, DropdownMenu, LinkButton, Loader, Meter, cn } from "@cloudflare/kumo";
import { ArrowClockwiseIcon, CaretRightIcon, CheckIcon, DotsThreeIcon, DownloadSimpleIcon, XCircleIcon, XIcon } from "@phosphor-icons/react";
import { useCallback, useState, type ReactNode } from "react";
import { TOUCHES_MARQUES } from "../aide.tsx";
import { ErreurApi } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { DisqueSuivi, Etape, FicheAppareil, Issue, SuiviAction } from "../api/types.ts";
import { BadgeIssue, Carte, Confirmation, Details, EnTete, GENRES, Page, Touche, de, nomAppareil } from "../composants.tsx";
import { peut, useMoi } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { taille, typeDisque } from "../releve.ts";
import { aller, lien, useRoute } from "../route.ts";
import { depuis, heureDe, quandExact } from "../temps.ts";
import { FenetreAction, type DemandeAction } from "./actions.tsx";
import { estInstallable, nomSysteme } from "./appareils.tsx";
import { Introuvable } from "./introuvable.tsx";

/** Rien ne changera plus. Une clôture n’en est pas une : l’appareil peut encore annoncer sa fin. */
const TERMINEES: Issue[] = ["success", "failed", "cancelled", "aborted", "skipped"];

export function Suivi({ id }: { id: string }) {
  const { parametres } = useRoute();
  const lire = useCallback(() => source.fiche(id), [id]);
  const { donnees: fiche, erreur } = useLecture(lire, 5000);
  const action = parametres.get("action") ?? fiche?.last_operation?.id;

  if (erreur instanceof ErreurApi && erreur.statut === 404) return <Introuvable />;
  if (!fiche) return <Attente erreur={erreur} />;
  // Windows est réservé à l’appareil sans créer d’opération : la dernière en date est autre chose.
  if (!parametres.has("action") && fiche.display_state === "programmee" && fiche.planned_system?.family === "windows") return <Reserve a={fiche} />;
  if (!action) return <Rien a={fiche} />;
  return <Operation key={action} action={action} fiche={fiche} />;
}

function Operation({ action, fiche }: { action: string; fiche: FicheAppareil }) {
  const lire = useCallback(() => source.suivi(action), [action]);
  const [intervalle, setIntervalle] = useState<number | undefined>(5000);
  const { donnees, erreur } = useLecture(lire, intervalle);
  // Ajusté pendant le rendu, sans effet.
  const voulu = donnees && TERMINEES.includes(donnees.outcome) ? undefined : 5000;
  if (voulu !== intervalle) setIntervalle(voulu);

  if (erreur instanceof ErreurApi && erreur.statut === 404) return <Rien a={fiche} />;
  if (!donnees) return <Attente erreur={erreur} />;
  return <VueSuivi suivi={donnees} fiche={fiche} erreur={erreur} />;
}

function Attente({ erreur }: { erreur: Error | undefined }) {
  return (
    <Page>
      {erreur ? <p role="alert" className="m-0 text-base text-kumo-default">{erreur.message}</p> : <div className="flex justify-center py-14"><Loader aria-label="Chargement du suivi" /></div>}
    </Page>
  );
}

function Reserve({ a }: { a: FicheAppareil }) {
  return (
    <Page>
      <EnTete titre="Windows est réservé à cet appareil" texte={`Démarrez ${nomAppareil(a)} par le réseau pour commencer. Le démarrage et la copie doivent tenir dans l’heure.`}
        actions={<LinkButton href={lien(`/appareils/${a.id}`)} variant="secondary">Voir la fiche</LinkButton>} />
    </Page>
  );
}

function Rien({ a }: { a: FicheAppareil }) {
  const moi = useMoi();
  return (
    <Page>
      <EnTete titre="Aucune opération à suivre" texte={a.display_state === "inventaire" ? "PXE Tools relit le matériel de l’appareil. Il sera prêt à installer dans une à deux minutes." : `Aucune opération n’est prévue sur ${nomAppareil(a)}.`}
        actions={<>
          <LinkButton href={lien(`/appareils/${a.id}`)} variant="secondary">Voir la fiche</LinkButton>
          {estInstallable(a) && peut(moi, "deployments.write") && <LinkButton href={lien(`/appareils/${a.id}/installer`)} variant="primary">Installer un système</LinkButton>}
        </>} />
    </Page>
  );
}

export function VueSuivi({ suivi: s, fiche: a, erreur }: { suivi: SuiviAction; fiche: FicheAppareil; erreur?: Error | undefined }) {
  const [fenetre, setFenetre] = useState<"annuler" | "cloturer" | null>(null);
  const [demande, setDemande] = useState<DemandeAction | null>(null);
  // La fiche ne décrit que sa dernière opération : une plus ancienne ne reprend pas son système.
  const systeme = a.last_operation?.id === s.id ? (a.planned_system ?? (s.outcome === "success" ? a.system : null)) : null;
  const titre = s.kind === "install" && systeme ? `Installation ${de(nomSysteme(systeme))}` : GENRES[s.kind];
  const fiche = `/appareils/${s.device.id}`;

  return (
    <Page className="max-w-[1080px]">
      <EnTete
        titre={titre}
        etiquette={<BadgeIssue issue={s.outcome} />}
        texte={<>Sur <a href={lien(fiche)} className="text-kumo-default underline decoration-kumo-line underline-offset-3 hover:decoration-current">{s.device.name}</a>.{s.created_at && ` Demande faite ${depuis(s.created_at)}.`}</>}
        actions={s.actions.cancel
          ? <Button variant="secondary" onClick={() => setFenetre("annuler")}>Annuler l’installation…</Button>
          : s.actions.close
            ? (
              <DropdownMenu>
                <DropdownMenu.Trigger render={<Button variant="secondary" shape="square" aria-label="Autres actions"><DotsThreeIcon size={18} weight="bold" /></Button>} />
                <DropdownMenu.Content className="min-w-64">
                  {s.downloads.map((journal) => (
                    <DropdownMenu.Item key={journal} icon={DownloadSimpleIcon} onClick={() => source.telechargerJournal(s.id, journal)}>{JOURNAUX[journal]}</DropdownMenu.Item>
                  ))}
                  <DropdownMenu.Item icon={XIcon} onClick={() => setFenetre("cloturer")}>Clôturer le suivi…</DropdownMenu.Item>
                </DropdownMenu.Content>
              </DropdownMenu>
            )
            : undefined}
      />
      {erreur && <p role="alert" className="mt-0 mb-4 text-base text-kumo-danger">Le suivi n’a pas pu être actualisé. {erreur.message}</p>}

      <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_320px]">
        <div className="double-bordure min-w-0">
          <div className="overflow-hidden rounded-[10px] bg-kumo-base ring ring-kumo-line">
            <Maintenant s={s} a={a} systeme={systeme ? nomSysteme(systeme) : undefined} agir={setDemande} />
            <Disques disques={s.disks} a={a} />
            <Etapes etapes={s.steps} />
            {s.events.length > 0 && (
              <Repli titre="Messages reçus de l’appareil">
                <ul className="m-0 flex list-none flex-col gap-1.5 overflow-x-auto bg-kumo-elevated px-5 py-4 font-mono text-xs text-kumo-default sm:px-6">
                  {[...s.events].reverse().map((e, i) => (
                    <li key={i} className={cn("flex gap-4", e.level === "error" && "text-kumo-danger")}>
                      {e.at && <span className="shrink-0 text-kumo-subtle">{heureDe(e.at)}</span>}
                      <span className="break-words">{e.message}</span>
                    </li>
                  ))}
                </ul>
              </Repli>
            )}
            {s.log && (
              <Repli titre="Journal technique" ouvertDepart={s.outcome === "failed"}>
                <pre className="m-0 max-h-96 overflow-auto bg-kumo-elevated px-5 py-4 font-mono text-xs whitespace-pre-wrap text-kumo-default sm:px-6">{s.log}</pre>
              </Repli>
            )}
          </div>
        </div>
        <Carte titre="La demande">
          <Details
            lignes={[
              { libelle: "Opération", valeur: GENRES[s.kind] },
              ...(systeme ? [{ libelle: "Système", valeur: nomSysteme(systeme) }] : []),
              { libelle: "Appareil", valeur: <a className="text-kumo-link" href={lien(fiche)}>{s.device.name}</a> },
              ...(s.created_at ? [{ libelle: "Demandée", valeur: quandExact(s.created_at) }] : []),
              ...(s.author ? [{ libelle: "Par", valeur: s.author }] : []),
              ...(s.ended_at ? [{ libelle: "Terminée", valeur: quandExact(s.ended_at) }] : []),
            ]}
          />
        </Carte>
      </div>

      <Confirmation
        ouvert={fenetre === "annuler"} fermer={() => setFenetre(null)} titre="Annuler cette installation ?" action="Annuler l’installation" retour="La garder" danger
        texte="Elle n’a pas commencé. Le disque reste tel quel, et l’appareil retrouve son état précédent."
        surAction={() => source.annulerSuivi(s.id).then(() => {
          annoncer("Installation annulée", "Rien n’a été modifié sur l’appareil.");
          invalider();
          aller(fiche);
        })}
      />
      <Confirmation
        ouvert={fenetre === "cloturer"} fermer={() => setFenetre(null)} titre="Clôturer le suivi ?" action="Clôturer le suivi" danger
        texte={s.outcome === "pending" && s.kind === "wipe"
          ? "L’effacement n’a pas commencé. Si vous clôturez, l’appareil ne sera pas effacé à son prochain démarrage."
          : <>PXE Tools cessera d’attendre des nouvelles de l’appareil. <strong className="font-medium text-kumo-default">Cela n’arrête pas l’opération</strong> : elle peut continuer sur l’appareil. Allez d’abord voir son écran.</>}
        surAction={() => source.cloturerSuivi(s.id).then(() => {
          annoncer("Suivi clôturé", s.device.name, "default");
          invalider();
        })}
      />
      <FenetreAction demande={demande} fermer={() => setDemande(null)} />
    </Page>
  );
}

const JOURNAUX = { install: "Journal d’installation", ansible: "Journal de configuration" };

/* ------------------------------------------------------- Ce qui se passe maintenant */

function Bloc({ titre, children, actions, ton }: { titre: ReactNode; children: ReactNode; actions?: ReactNode; ton?: "echec" }) {
  return (
    <div className={cn("border-b border-kumo-hairline px-5 py-5 sm:px-6", ton === "echec" && "bg-kumo-danger-tint")} role="status">
      <h2 className="m-0 text-[19px] leading-7 font-semibold tracking-[-0.01em] text-kumo-default">{titre}</h2>
      <div className="mt-1 text-base text-pretty text-kumo-default">{children}</div>
      {actions && <div className="mt-4 flex flex-wrap gap-2">{actions}</div>}
    </div>
  );
}

function Maintenant({ s, a, systeme, agir }: { s: SuiviAction; a: FicheAppareil; systeme: string | undefined; agir: (demande: DemandeAction) => void }) {
  const nom = s.device.name;
  const fiche = `/appareils/${s.device.id}`;
  const journaux = s.downloads.map((journal) => (
    <Button key={journal} variant="ghost" icon={DownloadSimpleIcon} onClick={() => source.telechargerJournal(s.id, journal)}>{JOURNAUX[journal]}</Button>
  ));

  if (s.outcome === "pending") {
    const touche = TOUCHES_MARQUES.find((t) => t.marque === a.vendor)?.touche;
    return (
      <Bloc titre={`Démarrez ${nom} pour commencer`}>
        <p className="m-0">Allumez-le, ou redémarrez-le s’il est déjà allumé. Tout démarre dès que l’appareil passe par le réseau.</p>
        <p className="mt-2 mb-0 text-kumo-subtle">
          Il démarre sur son disque ? Redémarrez-le en appuyant plusieurs fois sur {touche ? <><Touche>{touche}</Touche> (appareils {a.vendor})</> : "la touche du menu de démarrage"}, puis choisissez « Network Boot ».
        </p>
      </Bloc>
    );
  }

  if (s.outcome === "running") {
    const rang = s.steps.findIndex((e) => e.state === "current" || e.state === "waiting");
    return (
      <Bloc titre={rang < 0 ? `${GENRES[s.kind]} en cours` : `Étape ${rang + 1} sur ${s.steps.length} : ${s.steps[rang]!.label.toLowerCase()}`}>
        <p className="m-0">Laissez l’appareil allumé et branché. Vous pouvez quitter cette page.{s.kind === "wipe" && " Un effacement ne s’annule pas."}</p>
        <p className="mt-1 mb-0 text-sm text-kumo-subtle">{s.last_signal_at && `Dernier signal reçu ${depuis(s.last_signal_at)}. `}Cette page s’actualise seule.</p>
      </Bloc>
    );
  }

  if (s.outcome === "success") {
    if (s.kind === "wipe")
      return (
        <Bloc titre="Les disques choisis sont vides" actions={<LinkButton href={lien(`${fiche}/installer`)} variant="primary">Installer un système</LinkButton>}>
          <p className="m-0">Plus aucun fichier n’est à récupérer sur ces disques.</p>
        </Bloc>
      );
    if (s.kind === "disktest")
      return (
        <Bloc titre="Test terminé" actions={<LinkButton href={lien(`${fiche}/disques`)} variant="primary">Voir les résultats</LinkButton>}>
          <p className="m-0">La note et le conseil d’emploi de chaque disque sont dans l’onglet Disques.</p>
        </Bloc>
      );
    return (
      <Bloc titre={<span className="flex items-center gap-2.5"><span className="inline-flex size-6 items-center justify-center rounded-full bg-kumo-success-tint text-kumo-success"><CheckIcon size={14} weight="bold" /></span>{s.kind === "install" ? `${nom} est prêt` : "Opération terminée"}</span>}
        actions={<><LinkButton href={lien(fiche)} variant="primary">Voir la fiche</LinkButton>{s.kind === "install" && <LinkButton href={lien("/installer")} variant="secondary">Installer un autre appareil</LinkButton>}{journaux}</>}>
        <p className="m-0">{s.kind === "install" ? `${systeme ?? "Le système"} est installé.` : "L’appareil a terminé."}</p>
      </Bloc>
    );
  }

  if (s.outcome === "failed") {
    const echec = s.failure;
    const reprise = s.actions.reschedule;
    return (
      <Bloc ton="echec" titre={<span className="flex items-center gap-2.5"><XCircleIcon size={24} weight="fill" className="shrink-0 text-kumo-danger" />{echec?.message ?? "L’opération s’est arrêtée."}</span>}
        actions={<>
          {reprise === "install" && <LinkButton href={lien(`${fiche}/installer`)} variant="primary">Réinstaller…</LinkButton>}
          {(reprise === "wipe" || reprise === "disktest") && (
            <Button variant="primary" onClick={() => agir({ nom: reprise === "wipe" ? "effacer" : "tester", appareil: a })}>{reprise === "wipe" ? "Reprogrammer l’effacement…" : "Reprogrammer le test…"}</Button>
          )}
          {s.kind === "install" && a.actions.rediscover?.allowed && (
            <Button variant="secondary" icon={ArrowClockwiseIcon} onClick={() => agir({ nom: "inventaire", appareil: a })}>Refaire l’inventaire…</Button>
          )}
          {journaux}
        </>}>
        {echec && <p className="m-0">{echec.explanation}</p>}
        {echec?.reported && <p className="mt-2 mb-0">Message de l’appareil : « {echec.reported} »</p>}
        {echec?.disk_erased && <p className="mt-2 mb-0 font-medium">Le disque a déjà été effacé : l’appareil ne démarrera pas tant qu’un système n’est pas installé.</p>}
        {echec && echec.remedies.length > 0 && (
          <>
            <h3 className="mt-4 mb-1.5 text-base font-semibold">Que faire ?</h3>
            <ol className="m-0 flex list-decimal flex-col gap-1 pl-5">
              {echec.remedies.map((remede) => <li key={remede}>{remede}</li>)}
            </ol>
          </>
        )}
      </Bloc>
    );
  }

  if (s.outcome === "closed") {
    const corriger = (status: "installed" | "discovered", texte: string) => () => {
      void executer(source.corrigerEtat(s.device.id, { status }), "État enregistré", texte).then((fait) => fait && aller(fiche));
    };
    return (
      <Bloc titre="Suivi clôturé" actions={<>
        {s.kind === "install" && a.display_state === "inconnu" && a.actions.correct_status?.allowed && (
          <>
            <Button variant="secondary" onClick={corriger("installed", `${nom} est noté installé.`)}>Il est installé</Button>
            <Button variant="secondary" onClick={corriger("discovered", `${nom} est prêt à installer.`)}>Il faut recommencer</Button>
          </>
        )}
        <LinkButton href={lien(fiche)} variant="ghost">Voir la fiche</LinkButton>
      </>}>
        <p className="m-0">PXE Tools ne sait pas comment l’opération s’est terminée. Regardez l’écran {de(nom)}. Si l’appareil annonce lui-même la fin, elle sera enregistrée.</p>
      </Bloc>
    );
  }

  return (
    <Bloc titre="Opération annulée" actions={<LinkButton href={lien(fiche)} variant="secondary">Voir la fiche</LinkButton>}>
      <p className="m-0">PXE Tools n’attend plus de signal de l’appareil.</p>
    </Bloc>
  );
}

/* ---------------------------------------------------------------- Disques et étapes */

const restant = (secondes: number) => (secondes < 3600 ? `${Math.max(1, Math.round(secondes / 60))} min` : `${Math.round(secondes / 3600)} h`);

function Disques({ disques, a }: { disques: DisqueSuivi[]; a: FicheAppareil }) {
  if (!disques.length) return null;
  return (
    <ul aria-label="Avancement par disque" className="m-0 list-none border-b border-kumo-hairline p-0">
      {disques.map((d) => {
        const connu = a.inventory?.disks.find((x) => x.path === d.disk || x.path === `/dev/${d.disk}`);
        return (
          <li key={d.disk} className="border-t border-kumo-hairline px-5 py-4 first:border-t-0 sm:px-6">
            <p className="m-0 text-base font-medium text-kumo-default">{connu ? `${taille(connu.size_bytes)}, ${typeDisque(connu)}` : "Disque"} <span className="donnee font-normal text-kumo-subtle">{d.disk}</span></p>
            <p className="mt-0.5 mb-0 text-sm text-kumo-subtle">{d.mode}</p>
            {d.percent !== null && <Meter label="Avancement" value={d.percent} customValue={`${d.percent} %`} className="mt-2 w-full" indicatorClassName={cn("bg-none", d.percent === 100 ? "bg-kumo-success" : "bg-kumo-contrast")} />}
            {(d.pass !== null || d.bad_blocks !== null || d.eta_seconds !== null) && (
              <p className="chiffres mt-1.5 mb-0 flex flex-wrap gap-x-3 text-sm text-kumo-subtle">
                {d.pass !== null && d.percent !== 100 && <span>Passe {d.pass}</span>}
                {d.bad_blocks !== null && <span className={cn(d.bad_blocks > 0 && "font-medium text-kumo-warning")}>{d.bad_blocks} bloc{d.bad_blocks > 1 ? "s" : ""} défectueux</span>}
                {d.eta_seconds !== null && d.eta_seconds > 0 && <span>Encore environ {restant(d.eta_seconds)}</span>}
              </p>
            )}
          </li>
        );
      })}
    </ul>
  );
}

/** Ce qu’on écrit à droite d’une étape. */
export function momentEtape({ state, at, assumed }: Etape): string {
  if (state === "unreported") return "Non signalée";
  if (state === "waiting") return "En attente";
  if (state === "current") return "En cours";
  if (state === "failed") return "Échec";
  if (state === "unreached") return "Non atteinte";
  if (state === "upcoming" || !at) return "";
  return assumed ? `Supposée à ${heureDe(at)}` : heureDe(at);
}

function Etapes({ etapes }: { etapes: Etape[] }) {
  if (!etapes.length) return null;
  return (
    <ol aria-label="Étapes" className="m-0 list-none px-5 py-5 sm:px-6">
      {etapes.map((e, n) => {
        const faite = e.state === "done" || e.state === "unreported";
        const active = e.state === "current" || e.state === "waiting" || e.state === "failed";
        return (
          <li key={`${e.code} ${n}`} aria-current={active ? "step" : undefined} className="relative flex gap-3.5 pb-4 last:pb-0">
            {n < etapes.length - 1 && <span aria-hidden="true" className={cn("absolute top-6 bottom-0 left-[11px] w-px", faite ? "bg-kumo-success/50" : "bg-kumo-line")} />}
            <span className={cn("relative inline-flex size-[23px] shrink-0 items-center justify-center rounded-full", faite && "bg-kumo-success-tint text-kumo-success", e.state === "failed" && "bg-kumo-danger text-white", !faite && e.state !== "failed" && "bg-kumo-base ring ring-kumo-line")}>
              {faite ? <CheckIcon size={12} weight="bold" aria-label="Terminée" /> : e.state === "failed" ? <XIcon size={12} weight="bold" aria-label="En échec" /> : e.state === "current" ? <Loader size={13} aria-label="En cours" /> : <span className={cn("size-1.5 rounded-full", e.state === "waiting" ? "bg-kumo-warning" : "bg-kumo-fill")} />}
            </span>
            <span className={cn("min-w-0 flex-1 text-base leading-[23px]", active ? "font-semibold text-kumo-default" : faite ? "text-kumo-default" : "text-kumo-subtle")}>{e.label}</span>
            <span className="chiffres shrink-0 text-right text-sm leading-[23px] text-kumo-subtle">{momentEtape(e)}</span>
          </li>
        );
      })}
    </ol>
  );
}

function Repli({ titre, ouvertDepart = false, children }: { titre: string; ouvertDepart?: boolean; children: ReactNode }) {
  const [ouvert, setOuvert] = useState(ouvertDepart);
  return (
    <Collapsible.Root open={ouvert} onOpenChange={setOuvert} className="border-t border-kumo-hairline">
      <Collapsible.Trigger render={<button type="button" className="flex h-11 w-full cursor-pointer items-center gap-2 px-5 text-left text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset sm:px-6"><CaretRightIcon size={12} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />{titre}</button>} />
      <Collapsible.Panel>{children}</Collapsible.Panel>
    </Collapsible.Root>
  );
}
