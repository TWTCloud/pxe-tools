import { source } from "@donnees";
import { useLecture } from "./api/lecture.ts";
import { Coquille, TITRES, useTheme } from "./coquille.tsx";
import { MoiContexte } from "./droits.ts";
import { AVenir } from "./pages/a-venir.tsx";
import { Appareils } from "./pages/appareils.tsx";
import { Fiche, estOnglet } from "./pages/fiche.tsx";
import { ChoisirAppareil, Installer } from "./pages/installer.tsx";
import { Introuvable } from "./pages/introuvable.tsx";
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

// Sans prototype : une adresse comme « #/appareils/x/constructor » n’a pas de titre.
const SUITES: Record<string, string> = Object.assign(Object.create(null) as Record<string, string>, {
  suivi: "Suivi de l’installation", operation: "Suivi de l’opération",
});

function Ecran() {
  const { segments } = useRoute();
  const [racine, identifiant, sous = "", reste] = segments;

  if (!racine) return <AVenir titre="Accueil" />;
  if (racine === "appareils") {
    if (identifiant === undefined) return <Appareils />;
    if (reste !== undefined) return <Introuvable />;
    if (estOnglet(sous)) return <Fiche key={identifiant} id={identifiant} />;
    const suite = SUITES[sous];
    return suite ? <AVenir titre={suite} /> : <Introuvable />;
  }
  const titre = TITRES[racine === "systemes" && identifiant && identifiant in TITRES ? identifiant : racine];
  return titre ? <AVenir titre={titre} /> : <Introuvable />;
}
