import { LinkButton } from "@cloudflare/kumo";
import { useEffect } from "react";
import { EnTete, Page } from "./composants.tsx";
import { Coquille, useTheme } from "./coquille.tsx";
import { changerParc, lireEtat, modifier, montrerSituations, useMaquette, type Montrer } from "./magasin.ts";
import { Accueil } from "./pages/accueil.tsx";
import { Activite } from "./pages/activite.tsx";
import { Appareils } from "./pages/appareils.tsx";
import { Compte } from "./pages/compte.tsx";
import { Connexion } from "./pages/connexion.tsx";
import { PremierDemarrage } from "./pages/demarrage.tsx";
import { Fiche } from "./pages/fiche.tsx";
import { ChoisirAppareil, Installer } from "./pages/installer.tsx";
import { Catalogue } from "./pages/catalogue.tsx";
import { PageModele } from "./pages/modele.tsx";
import { Modeles } from "./pages/modeles.tsx";
import { NouveauPort } from "./pages/nouveau-port.tsx";
import { SuiviOperation } from "./pages/operation.tsx";
import { Reglages } from "./pages/reglages.tsx";
import { Suivi } from "./pages/suivi.tsx";
import { Systemes } from "./pages/systemes.tsx";
import { RechercheRapide } from "./recherche.tsx";
import { lien, useRoute } from "./route.ts";

export function App() {
  const { segments, parametres } = useRoute();
  const { appareils, modeles } = useMaquette();
  useTheme();

  const parc = parametres.get("parc");
  const service = parametres.get("service");
  const montrer = parametres.get("montrer");
  useEffect(() => {
    if ((parc === "vide" || parc === "exemple") && parc !== lireEtat().parc) changerParc(parc);
    if (service === "arrete") modifier({ traitementArrete: true });
    if (montrer) montrerSituations(montrer.split(",") as Montrer[]);
  }, [parc, service, montrer]);

  const [racine, identifiant, sous] = segments;
  const appareil = racine === "appareils" && identifiant ? appareils.find((a) => a.id === identifiant) : undefined;

  const modele = racine === "systemes" && identifiant === "modeles" && sous ? modeles.find((m) => m.id === sous) : undefined;

  if (racine === "init") return <PremierDemarrage />;
  if (racine === "connexion") return <Connexion />;
  if (racine === "nouveau-port") return <NouveauPort />;
  if (racine === "installer") return <><ChoisirAppareil /><RechercheRapide /></>;
  if (appareil && sous === "installer") return <><Installer key={appareil.id} appareil={appareil} /><RechercheRapide /></>;

  let page = <Introuvable />;
  if (!racine) page = <Accueil />;
  else if (racine === "appareils" && !identifiant) page = <Appareils />;
  else if (appareil && sous === "suivi") page = <Suivi key={appareil.id} appareil={appareil} />;
  else if (appareil && sous === "operation") page = <SuiviOperation key={appareil.id} appareil={appareil} />;
  else if (appareil) page = <Fiche key={appareil.id} appareil={appareil} />;
  else if (racine === "activite") page = <Activite />;
  else if (modele) page = <PageModele key={modele.id} m={modele} section={segments[3]} />;
  else if (racine === "systemes" && !sous) page = identifiant === "catalogue" ? <Catalogue /> : identifiant === "modeles" ? <Modeles /> : <Systemes />;
  else if (racine === "reglages") page = <Reglages />;
  else if (racine === "compte") page = <Compte />;

  return (
    <>
      <Coquille>{page}</Coquille>
      <RechercheRapide />
    </>
  );
}

function Introuvable() {
  return (
    <Page>
      <EnTete titre="Cette page n’existe pas" texte="L’appareil ou le modèle a peut-être été supprimé, ou l’adresse est incomplète." actions={<LinkButton href={lien("/")} variant="primary">Revenir à l’accueil</LinkButton>} />
    </Page>
  );
}
