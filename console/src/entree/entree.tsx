/** Les écrans montrés avant toute session. Le serveur a déjà décidé que cette adresse pouvait s’ouvrir. */
import { Cadrage, Repere } from "./cadrage.tsx";
import { Code } from "./code.tsx";

const ETAPES = ["Accès au serveur", "Votre compte", "Usage", "Réseau", "Vérification"];

export function Entree({ duLien }: { duLien: string | undefined }) {
  return (
    <Cadrage
      titre="Premier démarrage"
      sousTitre={<>Serveur <span className="donnee">{window.location.hostname}</span></>}
      etapes={<Repere etapes={ETAPES} etape={0} />}
      pied="PXE Tools installe des systèmes sur vos appareils par le réseau, sans clé USB. Quelques questions, puis la console s’ouvre."
    >
      <Code duLien={duLien} />
    </Cadrage>
  );
}
