/** Découverte, menu de démarrage, zone de danger, et les réglages encore servis par l’ancienne console. */
import { source } from "@donnees";
import { Button, Input, Radio, Select, Switch } from "@cloudflare/kumo";
import { useState } from "react";
import { ErreurApi } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { ReglagesGeneraux } from "../api/types.ts";
import { Confirmation } from "../composants.tsx";
import { useMoi, voit } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { aller } from "../route.ts";
import { Attente, Depliable, Ligne, Section } from "./communs.tsx";

export function Decouverte() {
  const { donnees, erreur } = useLecture(source.reglages);
  return (
    <Section id="decouverte">
      {donnees ? <FormulaireDecouverte key={JSON.stringify([donnees.boot_protocol, donnees.discovery_wait_minutes, donnees.dns])} reglages={donnees} /> : <Attente erreur={erreur} />}
    </Section>
  );
}

export const adressesSaisies = (texte: string) => texte.split(/[\s,]+/).filter(Boolean);

export function FormulaireDecouverte({ reglages }: { reglages: ReglagesGeneraux }) {
  const { general, administrator } = reglages.editable;
  const [attente, setAttente] = useState(String(reglages.discovery_wait_minutes));
  const [protocole, setProtocole] = useState(reglages.boot_protocol);
  const [dns, setDns] = useState(reglages.dns.join(" "));
  const [refus, setRefus] = useState<string>();
  const attenteChange = Number(attente) !== reglages.discovery_wait_minutes;
  const protocoleChange = protocole !== reglages.boot_protocol;
  const dnsChange = adressesSaisies(dns).join(" ") !== reglages.dns.join(" ");
  const enregistrer = async () => {
    setRefus(undefined);
    try {
      if (dnsChange) await source.reglerDns(adressesSaisies(dns));
      if (attenteChange || protocoleChange)
        await source.reglerDecouverte({
          ...(protocoleChange ? { boot_protocol: protocole } : {}),
          ...(attenteChange ? { wait_minutes: Number(attente) } : {}),
        });
      annoncer("Réglage enregistré");
    } catch (e) {
      setRefus(e instanceof ErreurApi ? e.message : "La demande n’a pas abouti.");
    }
    invalider();
  };
  return (
    <div className="flex flex-col gap-5">
      <Select label="Après l’inventaire, éteindre un appareil inutilisé" className="w-full" disabled={!administrator} value={attente} onValueChange={(v) => setAttente(String(v))} items={{ "60": "Au bout d’une heure", "720": "Au bout de 12 heures", "1440": "Au bout de 24 heures" }} description="L’appareil attend vos instructions pendant ce temps." />
      <Input label="DNS proposés pour les adresses fixes (facultatif)" className="font-mono" disabled={!general} value={dns} onChange={(e) => setDns(e.target.value)} {...(refus ? { error: refus, "aria-invalid": true } : { description: "Ils préremplissent le champ DNS d’une installation à adresse fixe. Séparez-les par des espaces." })} />
      <Depliable titre="Méthode d’envoi des fichiers" ouvertAuDepart={reglages.boot_protocol === "tftp"}>
        <Radio.Group legend="Méthode" value={protocole} onValueChange={(v) => general && setProtocole(v === "tftp" ? "tftp" : "http")}>
          <Radio.Item value="http" label="HTTP, rapide (conseillé)" />
          <Radio.Item value="tftp" label="TFTP, pour des appareils anciens" />
        </Radio.Group>
      </Depliable>
      <div className="flex justify-end">
        <Button variant="primary" disabled={!(attenteChange || protocoleChange || dnsChange)} onClick={() => void enregistrer()}>Enregistrer</Button>
      </div>
    </div>
  );
}

const SUIVI = "Son avancement se lit dans Activité.";

export function MenuDemarrage() {
  const moi = useMoi();
  const { donnees, erreur } = useLecture(source.reglages);
  const [cle, setCle] = useState(false);
  return (
    <Section id="menu-demarrage" corps="p-0">
      {!donnees ? <Attente erreur={erreur} /> : (
        <Ligne titre="Proposer iPXE dans le menu" texte="Pour les personnes qui utilisent déjà leurs propres scripts de démarrage.">
          <Switch size="sm" aria-label="Proposer iPXE dans le menu" disabled={!donnees.editable.general} checked={donnees.ipxe} onCheckedChange={(v) => void executer(source.reglerIpxe(v), "Réglage enregistré", "Les menus sont préparés de nouveau.")} />
        </Ligne>
      )}
      {moi?.admin && (
        <>
          <Ligne titre="Appliquer la configuration" texte="Relance le démarrage par le réseau avec les réglages enregistrés.">
            <Button size="sm" variant="secondary" onClick={() => void executer(source.appliquerReseau(), "Demande enregistrée", SUIVI)}>Appliquer</Button>
          </Ligne>
          <Ligne titre="Chargeur de démarrage UEFI" texte="À reconstruire seulement si des appareils UEFI ne démarrent plus.">
            <Button size="sm" variant="secondary" onClick={() => void executer(source.reconstruireChargeur(), "Demande enregistrée", SUIVI)}>Reconstruire</Button>
          </Ligne>
          <Ligne titre="Clé Secure Boot" texte="Secure Boot vérifie que le système démarré est de confiance. Cette clé prouve que PXE Tools l’est.">
            <Button size="sm" variant="secondary-destructive" onClick={() => setCle(true)}>Renouveler…</Button>
          </Ligne>
          <Confirmation ouvert={cle} fermer={() => setCle(false)} danger titre="Renouveler la clé Secure Boot ?" action="Renouveler la clé" surAction={() => source.renouvelerCle().then(() => annoncer("Demande enregistrée", SUIVI))}
            texte="Les appareils qui utilisent la clé actuelle devront accepter la nouvelle, une fois, devant leur écran. À faire seulement si la clé a pu être copiée." />
        </>
      )}
    </Section>
  );
}

/** Comptes et Ansible arrivent avec les tranches suivantes : la section renvoie vers la page en place. */
export function Renvoi({ id, texte, adresse }: { id: string; texte: string; adresse: string }) {
  return (
    <Section id={id} corps="p-0">
      <Ligne titre="Encore dans l’ancienne console" texte={texte}>
        <a className="text-base text-kumo-link" href={adresse}>Ouvrir</a>
      </Ligne>
    </Section>
  );
}

const MOT = "REINITIALISER";

export function Danger() {
  const moi = useMoi();
  const [fenetre, setFenetre] = useState<"inventaire" | "tout" | null>(null);
  const [saisie, setSaisie] = useState("");
  const ouvrir = (f: "inventaire" | "tout") => {
    setSaisie("");
    setFenetre(f);
  };
  if (!voit(moi, "console")) return null;
  const tout = fenetre === "tout";
  const confirmer = async () => {
    if (tout) {
      await source.reinitialiser(saisie);
      // La session est fermée : l’assistant d’installation, servi par le serveur, montre la suite.
      window.location.assign("/init");
      return;
    }
    await source.effacerInventaire(saisie);
    annoncer("Inventaire effacé", "Les menus de chaque appareil sont retirés par une tâche.");
    invalider();
    aller("/appareils");
  };
  return (
    <Section id="danger" corps="p-0">
      <Ligne titre="Effacer l’inventaire" texte="Oublie tous les appareils et leur historique. Vos comptes, réglages et modèles sont conservés.">
        <Button size="sm" variant="secondary-destructive" onClick={() => ouvrir("inventaire")}>Effacer l’inventaire…</Button>
      </Ligne>
      <Ligne titre="Réinitialiser PXE Tools" texte="Efface tout : appareils, systèmes, modèles, comptes, réglages et clé Secure Boot.">
        <Button size="sm" variant="secondary-destructive" onClick={() => ouvrir("tout")}>Réinitialiser…</Button>
      </Ligne>
      <Confirmation ouvert={fenetre !== null} fermer={() => setFenetre(null)} danger bloque={saisie !== MOT} surAction={confirmer}
        titre={tout ? "Réinitialiser PXE Tools ?" : "Effacer l’inventaire ?"} action={tout ? "Tout réinitialiser" : "Effacer l’inventaire"}
        texte={tout ? "Tout sera perdu, y compris votre compte, et le démarrage par le réseau sera coupé. Gardez le code de configuration sous la main : il sert à recréer un compte." : "Les appareils et leur historique seront oubliés. Ils réapparaîtront un par un s’ils démarrent à nouveau par le réseau."}>
        <Input label={`Saisissez ${MOT} pour confirmer`} value={saisie} onChange={(e) => setSaisie(e.target.value)} autoComplete="off" spellCheck={false} />
      </Confirmation>
    </Section>
  );
}
