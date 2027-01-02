import { source } from "@donnees";
import { useLecture } from "./api/lecture.ts";
import { Coquille, useTheme } from "./coquille.tsx";
import { MoiContexte } from "./droits.ts";
import { Catalogue } from "./pages/catalogue.tsx";
import { Compte } from "./pages/compte.tsx";
import { Accueil } from "./pages/accueil.tsx";
import { Activite } from "./pages/activite.tsx";
import { Appareils } from "./pages/appareils.tsx";
import { FicheApplicationInstallee } from "./pages/application.tsx";
import { ApplicationsInstallees } from "./pages/applications-installees.tsx";
import { Fiche, estOnglet } from "./pages/fiche.tsx";
import { ChoisirAppareil, Installer } from "./pages/installer.tsx";
import { Introuvable } from "./pages/introuvable.tsx";
import { PageModele } from "./pages/modele.tsx";
import { Modeles } from "./pages/modeles.tsx";
import { Suivi } from "./pages/suivi.tsx";
import { Reglages } from "./pages/reglages.tsx";
import { Systemes } from "./pages/systemes.tsx";
import { RechercheRapide } from "./recherche.tsx";
import { useRoute } from "./route.ts";

export function App() {
  const moi = useLecture(source.moi).donnees;
  const { segments } = useRoute();
  useTheme();
  const [racine, identifiant, sous, reste] = segments;
  // L’installation prend tout l’écran : ni menu ni barre.
  const installation = racine === "installer" && !identifiant ? <ChoisirAppareil />
    : racine === "appareils" && identifiant && sous === "installer" && reste === undefined ? <Installer key={identifiant} id={identifiant} />
    : null;
  return (
    <MoiContexte value={moi}>
      {installation ?? (
        <Coquille>
          <Ecran />
        </Coquille>
      )}
      <RechercheRapide />
    </MoiContexte>
  );
}

function Ecran() {
  const { segments } = useRoute();
  const [racine, identifiant, sous = "", reste] = segments;

  if (!racine) return <Accueil />;
  if (racine === "reglages") return sous === "" ? <Reglages /> : <Introuvable />;
  if (racine === "compte") return identifiant === undefined || (identifiant === "jetons" && sous === "") ? <Compte /> : <Introuvable />;
  if (racine === "activite") {
    const valide = identifiant === undefined || (identifiant === "serveur" && reste === undefined);
    return valide ? <Activite /> : <Introuvable />;
  }
  if (racine === "applications" && sous === "") {
    if (identifiant === undefined) return <ApplicationsInstallees />;
    if (/^\d+$/.test(identifiant)) return <FicheApplicationInstallee key={identifiant} id={identifiant} />;
  }
  if (racine === "appareils") {
    if (identifiant === undefined) return <Appareils />;
    if (reste !== undefined) return <Introuvable />;
    if (estOnglet(sous)) return <Fiche key={identifiant} id={identifiant} />;
    return sous === "suivi" || sous === "operation" ? <Suivi key={identifiant} id={identifiant} /> : <Introuvable />;
  }
  if (racine === "systemes" && identifiant === "modeles" && sous !== "") {
    return /^\d+$/.test(sous) && segments.length <= 4 ? <PageModele key={sous} id={sous} section={reste} /> : <Introuvable />;
  }
  if (racine === "systemes" && sous === "") {
    if (identifiant === undefined) return <Systemes />;
    if (identifiant === "catalogue") return <Catalogue />;
    if (identifiant === "modeles") return <Modeles />;
  }
  return <Introuvable />;
}
