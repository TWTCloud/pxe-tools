/** Le premier démarrage. Le serveur a déjà décidé que cette adresse pouvait s’ouvrir ; elle dit quelle étape montrer. */
import { Button, Loader } from "@cloudflare/kumo";
import type { ReactNode } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import { Actions, Cadrage, Carte, Repere, type Etape } from "./cadrage.tsx";
import { Code } from "./code.tsx";
import { Compte } from "./compte.tsx";
import { ADRESSES } from "./reseau.ts";
import { Reseau } from "./reseau.tsx";
import { lireConfiguration, quitterVers, type Configuration } from "./serveur.ts";
import { Usage } from "./usage.tsx";

const ETAPES: Etape[] = [{ titre: "Accès au serveur", valeur: "Code accepté" }, { titre: "Votre compte" }, { titre: "Usage", adresse: "/init/usage" }, { titre: "Réseau", adresse: "/init/network?usage=reseau" }, { titre: "Vérification" }];

export function Entree({ duLien }: { duLien: string | undefined }) {
  switch (window.location.pathname) {
    case "/init/usage":
    case "/init/network":
      return <Reglages />;
    case "/init/admin":
      return <Ecran etapes={ETAPES} etape={1}><Compte /></Ecran>;
    default:
      return <Ecran etapes={ETAPES} etape={0} pied="PXE Tools installe des systèmes sur vos appareils par le réseau, sans clé USB. Quelques questions, puis la console s’ouvre."><Code duLien={duLien} /></Ecran>;
  }
}

function Ecran({ etapes, etape, pied, children }: { etapes: Etape[]; etape: number; pied?: string; children: ReactNode }) {
  return (
    <Cadrage titre="Premier démarrage" sousTitre={<>Serveur <span className="donnee">{window.location.hostname}</span></>} etapes={<Repere etapes={etapes} etape={etape} />} pied={pied}>
      {children}
    </Cadrage>
  );
}

const parametres = new URLSearchParams(typeof window === "undefined" ? "" : window.location.search);

/** L’étape du réseau suppose un usage : après une reconnexion, on le redemande plutôt que de le deviner. */
async function lireEtape(): Promise<Configuration> {
  const configuration = await lireConfiguration();
  const sansReseau = configuration.network === null || configuration.network.role === "console";
  if (window.location.pathname === "/init/network" && sansReseau && parametres.get("usage") !== "reseau") return quitterVers("/init/usage?reprise=1");
  return configuration;
}

function Reglages() {
  const { donnees: configuration, erreur } = useLecture(lireEtape);
  const reseau = window.location.pathname === "/init/network";
  const role = configuration?.network?.role;
  const etapes = ETAPES.map((e, i): Etape => ({ ...e, ...(i === 1 ? { valeur: configuration?.user } : i === 2 ? { valeur: "Installer par le réseau" } : i === 3 && role && role !== "console" ? { valeur: ADRESSES[role] } : {}) }));
  return (
    <Ecran etapes={etapes} etape={reseau ? 3 : 2} pied={reseau ? "Rien ne change sur votre réseau avant la dernière étape." : "Vous pourrez changer d’avis dans les réglages."}>
      {configuration ? (reseau ? <Reseau configuration={configuration} /> : <Usage configuration={configuration} reprise={parametres.has("reprise")} />)
        : erreur ? <Carte titre="Impossible de lire la configuration" texte={erreur.message}><Actions><Button variant="primary" onClick={invalider}>Réessayer</Button></Actions></Carte>
        : <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div>}
    </Ecran>
  );
}
