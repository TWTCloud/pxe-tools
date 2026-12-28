/** Les mises à jour du paquet, le redémarrage du serveur et l’état des services. */
import { source } from "@donnees";
import { Button, Select, Switch, cn } from "@cloudflare/kumo";
import { useState } from "react";
import { ErreurApi } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { EtatMisesAJour, PhaseMiseAJour, ServiceServeur } from "../api/types.ts";
import { Confirmation } from "../composants.tsx";
import { peut, useMoi, voit } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { lien } from "../route.ts";
import { Attente, Ligne, Section } from "./communs.tsx";

const EN_COURS: PhaseMiseAJour[] = ["queued", "checking", "install_queued", "installing", "reboot_queued", "rebooting"];
const PAQUETS: Record<string, string> = { "pxe-tools": "TWT Deploy", "pxe-tools-ansible": "Module Ansible" };

export const enCours = (phase: PhaseMiseAJour) => EN_COURS.includes(phase);

const derniereRecherche = (secondes: number) =>
  secondes > 0 ? `Dernière recherche le ${new Date(secondes * 1000).toLocaleString("fr-FR", { dateStyle: "long", timeStyle: "short" })}.` : "Aucune recherche pour l’instant.";

export function MisesAJour() {
  const moi = useMoi();
  const paquets = voit(moi, "updates");
  return (
    <Section id="mises-a-jour" corps="p-0">
      {paquets && <Paquets />}
      {peut(moi, "settings.read") && <Services />}
    </Section>
  );
}

function Paquets() {
  const [suivi, setSuivi] = useState(false);
  const { donnees: etat, erreur } = useLecture(source.misesAJour, suivi ? 3000 : undefined);
  // Ajusté pendant le rendu : la cadence découle de la dernière réponse.
  if (etat && enCours(etat.phase) !== suivi) setSuivi(enCours(etat.phase));
  if (erreur instanceof ErreurApi && erreur.statut === 404)
    return <Ligne titre="TWT Deploy" texte="Cette installation ne se met pas à jour par les paquets : remplacez son image de conteneur." />;
  if (!etat) return <Attente erreur={erreur} />;
  return <EtatPaquets etat={etat} />;
}

export function EtatPaquets({ etat }: { etat: EtatMisesAJour }) {
  const [fenetre, setFenetre] = useState<"installer" | "redemarrer" | null>(null);
  const fermer = () => setFenetre(null);
  const occupe = enCours(etat.phase);
  const demander = (envoi: () => Promise<unknown>, succes: string) => async () => {
    await envoi();
    annoncer(succes);
    invalider();
  };
  return (
    <>
      <Ligne
        titre={`TWT Deploy ${etat.installed["pxe-tools"] ?? ""}`}
        texte={<><span role="status">{etat.message}</span> {derniereRecherche(etat.checked_at)}</>}
      >
        <span className="flex flex-wrap items-center gap-2">
          {etat.available && !occupe && <Button size="sm" variant="primary" onClick={() => setFenetre("installer")}>Voir la mise à jour</Button>}
          <Button size="sm" variant="secondary" disabled={occupe} onClick={() => void executer(source.rechercherMisesAJour(), "Recherche lancée")}>Rechercher</Button>
        </span>
      </Ligne>
      {etat.progress !== null && <progress className="w-full px-4" max={100} value={etat.progress} aria-label="Avancement de l’installation" />}
      {etat.blockers.length > 0 && (
        <Ligne titre="Ce qui a bloqué la dernière tentative" texte={
          <ul className="m-0 mt-1 flex list-none flex-col gap-1 p-0">
            {etat.blockers.map((b) => <li key={b.href}><a className="text-kumo-link" href={lien(b.app)}>{b.title}</a>{b.detail ? ` : ${b.detail}` : ""}</li>)}
          </ul>
        } />
      )}
      {etat.reboot_required && (
        <Ligne titre="Redémarrage du serveur nécessaire" texte="Une mise à jour ne prendra effet qu’après le redémarrage.">
          <Button size="sm" variant="secondary-destructive" onClick={() => setFenetre("redemarrer")}>Redémarrer…</Button>
        </Ligne>
      )}
      <Ligne titre="Versions proposées" texte={etat.channel === "stable" ? "Seulement les versions éprouvées." : "Les nouveautés en avance, avec plus de risques de panne."}>
        <Select aria-label="Versions proposées" size="sm" disabled={occupe} value={etat.channel} onValueChange={(v) => void executer(source.choisirCanal(v === "test" ? "test" : "stable"), "Réglage enregistré")} items={{ stable: "Stables", test: "De test" }} />
      </Ligne>
      <Ligne titre="Recherche automatique" texte="Le serveur regarde de lui-même s’il existe une nouvelle version. Il n’installe rien sans vous.">
        <Switch size="sm" aria-label="Recherche automatique des mises à jour" checked={etat.auto_check} onCheckedChange={(v) => void executer(source.rechercheAutomatique(v), "Réglage enregistré")} />
      </Ligne>
      <Confirmation ouvert={fenetre === "installer"} fermer={fermer} titre="Installer la mise à jour ?" action="Installer" surAction={demander(() => source.installerMisesAJour(etat.plan), "Installation demandée")}
        texte="La console peut être indisponible quelques instants pendant l’installation.">
        <ul className="m-0 flex list-none flex-col gap-1 p-0 text-base">
          {Object.entries(etat.candidates).map(([paquet, version]) => (
            <li key={paquet}>{PAQUETS[paquet] ?? paquet} : {etat.installed[paquet] ?? "absent"} → <span className="donnee">{version}</span></li>
          ))}
        </ul>
        <a className="text-kumo-link" href={etat.release_notes} target="_blank" rel="noopener noreferrer">Notes de version</a>
      </Confirmation>
      <Confirmation ouvert={fenetre === "redemarrer"} fermer={fermer} danger titre="Redémarrer le serveur ?" action="Redémarrer" surAction={demander(source.redemarrerServeur, "Redémarrage demandé")}
        texte="La console et le démarrage par le réseau sont coupés pendant le redémarrage." />
    </>
  );
}

const POINTS: Record<string, string> = { success: "bg-kumo-success", danger: "bg-kumo-danger", warning: "bg-kumo-warning", pending: "bg-kumo-warning" };

function Services() {
  const { donnees, erreur } = useLecture(source.services, 30_000);
  if (!donnees) return <Attente erreur={erreur} />;
  return <Ligne titre="État des services" texte={<ListeServices services={donnees.services} />} />;
}

export function ListeServices({ services }: { services: ServiceServeur[] }) {
  return (
    <ul className="m-0 mt-1.5 grid list-none gap-x-6 gap-y-1.5 p-0 sm:grid-cols-2">
      {services.map((s) => (
        <li key={s.id} className="flex items-center gap-2">
          <span aria-hidden="true" className={cn("size-2 shrink-0 rounded-full", POINTS[s.tone] ?? "bg-kumo-fill")} />
          <span><span className="text-kumo-default">{s.name}</span> : {s.state}{s.details ? `, ${s.details}` : ""}</span>
        </li>
      ))}
    </ul>
  );
}
