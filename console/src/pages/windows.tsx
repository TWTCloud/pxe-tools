/** Windows est réservé à un appareil sans créer d’opération : son avancement se lit sur la fiche. */
import { source } from "@donnees";
import { Banner, LinkButton } from "@cloudflare/kumo";
import { DownloadSimpleIcon, WindowsLogoIcon } from "@phosphor-icons/react";
import type { AffectationWindows, FicheAppareil } from "../api/types.ts";
import { nomAppareil } from "../composants.tsx";
import { executer } from "../envoi.ts";
import { lien } from "../route.ts";
import { heureDe } from "../temps.ts";
import { nomSysteme } from "./appareils.tsx";
import { BoutonEnvoi, EMPILEE } from "./pieces-fiche.tsx";

type Affectation = NonNullable<AffectationWindows["assignment"]>;

/** Windows sans playbook ne crée pas d’opération : la fiche peut garder le système qu’il a remplacé. */
export const ancienSysteme = (a: FicheAppareil) => (a.system && a.system.family !== "windows" ? a.system : null);

export function BanniereWindows({ a, affectation: w, maintenant = Date.now() }: { a: FicheAppareil; affectation: Affectation; maintenant?: number }) {
  const depasse = w.expires_at !== null && Date.parse(w.expires_at) < maintenant;
  const reglages = `${w.unattended ? "Windows se configure seul." : "Répondez à l’assistant de Windows sur l’écran de l’appareil."}${w.playbook ? ` Le playbook « ${w.playbook} » sera lancé ensuite.` : ""}`;

  if (w.first_boot) {
    const ancien = a.display_state === "installe" ? ancienSysteme(a) : null;
    return (
      <Banner className={EMPILEE} icon={<WindowsLogoIcon size={18} />} title={`${w.label} a démarré sur cet appareil`}
        description={`Le premier démarrage sur le disque est confirmé. ${ancien ? `La fiche affiche encore l’ancien système, ${nomSysteme(ancien)}.` : "Notez l’appareil comme installé."}`}
        action={!ancien && a.actions.correct_status?.allowed ? <LinkButton href={lien(`/appareils/${a.id}/reglages`)} size="sm" variant="secondary">Corriger son état</LinkButton> : undefined} />
    );
  }
  if (w.applied)
    return <Banner className={EMPILEE} icon={<DownloadSimpleIcon size={18} />} title={`${w.label} est copié sur le disque`} description={`Le redémarrage sur le disque est demandé. TWT Deploy attend le premier démarrage de Windows. ${reglages}`} />;
  if (depasse)
    return (
      <Banner className={EMPILEE} variant="alert" title={`${w.label} n’a pas été installé à temps`}
        description={`${w.served ? "L’appareil a démarré l’installation, mais la copie n’a pas été confirmée dans l’heure." : "L’appareil n’a pas démarré par le réseau dans l’heure."} Préparez à nouveau l’installation.`}
        action={!w.served && <Retirer a={a} />} />
    );
  if (w.served)
    return <Banner className={EMPILEE} icon={<DownloadSimpleIcon size={18} />} title={`${w.label} s’installe`} description={`L’appareil a démarré le programme d’installation. ${reglages}`} />;
  return (
    <Banner className={EMPILEE} variant="alert" icon={<WindowsLogoIcon size={18} />} title={`${w.label} sera installé au prochain démarrage`}
      description={`Démarrez l’appareil par le réseau${w.expires_at ? ` avant ${heureDe(w.expires_at)}` : ""}. ${reglages} Une seule installation de Windows se prépare à la fois : en préparer une autre remplace celle-ci.`}
      action={<Retirer a={a} />} />
  );
}

const Retirer = ({ a }: { a: FicheAppareil }) => (
  <BoutonEnvoi variant="secondary" envoyer={() => executer(source.retirerWindows(a.id), "Installation de Windows retirée", nomAppareil(a))}>Retirer</BoutonEnvoi>
);
