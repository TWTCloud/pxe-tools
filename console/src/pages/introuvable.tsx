import { LinkButton } from "@cloudflare/kumo";
import { EnTete, Page } from "../composants.tsx";
import { lien } from "../route.ts";

export function Introuvable() {
  return (
    <Page>
      <EnTete titre="Cette page n’existe pas" texte="L’appareil a peut-être été supprimé, ou l’adresse est incomplète." actions={<LinkButton href={lien("/")} variant="primary">Revenir à l’accueil</LinkButton>} />
    </Page>
  );
}
