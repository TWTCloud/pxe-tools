/** Après une réinitialisation : le serveur efface, redémarre, puis rend la main au premier démarrage. */
import { Button, LinkButton, Loader } from "@cloudflare/kumo";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import { Actions, Carte } from "./cadrage.tsx";
import { lireReinitialisation, quitterVers } from "./serveur.ts";

const CADENCE = 2000;

const lire = async () => {
  const etat = await lireReinitialisation();
  if (etat.state === "ready") return quitterVers("/init/code");
  if (etat.state === "idle") return quitterVers("/app/");
  return etat;
};

export function Reinitialisation() {
  const { donnees: etat, erreur } = useLecture(lire, CADENCE);

  if (!etat && !erreur) return <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div>;

  if (etat?.state === "failed")
    return (
      <Carte titre="La réinitialisation s’est interrompue" texte={etat.network_active ? "Le démarrage par le réseau est encore actif : la configuration ne peut pas recommencer." : "Vos données sont effacées, mais d’anciens fichiers de démarrage sont peut-être restés. Vous pouvez reprendre la configuration."}>
        <p className="m-0 text-base text-pretty text-kumo-default">La cause est dans le journal du service <span className="donnee">pxe-tools-worker</span>, sur le serveur.</p>
        <Actions>{etat.network_active ? <Button variant="primary" onClick={invalider}>Vérifier de nouveau</Button> : <LinkButton href="/init/code" variant="primary">Reprendre la configuration</LinkButton>}</Actions>
      </Carte>
    );

  return (
    <Carte titre="TWT Deploy se réinitialise" texte="Gardez cette page ouverte. Elle demandera ensuite le code de configuration.">
      <div className="flex items-start gap-3 rounded-xl px-4 py-3.5 text-base text-kumo-default ring ring-kumo-hairline" role="status">
        <span className="flex h-6 items-center" aria-hidden="true"><Loader size={16} /></span>
        {erreur ? "La console redémarre. Cette page se reconnecte seule." : "Le serveur coupe le démarrage par le réseau et efface les fichiers de démarrage."}
      </div>
    </Carte>
  );
}
