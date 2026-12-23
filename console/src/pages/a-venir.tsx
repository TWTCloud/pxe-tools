/** Les écrans pas encore portés depuis la maquette renvoient à l’ancienne console ; chaque tranche les remplace. */
import { LinkButton } from "@cloudflare/kumo";
import type { ReactNode } from "react";
import { EnTete, Page } from "../composants.tsx";

export function AVenir({ titre, etiquette, texte }: { titre: string; etiquette?: ReactNode; texte?: string }) {
  return (
    <Page>
      <EnTete titre={titre} etiquette={etiquette} texte={texte} />
      <p className="mt-0 mb-4 text-base text-kumo-default">Cet écran n’est pas encore dans la nouvelle console.</p>
      <LinkButton href="/admin/" variant="primary">Ouvrir l’ancienne console</LinkButton>
    </Page>
  );
}
