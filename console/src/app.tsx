import { source } from "@donnees";
import { useLecture } from "./api/lecture.ts";
import { Coquille, TITRES } from "./coquille.tsx";
import { AVenir, Appareils } from "./pages/a-venir.tsx";
import { Introuvable } from "./pages/introuvable.tsx";
import { RechercheRapide } from "./recherche.tsx";
import { useRoute } from "./route.ts";

export function App() {
  return (
    <>
      <Coquille>
        <Ecran />
      </Coquille>
      <RechercheRapide />
    </>
  );
}

function Ecran() {
  const { segments } = useRoute();
  const [racine, identifiant, sous] = segments;
  const surAppareil = racine === "appareils" && identifiant !== undefined;
  const appareils = useLecture(surAppareil ? source.appareils : null).donnees;

  if (!racine) return <AVenir titre="Accueil" />;
  if (racine === "appareils" && identifiant === undefined) return <Appareils />;
  if (surAppareil) {
    if (appareils && !appareils.some((a) => a.id === identifiant)) return <Introuvable />;
    return <AVenir titre={sous === "suivi" ? "Suivi de l’installation" : sous === "operation" ? "Suivi de l’opération" : sous === "installer" ? "Installer un système" : "Appareil"} />;
  }
  const titre = TITRES[racine === "systemes" && identifiant && identifiant in TITRES ? identifiant : racine];
  return titre ? <AVenir titre={titre} /> : <Introuvable />;
}
