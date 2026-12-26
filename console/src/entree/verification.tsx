/** Tout relire, puis appliquer : c’est le seul moment où le réseau change. */
import { Banner, Button, Collapsible, LinkButton, Switch, cn } from "@cloudflare/kumo";
import { CaretRightIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { invalider } from "../api/signal.ts";
import { creerGarde } from "../envoi.ts";
import { Carte, Retour } from "./cadrage.tsx";
import { optionsChoisies, parLeReseau } from "./recapitulatif.ts";
import { appliquer, garderOptions, Muet, Refus, type Configuration, type ReseauGarde } from "./serveur.ts";
import { FenetreStockage } from "./stockage.tsx";

interface Avis { ton: "error" | "alert"; titre: string; texte: string; reseau?: boolean }

const avisDe = (erreur: Error): Avis => {
  if (erreur instanceof Muet) return { ton: "error", titre: "Le serveur ne répond pas", texte: "Vos réponses sont gardées. Vérifiez que le serveur est allumé et joignable, puis recommencez." };
  const code = erreur instanceof Refus ? erreur.code : undefined;
  if (code === "changed") return { ton: "alert", titre: "Des réglages ont changé depuis l’étape précédente", texte: "Rien n’a été appliqué. Voici les valeurs à jour : relisez-les." };
  if (code === "network") return { ton: "alert", titre: "Le réseau est à confirmer de nouveau", texte: `${erreur.message} Rien n’a été appliqué.`, reseau: true };
  return { ton: "error", titre: "La configuration n’a pas été appliquée", texte: erreur.message };
};

export function Verification({ configuration }: { configuration: Configuration }) {
  const { network, options, alpine_ready, revision } = configuration;
  const [garde] = useState(creerGarde);
  const [avance, setAvance] = useState(false);
  const [dossier, setDossier] = useState(false);
  const [envoi, setEnvoi] = useState<"application" | "option">();
  const [avis, setAvis] = useState<Avis>();
  const reseau = parLeReseau(configuration);
  const choisies = optionsChoisies(configuration);

  const envoyer = (genre: "application" | "option", action: () => Promise<unknown>) => {
    const reponse = garde(action);
    if (!reponse) return;
    setEnvoi(genre);
    setAvis(undefined);
    reponse.then(
      () => genre === "option" && setEnvoi(undefined),
      (erreur: Error) => {
        setEnvoi(undefined);
        setAvis(avisDe(erreur));
        invalider();
      },
    );
  };

  return (
    <Carte titre="Vérifiez, puis appliquez" texte={reseau ? "PXE Tools commencera à répondre aux appareils de votre réseau." : "Votre réseau ne change pas."}>
      {avis && <Banner role="alert" className="mb-5" variant={avis.ton} title={avis.titre} description={avis.texte} {...(avis.reseau ? { action: <LinkButton href="/init/network?usage=reseau" variant="secondary" size="sm">Revoir le réseau</LinkButton> } : {})} />}
      <dl className="m-0 overflow-hidden rounded-xl ring ring-kumo-hairline">
        <Valeur libelle="Usage">{reseau ? "Installer des appareils par le réseau" : "Découvrir la console d’abord"}</Valeur>
        {reseau && network ? (
          <>
            <Valeur libelle="Adresses"><Adresses reseau={network} /></Valeur>
            <Valeur libelle={(network.networks?.length ?? 0) > 1 ? "Prises" : "Prise"}>
              {network.networks?.map((prise) => {
                const [nom, adresse] = prise.split("|");
                return <span key={prise} className="block"><span className="donnee">{nom}</span>, <span className="donnee">{adresse}</span></span>;
              })}
            </Valeur>
            {network.clients && <Valeur libelle="Limité à"><span className="donnee">{network.clients}</span></Valeur>}
            {network.announcements && <Valeur libelle="Annonces PXE"><span className="donnee">{network.announcements}</span></Valeur>}
            {!alpine_ready && <Valeur libelle="À télécharger">Alpine Linux<span className="block text-sm text-pretty text-kumo-subtle">Le petit système qui identifie vos appareils. Le réseau s’active une fois ce fichier vérifié.</span></Valeur>}
          </>
        ) : <Valeur libelle="Réseau">Démarrage par le réseau désactivé</Valeur>}
      </dl>

      <Collapsible.Root open={avance} onOpenChange={setAvance} className="mt-5">
        <Collapsible.Trigger render={<Button type="button" variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", avance && "rotate-90")} />Options avancées{choisies ? ` : ${choisies}` : ""}</Button>} />
        <Collapsible.Panel>
          <p className="mt-1 mb-3 text-sm text-pretty text-kumo-subtle">Rien d’obligatoire. Tout se retrouve dans les réglages.</p>
          <div className="overflow-hidden rounded-xl ring ring-kumo-hairline">
            <Option titre="Dossier des fichiers ISO" texte={<span className="donnee break-all whitespace-normal">{options.inbox}</span>}>
              <Button size="sm" variant="secondary" disabled={envoi !== undefined} onClick={() => setDossier(true)}>Changer…</Button>
            </Option>
            {(options.ansible_available || options.ansible) && (
              <Option titre="Ansible" texte="Configure les appareils après leur installation, avec vos propres recettes.">
                <Switch aria-label="Ansible" checked={options.ansible} disabled={envoi !== undefined} onCheckedChange={(ansible) => envoyer("option", () => garderOptions({ ansible }).then(invalider))} />
              </Option>
            )}
            <Option titre="Modèles depuis Git" texte={options.git ? <><span className="block break-all">{options.git.repository}</span>Branche {options.git.branch}</> : "Si vos modèles d’installation sont déjà dans un dépôt."}>
              <span className="flex gap-1 max-sm:flex-col">
                {options.git && <Button size="sm" variant="ghost" disabled={envoi !== undefined} onClick={() => envoyer("option", () => garderOptions({ git: null }).then(invalider))}>Retirer</Button>}
                <LinkButton href="/init/git" size="sm" variant="secondary">{options.git ? "Modifier…" : "Relier…"}</LinkButton>
              </span>
            </Option>
          </div>
        </Collapsible.Panel>
      </Collapsible.Root>
      {dossier && <FenetreStockage fermer={() => setDossier(false)} dossier={options} choisir={(directory) => garderOptions({ directory }).then(invalider)} />}

      <Retour vers={reseau ? "/init/network?usage=reseau" : "/init/usage"}>
        <Button variant="primary" loading={envoi === "application"} disabled={envoi === "option"} onClick={() => envoyer("application", () => appliquer(revision ?? "").then(({ next }) => window.location.assign(next)))}>Appliquer et ouvrir la console</Button>
      </Retour>
    </Carte>
  );
}

const Valeur = ({ libelle, children }: { libelle: string; children: ReactNode }) => (
  <div className="flex gap-4 border-t border-kumo-hairline px-4 py-2.5 text-base first:border-t-0">
    <dt className="w-28 shrink-0 text-kumo-subtle">{libelle}</dt>
    <dd className="m-0 min-w-0 flex-1 text-kumo-default">{children}</dd>
  </div>
);

function Adresses({ reseau: { role, dhcp } }: { reseau: ReseauGarde }) {
  if (role === "external") return "Données par votre serveur DHCP";
  if (role !== "server" || !dhcp) return "Données par votre box ou routeur";
  return (
    <>
      Données par PXE Tools, de <span className="donnee">{dhcp.first}</span> à <span className="donnee">{dhcp.last}</span>
      {dhcp.gateway && <span className="block">Passerelle <span className="donnee">{dhcp.gateway}</span></span>}
      {dhcp.dns && <span className="block">DNS {dhcp.dns.split(" ").map((ip, i) => <span key={ip}>{i > 0 && ", "}<span className="donnee">{ip}</span></span>)}</span>}
    </>
  );
}

const Option = ({ titre, texte, children }: { titre: string; texte: ReactNode; children: ReactNode }) => (
  <div className="flex items-center gap-4 border-t border-kumo-hairline px-4 py-3 first:border-t-0">
    <div className="min-w-0 flex-1">
      <div className="text-base font-medium text-kumo-default">{titre}</div>
      <div className="mt-0.5 text-sm text-pretty text-kumo-subtle">{texte}</div>
    </div>
    <div className="shrink-0">{children}</div>
  </div>
);
