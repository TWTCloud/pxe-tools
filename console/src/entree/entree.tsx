/** Le premier démarrage. Le serveur a déjà décidé que cette adresse pouvait s’ouvrir ; elle dit quelle étape montrer. */
import { Button, Loader } from "@cloudflare/kumo";
import type { ReactNode } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import { Actions, Cadrage, Carte, Repere, SERVEUR, type Etape } from "./cadrage.tsx";
import { Code } from "./code.tsx";
import { Compte } from "./compte.tsx";
import { Connexion } from "./connexion.tsx";
import { ADRESSES } from "./reseau.ts";
import { Git } from "./git.tsx";
import { MiseAJour } from "./mise-a-jour.tsx";
import { NouveauPort } from "./nouveau-port.tsx";
import { Reinitialisation } from "./reinitialisation.tsx";
import { Reseau } from "./reseau.tsx";
import { lireConfiguration, lireSonde, quitterVers, type Configuration, type Sonde } from "./serveur.ts";
import { Usage } from "./usage.tsx";
import { Verification } from "./verification.tsx";

const ETAPES: Etape[] = [{ titre: "Accès au serveur", valeur: "Code accepté" }, { titre: "Votre compte" }, { titre: "Usage", adresse: "/init/usage" }, { titre: "Réseau", adresse: "/init/network?usage=reseau" }, { titre: "Vérification" }];

export function Entree({ duLien }: { duLien: string | undefined }) {
  // Le serveur n’ouvre `/init` que pour un premier démarrage ou une réinitialisation : son état les départage.
  if (window.location.pathname === "/init" && !duLien) return <Cadrage titre="Réinitialisation" sousTitre={SERVEUR}><Reinitialisation /></Cadrage>;
  switch (window.location.pathname) {
    case "/login":
      return <Cadrage titre="Console d’administration" sousTitre={SERVEUR}><Connexion /></Cadrage>;
    case "/settings/console":
      return <NouveauPort />;
    case "/init/usage":
    case "/init/network":
    case "/init/done":
    case "/init/git":
      return <Reglages />;
    case "/init/update":
      return <Ecran etapes={ETAPES} etape={0}><MiseAJour /></Ecran>;
    case "/init/admin":
      return <Ecran etapes={ETAPES} etape={1}><Compte /></Ecran>;
    default:
      return <Ecran etapes={ETAPES} etape={0} pied="TWT Deploy installe des systèmes sur vos appareils par le réseau, sans clé USB. Quelques questions, puis la console s’ouvre."><Code duLien={duLien} /></Ecran>;
  }
}

function Ecran({ etapes, etape, pied, children }: { etapes: Etape[]; etape: number; pied?: string | undefined; children: ReactNode }) {
  return (
    <Cadrage titre="Premier démarrage" sousTitre={SERVEUR} etapes={<Repere etapes={etapes} etape={etape} />} pied={pied}>
      {children}
    </Cadrage>
  );
}

const parametres = new URLSearchParams(typeof window === "undefined" ? "" : window.location.search);

/** L’étape du réseau suppose un usage : après une reconnexion, on le redemande plutôt que de le deviner. */
async function lireEtape(): Promise<Configuration & { sonde?: Sonde | null }> {
  if (window.location.pathname === "/init/git") {
    const [configuration, sonde] = await Promise.all([lireConfiguration(), lireSonde()]);
    return { ...configuration, sonde };
  }
  const configuration = await lireConfiguration();
  const sansReseau = configuration.network === null || configuration.network.role === "console";
  if (window.location.pathname === "/init/network" && sansReseau && parametres.get("usage") !== "reseau") return quitterVers("/init/usage?reprise=1");
  return configuration;
}

function Reglages() {
  const { donnees: configuration, erreur } = useLecture(lireEtape);
  const etape = { "/init/usage": 2, "/init/network": 3 }[window.location.pathname] ?? 4;
  return (
    <Ecran {...reperes(configuration, etape)} pied={etape === 3 ? "Rien ne change sur votre réseau avant la dernière étape." : etape === 2 ? "Vous pourrez changer d’avis dans les réglages." : undefined}>
      {configuration ? (etape === 2 ? <Usage configuration={configuration} reprise={parametres.has("reprise")} /> : etape === 3 ? <Reseau configuration={configuration} /> : configuration.sonde !== undefined ? <Git configuration={configuration} sonde={configuration.sonde} /> : <Verification configuration={configuration} />)
        : erreur ? <Carte titre="Impossible de lire la configuration" texte={erreur.message}><Actions><Button variant="primary" onClick={invalider}>Réessayer</Button></Actions></Carte>
        : <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div>}
    </Ecran>
  );
}

/** Les réponses déjà données. Sans démarrage par le réseau, l’étape du réseau n’existe pas. */
function reperes(configuration: Configuration | undefined, etape: number): { etapes: Etape[]; etape: number } {
  const role = configuration?.network?.role;
  const [acces, compte, usage, reseau, verification] = ETAPES as [Etape, Etape, Etape, Etape, Etape];
  const debut = [acces, { ...compte, valeur: configuration?.user }];
  if (etape === 4 && role === "console") return { etapes: [...debut, { ...usage, valeur: "Découvrir la console" }, verification], etape: 3 };
  return { etapes: [...debut, { ...usage, valeur: "Installer par le réseau" }, { ...reseau, valeur: role && role !== "console" ? ADRESSES[role] : undefined }, verification], etape };
}
