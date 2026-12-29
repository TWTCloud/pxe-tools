/** Avant toute configuration : installer une version plus récente, ou garder celle-ci. */
import { Banner, Button, InlineCopyText, LinkButton, Loader, Meter } from "@cloudflare/kumo";
import { useState, type ReactNode } from "react";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import { creerGarde } from "../envoi.ts";
import { Actions, Carte, Phases, Valeur } from "./cadrage.tsx";
import { creerSuivi, type Suivi } from "./mise-a-jour.ts";
import { lancerMiseAJour, lireMiseAJour, quitterVers, Refus } from "./serveur.ts";

const SUITE = "/init/admin";
const CADENCE = 2000;

const codePerdu = (erreur: unknown) => erreur instanceof Refus && erreur.code === "code_required";

/** Rien à décider : l’étape s’efface. Après un redémarrage, le serveur a oublié le code. */
const lire = async () => {
  const etat = await lireMiseAJour().catch((erreur: unknown) => {
    if (codePerdu(erreur)) return quitterVers("/init/code");
    throw erreur;
  });
  return ["none", "current", "installed"].includes(etat.state) ? quitterVers(SUITE) : etat;
};

const ARRETS: Partial<Record<Suivi["state"], { titre: string; texte: string }>> = {
  failed: { titre: "La mise à jour n’a pas abouti", texte: "Vous pouvez recommencer, ou poursuivre avec la version installée." },
  busy: { titre: "Le serveur est occupé", texte: "Une autre opération doit se terminer avant la mise à jour." },
  changed: { titre: "La version proposée a changé", texte: "Une version plus récente vient de paraître. Rien n’a été installé." },
};

const Commande = ({ texte }: { texte: string }) => (
  <div className="rounded-lg px-3 py-2.5 text-sm leading-6 ring ring-kumo-line">
    <InlineCopyText variant="mono" truncate={false} className="w-full items-start text-left [&>span:first-child]:flex-1 [&>span:first-child]:[overflow-wrap:anywhere] [&_svg]:mt-1 [&_svg]:opacity-100" labels={{ copyAction: "Copier la commande", copied: "Copié" }}>{texte}</InlineCopyText>
  </div>
);

export function MiseAJour() {
  const [suivi] = useState(() => creerSuivi(lire));
  const { donnees, erreur } = useLecture(suivi, CADENCE);
  const [garde] = useState(creerGarde);
  const [envoi, setEnvoi] = useState(false);
  const [refus, setRefus] = useState<{ arret?: Suivi["state"]; texte?: string }>();

  const lancer = (version?: string) => {
    const reponse = garde(() => lancerMiseAJour(version));
    if (!reponse) return;
    setEnvoi(true);
    setRefus(undefined);
    reponse
      .then(invalider, (e: Error) => {
        if (codePerdu(e)) return quitterVers("/init/code");
        const code = e instanceof Refus ? e.code : undefined;
        setRefus(code === "busy" || code === "changed" ? { arret: code } : { texte: e.message });
      })
      .finally(() => setEnvoi(false));
  };

  if (!donnees) {
    if (!erreur) return <div className="flex justify-center py-16"><Loader aria-label="Chargement" /></div>;
    return <Carte titre="Impossible de lire l’état de la mise à jour" texte={erreur.message}><Actions><Button variant="primary" onClick={invalider}>Réessayer</Button></Actions></Carte>;
  }

  const { state, installed, candidate, image, step, progress } = donnees;
  const alerte = refus?.texte && <Banner role="alert" className="mb-5" variant="error" title="La demande n’a pas abouti" description={refus.texte} />;
  const passer = (texte: ReactNode) => <LinkButton href={SUITE} variant="ghost" className="sm:mr-auto sm:-ml-3">{texte}</LinkButton>;
  const garder = installed ? `Garder la version ${installed}` : "Garder la version installée";

  if (state === "checking")
    return (
      <Carte titre="Recherche d’une version plus récente" texte="Une demi-minute au plus.">
        <div className="flex items-center gap-3 text-base text-kumo-default" role="status"><span className="flex" aria-hidden="true"><Loader size={16} /></span>Le serveur interroge le dépôt de TWT Deploy.</div>
        <Actions><LinkButton href={SUITE} variant="ghost">Continuer sans attendre</LinkButton></Actions>
      </Carte>
    );

  if (state === "unavailable")
    return (
      <Carte titre="Impossible de chercher une mise à jour" texte="Le serveur n’a pas pu joindre le dépôt de TWT Deploy. Vérifiez son accès à Internet : il en aura besoin pour télécharger les systèmes.">
        {alerte}
        <Actions>{passer("Continuer quand même")}<Button variant="primary" loading={envoi} onClick={() => lancer()}>Réessayer</Button></Actions>
      </Carte>
    );

  if (state === "installing" || state === "restarting") {
    const installe = step === "prepare" || step === "apply";
    const redemarre = state === "restarting";
    return (
      <Carte titre={candidate ? `Installation de TWT Deploy ${candidate}` : "Installation de la mise à jour"} texte="Gardez cette page ouverte. Un nouveau code vous sera demandé à la fin.">
        <Phases
          phases={[
            { titre: "Téléchargement", etat: redemarre || installe ? "faite" : "encours", detail: !redemarre && !installe && typeof progress === "number" && <Meter label="Paquet signé de TWT Deploy" value={progress} customValue={`${progress} %`} className="mt-2 w-full" indicatorClassName="bg-kumo-contrast bg-none" /> },
            { titre: "Vérification et installation", etat: redemarre ? "faite" : installe ? "encours" : "attente" },
            { titre: "Redémarrage de la console", etat: redemarre ? "encours" : "attente", detail: redemarre && "La console est coupée un instant. Cette page se reconnecte seule." },
          ]}
        />
      </Carte>
    );
  }

  if (state === "silent")
    return (
      <Carte titre="La console ne répond toujours pas" texte="La mise à jour est peut-être terminée. Si la page reste muette, vérifiez sur le serveur que TWT Deploy a bien redémarré.">
        <Actions><Button variant="primary" onClick={invalider}>Vérifier de nouveau</Button></Actions>
      </Carte>
    );

  const arret = ARRETS[refus?.arret ?? state];
  if (arret)
    return (
      <Carte {...arret}>
        {alerte}
        <Actions>{passer(garder)}<Button variant="primary" loading={envoi} onClick={() => lancer()}>Vérifier de nouveau</Button></Actions>
      </Carte>
    );

  if (image)
    return (
      <Carte titre={`TWT Deploy ${candidate} est disponible`} texte="Rien n’est encore configuré : c’est le bon moment. Avec Docker, la mise à jour se fait sur le serveur.">
        <ol className="m-0 flex list-none flex-col gap-5 p-0">
          <li>
            <p className="mt-0 mb-2 text-base text-kumo-default">1. Dans la configuration de Docker Compose, remplacez cette ligne :</p>
            <Commande texte={`PXE_TOOLS_IMAGE=${image}`} />
          </li>
          <li>
            <p className="mt-0 mb-2 text-base text-kumo-default">2. Relancez TWT Deploy :</p>
            <Commande texte="docker compose -f compose/docker-compose.yml up -d --pull always pxe-tools" />
          </li>
        </ol>
        <p className="mt-5 mb-0 text-sm text-pretty text-kumo-subtle">Rouvrez ensuite cette page : un nouveau code vous sera demandé.</p>
        <Actions><LinkButton href={SUITE} variant="secondary">{garder}</LinkButton></Actions>
      </Carte>
    );

  return (
    <Carte titre={`TWT Deploy ${candidate} est disponible`} texte="Rien n’est encore configuré : c’est le bon moment pour mettre à jour.">
      {alerte}
      <dl className="m-0 overflow-hidden rounded-xl ring ring-kumo-hairline">
        <Valeur libelle="Installée"><span className="donnee">{installed}</span></Valeur>
        <Valeur libelle="Proposée"><span className="donnee">{candidate}</span></Valeur>
      </dl>
      <p className="mt-4 mb-0 text-sm text-pretty text-kumo-subtle">La console redémarrera, puis vous demandera un nouveau code.</p>
      <Actions>{passer("Plus tard")}<Button variant="primary" loading={envoi} onClick={() => lancer(candidate ?? undefined)}>Mettre à jour</Button></Actions>
    </Carte>
  );
}
