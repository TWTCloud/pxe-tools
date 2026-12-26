/** La page ouverte sur le nouveau port : y arriver prouve qu’il fonctionne, il reste à le garder. */
import { Banner, Button, LinkButton } from "@cloudflare/kumo";
import { useState } from "react";
import { Actions, Cadrage, CarteChoix } from "../cadrage.tsx";
import { SelecteurEtat } from "../etats.tsx";
import { lien, remplacer, useRoute } from "../route.ts";

const ANCIENNE = "https://192.0.2.10";
const NOUVELLE = "https://192.0.2.10:8443";

const ETATS = [{ titre: "Nouveau port", etats: [
  { chemin: "/nouveau-port", libelle: "À confirmer" },
  { chemin: "/nouveau-port?etat=confirme", libelle: "Confirmé" },
  { chemin: "/nouveau-port?etat=termine", libelle: "Essai terminé" },
  { chemin: "/nouveau-port?etat=proxmox", libelle: "Opération en cours" },
  { chemin: "/nouveau-port?etat=echec", libelle: "Enregistrement échoué" },
  { chemin: "/nouveau-port?etat=autre", libelle: "Essai d’un autre administrateur" },
] }];

export function NouveauPort() {
  const etat = useRoute().parametres.get("etat");
  return (
    <Cadrage titre="Nouveau port de la console" sousTitre={<>Serveur <span className="donnee">192.0.2.10</span></>} outils={<SelecteurEtat groupes={ETATS} />}
      pied={!etat || etat === "proxmox" || etat === "echec" ? "Sans confirmation dans les deux minutes qui suivent le début de l’essai, la console garde le port 443." : undefined}>
      <Contenu key={etat} etat={etat} />
    </Cadrage>
  );
}

function Contenu({ etat }: { etat: string | null }) {
  const [envoi, setEnvoi] = useState(false);
  const confirmer = () => { setEnvoi(true); window.setTimeout(() => remplacer("/nouveau-port?etat=confirme"), 800); };

  if (etat === "confirme")
    return (
      <CarteChoix titre="La console utilise maintenant le port 8443" texte="L’ancienne adresse ne répond plus. Pensez à changer vos favoris.">
        <Actions><LinkButton href={lien("/")} variant="primary">Ouvrir la console</LinkButton></Actions>
      </CarteChoix>
    );
  if (etat === "termine")
    return (
      <CarteChoix titre="L’essai est terminé" texte="Personne n’a confirmé à temps, ou l’essai a été annulé. La console garde le port 443.">
        <Actions><LinkButton href={lien("/reglages/acces")} variant="primary">Revenir aux réglages</LinkButton></Actions>
      </CarteChoix>
    );
  if (etat === "autre")
    return (
      <CarteChoix titre="Cet essai n’est pas le vôtre" texte="Un autre administrateur l’a lancé : lui seul peut confirmer le port 8443.">
        <Actions><LinkButton href={lien("/reglages/acces")} variant="secondary">Revenir aux réglages</LinkButton></Actions>
      </CarteChoix>
    );

  return (
    <CarteChoix titre="Garder le port 8443 ?" texte="Cette page s’est ouverte : le nouveau port fonctionne depuis votre ordinateur.">
      {etat === "proxmox" && <Banner className="mb-5" variant="alert" title="Attendez la fin des installations" description="Une installation ou une préparation de Proxmox VE se sert encore de l’ancienne adresse. Recommencez dès qu’elle est finie." />}
      {etat === "echec" && <Banner className="mb-5" variant="error" title="Le port n’a pas pu être enregistré" description="Rien n’a changé. Vous pouvez recommencer tant que l’essai dure." />}
      <dl className="m-0 overflow-hidden rounded-xl ring ring-kumo-hairline">
        {[["Nouvelle adresse", NOUVELLE], ["Ne répondra plus", ANCIENNE]].map(([libelle, valeur]) => (
          <div key={libelle} className="flex flex-wrap gap-x-4 border-t border-kumo-hairline px-4 py-2.5 text-base first:border-t-0">
            <dt className="w-36 shrink-0 text-kumo-subtle">{libelle}</dt>
            <dd className="m-0 text-kumo-default"><span className="donnee">{valeur}</span></dd>
          </div>
        ))}
      </dl>
      <p className="mt-4 mb-0 text-sm text-pretty text-kumo-subtle">Si vous avez préparé Proxmox VE, il faudra le préparer de nouveau : il contient l’ancienne adresse.</p>
      <Actions><Button variant="primary" loading={envoi} onClick={confirmer}>Garder le port 8443</Button></Actions>
    </CarteChoix>
  );
}
