/** Ce que la personne vient faire : la réponse décide si l’étape du réseau existe. */
import { Banner } from "@cloudflare/kumo";
import { EyeIcon, NetworkIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { creerGarde } from "../envoi.ts";
import { Carte, Choix } from "./cadrage.tsx";
import { garderReseau, type Configuration } from "./serveur.ts";

export const RESEAU = "/init/network?usage=reseau";

export function Usage({ configuration, reprise }: { configuration: Configuration; reprise: boolean }) {
  const [garde] = useState(creerGarde);
  const [envoi, setEnvoi] = useState(false);
  const [echec, setEchec] = useState<string>();
  const role = configuration.network?.role;

  const decouvrir = () => {
    const reponse = garde(() => garderReseau({ role: "console" }));
    if (!reponse) return;
    setEnvoi(true);
    setEchec(undefined);
    reponse.then(
      ({ next }) => window.location.assign(next),
      (erreur: Error) => {
        setEnvoi(false);
        setEchec(erreur.message);
      },
    );
  };

  return (
    <Carte titre="Que voulez-vous faire avec TWT Deploy ?">
      {echec ? <Banner role="alert" className="mb-5" variant="error" title="Votre choix n’a pas été enregistré" description={echec} />
        : reprise && <Banner className="mb-5" title="Vous reprenez où vous en étiez" description="Votre compte est créé. Il reste à dire à TWT Deploy comment travailler." />}
      <ul className="m-0 flex list-none flex-col gap-2 p-0">
        <Choix icone={<NetworkIcon size={18} />} titre="Installer des appareils par le réseau" texte="Ordinateurs et serveurs branchés au même réseau que ce serveur." choisi={role !== undefined && role !== "console"} bloque={envoi} surClic={() => window.location.assign(RESEAU)} />
        <Choix icone={<EyeIcon size={18} />} titre="Découvrir la console d’abord" texte="TWT Deploy ne touche pas au réseau tant que vous ne l’activez pas." choisi={role === "console"} bloque={envoi} surClic={decouvrir} />
      </ul>
    </Carte>
  );
}
