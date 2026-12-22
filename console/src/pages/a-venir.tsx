/** Les écrans pas encore portés depuis la maquette renvoient à l’ancienne console ; chaque tranche les remplace. */
import { LinkButton } from "@cloudflare/kumo";
import { useState, type ReactNode } from "react";
import { AideDemarrage } from "../aide.tsx";
import { BoutonDoc, EnTete, Page } from "../composants.tsx";

export function AVenir({ titre, etiquette, texte }: { titre: string; etiquette?: ReactNode; texte?: string }) {
  return (
    <Page>
      <EnTete titre={titre} etiquette={etiquette} texte={texte} />
      <p className="mt-0 mb-4 text-base text-kumo-default">Cet écran n’est pas encore dans la nouvelle console.</p>
      <LinkButton href="/admin/" variant="primary">Ouvrir l’ancienne console</LinkButton>
    </Page>
  );
}

/** La liste viendra avec U1 ; l’aide au démarrage par le réseau est déjà là. */
export function Appareils() {
  const [aide, setAide] = useState(false);
  return (
    <>
      <AVenir
        titre="Appareils"
        etiquette={<BoutonDoc surClic={() => setAide(true)}>Comment ça marche ?</BoutonDoc>}
        texte="Les ordinateurs que PXE Tools a vus sur le réseau. Démarrez-en un par le réseau : il s’ajoute ici tout seul."
      />
      <AideDemarrage ouvert={aide} fermer={() => setAide(false)} />
    </>
  );
}
