/** La page ouverte sur le nouveau port : y arriver prouve qu’il fonctionne, il reste à le garder. */
import { Banner, Button, LinkButton, Loader } from "@cloudflare/kumo";
import { useState } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import { creerGarde } from "../envoi.ts";
import { Actions, Cadrage, Carte, SERVEUR, Valeur } from "./cadrage.tsx";
import { adresse, momentDe } from "./nouveau-port.ts";
import { garderPort, lireEssaiPort, Refus } from "./serveur.ts";

const CADENCE = 5000;

export function NouveauPort() {
  const { donnees: essai, erreur } = useLecture(lireEssaiPort, CADENCE);
  const [garde] = useState(creerGarde);
  const [envoi, setEnvoi] = useState(false);
  const [refus, setRefus] = useState<{ titre: string; texte: string; ton: "alert" | "error" }>();

  if (!essai)
    return (
      <Cadrage titre="Nouveau port de la console" sousTitre={SERVEUR}>
        {erreur ? <Carte titre="Impossible de lire l’état de l’essai" texte={erreur.message}><Actions><Button variant="primary" onClick={invalider}>Réessayer</Button></Actions></Carte>
          : <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div>}
      </Cadrage>
    );

  const { port, active, trial } = essai;
  const moment = momentDe(essai, erreur !== undefined);
  const hote = window.location.hostname;
  const reglages = `${adresse(hote, active)}/settings/console`;

  const garder = () => {
    const reponse = garde(() => garderPort(trial?.token ?? ""));
    if (!reponse) return;
    setEnvoi(true);
    setRefus(undefined);
    reponse
      .then(invalider, (e: Error) => {
        const code = e instanceof Refus ? e.code : undefined;
        if (code === "ended") invalider();
        else if (code === "proxmox") setRefus({ ton: "alert", titre: "Attendez la fin des installations", texte: "Une installation ou une préparation de média Proxmox se sert encore de l’ancienne adresse. Recommencez dès qu’elle est finie." });
        else if (code === "not_saved") setRefus({ ton: "error", titre: "Le port n’a pas pu être enregistré", texte: "Rien n’a changé. Vous pouvez recommencer tant que l’essai dure." });
        else setRefus({ ton: "error", titre: "La demande n’a pas abouti", texte: e.message });
      })
      .finally(() => setEnvoi(false));
  };

  return (
    <Cadrage titre="Nouveau port de la console" sousTitre={SERVEUR} pied={moment === "a-confirmer" ? `Sans confirmation dans les deux minutes qui suivent le début de l’essai, la console garde le port ${active}.` : undefined}>
      {moment === "confirme" ? (
        <Carte titre={`La console utilise maintenant le port ${port}`} texte="L’ancienne adresse ne répond plus. Pensez à changer vos favoris.">
          <Actions><LinkButton href="/app/" variant="primary">Ouvrir la console</LinkButton></Actions>
        </Carte>
      ) : moment === "termine" ? (
        <Carte titre="L’essai est terminé" texte={`Personne n’a confirmé à temps, ou l’essai a été annulé. La console garde le port ${active}.`}>
          <Actions><LinkButton href={reglages} variant="primary">Revenir aux réglages</LinkButton></Actions>
        </Carte>
      ) : moment === "autre" ? (
        <Carte titre="Cet essai n’est pas le vôtre" texte={`Un autre administrateur l’a lancé : lui seul peut confirmer le port ${port}.`}>
          <Actions><LinkButton href={reglages} variant="secondary">Revenir aux réglages</LinkButton></Actions>
        </Carte>
      ) : (
        <Carte titre={`Garder le port ${port} ?`} texte="Cette page s’est ouverte : le nouveau port fonctionne depuis votre ordinateur.">
          {refus && <Banner role="alert" className="mb-5" variant={refus.ton} title={refus.titre} description={refus.texte} />}
          <dl className="m-0 overflow-hidden rounded-xl ring ring-kumo-hairline">
            <Valeur libelle="Nouvelle adresse"><span className="donnee break-all whitespace-normal!">{adresse(hote, port)}</span></Valeur>
            <Valeur libelle="Ne répondra plus"><span className="donnee break-all whitespace-normal!">{adresse(hote, active)}</span></Valeur>
          </dl>
          <p className="mt-4 mb-0 text-sm text-pretty text-kumo-subtle">Préparez de nouveau vos médias Proxmox après le changement de port. Ils contiennent l’ancienne adresse.</p>
          <Actions><Button variant="primary" loading={envoi} onClick={garder}>Garder le port {port}</Button></Actions>
        </Carte>
      )}
    </Cadrage>
  );
}
