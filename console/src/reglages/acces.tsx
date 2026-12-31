/** La session, le certificat et le port de la console. */
import { source } from "@donnees";
import { Button, Checkbox, Input, InputArea, LayerDialog, LinkButton, Radio } from "@cloudflare/kumo";
import { useEffect, useRef, useState, type MouseEvent } from "react";
import { ErreurApi } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { CertificatConsole, ModeAcme, PortConsole, ReglagesGeneraux } from "../api/types.ts";
import { Confirmation } from "../composants.tsx";
import { useMoi, voit } from "../droits.ts";
import { executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { enErreur } from "../modeles/champs.tsx";
import { Echec, useEnvoi } from "../modeles/fenetres.tsx";
import { Attente, Ligne, Section } from "./communs.tsx";

export function Acces() {
  const moi = useMoi();
  return (
    <Section id="acces" corps="p-0">
      {voit(moi, "settings") && <Session />}
      {voit(moi, "certificates") && <Certificat />}
      {voit(moi, "console") && <Port />}
    </Section>
  );
}

function Session() {
  const { donnees, erreur } = useLecture(source.reglages);
  if (!donnees) return <Attente erreur={erreur} />;
  return <Delai key={donnees.session.idle_minutes} reglages={donnees} />;
}

export function Delai({ reglages }: { reglages: ReglagesGeneraux }) {
  const { idle_minutes, max_minutes } = reglages.session;
  const [delai, setDelai] = useState(String(idle_minutes));
  const correct = /^\d+$/.test(delai) && Number(delai) >= 1 && Number(delai) <= max_minutes;
  return (
    <Ligne titre="Déconnexion automatique" texte={correct ? "Minutes sans activité. Une session dure au plus 8 heures. Pris en compte à la prochaine connexion." : `Un nombre de minutes, de 1 à ${max_minutes}.`}>
      <span className="flex items-center gap-2">
        <Input aria-label="Déconnexion automatique, en minutes" size="sm" className="w-20 font-mono" inputMode="numeric" disabled={!reglages.editable.session} value={delai} onChange={(e) => setDelai(e.target.value.trim())} {...(correct ? {} : { "aria-invalid": true })} />
        <Button size="sm" variant="secondary" disabled={!reglages.editable.session || !correct || Number(delai) === idle_minutes} onClick={() => void executer(source.reglerSession(Number(delai)), "Réglage enregistré")}>Enregistrer</Button>
      </span>
    </Ligne>
  );
}

export function texteCertificat({ certificate, acme }: CertificatConsole): string {
  const noms = certificate.names.length ? ` Pour ${certificate.names.join(", ")}.` : "";
  const avancement =
    acme.progress === "issuing" ? " Demande de certificat en cours."
    : acme.progress === "failed" ? " La dernière demande a échoué : vérifiez l’accès à l’autorité et au port 80. TWT Deploy réessaiera."
    : acme.progress === "waiting" ? " Demande de certificat en attente."
    : "";
  const actif =
    certificate.kind === "imported" ? "Certificat importé. Pensez à le renouveler avant son expiration."
    : certificate.kind === "acme" ? `Renouvelé automatiquement${certificate.expires ? `, expire le ${certificate.expires}` : ""}.`
    : "Créé par TWT Deploy. Le navigateur affiche un avertissement la première fois.";
  return `${actif}${noms}${avancement}`;
}

function Certificat() {
  // Une demande à l’autorité avance sans que la page agisse.
  const [suivi, setSuivi] = useState(false);
  const { donnees, erreur } = useLecture(source.certificat, suivi ? 5000 : undefined);
  const attente = donnees?.acme.progress === "waiting" || donnees?.acme.progress === "issuing";
  if (donnees && attente !== suivi) setSuivi(attente);
  const [fenetre, setFenetre] = useState<"remplacer" | "retirer" | null>(null);
  const fermer = () => setFenetre(null);
  if (!donnees) return <Attente erreur={erreur} />;
  return (
    <>
      <Ligne titre="Certificat de sécurité" texte={texteCertificat(donnees)}>
        <span className="flex flex-wrap items-center gap-2">
          {donnees.certificate.kind === "imported" && <Button size="sm" variant="ghost" onClick={() => setFenetre("retirer")}>Retirer le certificat importé</Button>}
          <Button size="sm" variant="secondary" onClick={() => setFenetre("remplacer")}>Remplacer…</Button>
        </span>
      </Ligne>
      <Confirmation ouvert={fenetre === "retirer"} fermer={fermer} danger titre="Retirer le certificat importé ?" action="Retirer" surAction={() => source.retirerCertificat().then(() => invalider())}
        texte="Le certificat importé et sa clé sont effacés. La console reprend le sien, et la demande à l’autorité repart si elle est réglée." />
      <LayerDialog.Root open={fenetre === "remplacer"} onOpenChange={(o) => !o && fermer()}>
        {fenetre === "remplacer" && <Remplacer etat={donnees} fermer={fermer} />}
      </LayerDialog.Root>
    </>
  );
}

type Origine = ModeAcme | "file";

export function Remplacer({ etat, fermer }: { etat: CertificatConsole; fermer: () => void }) {
  const { acme } = etat;
  const [origine, setOrigine] = useState<Origine>(acme.managed_by_service ? "file" : acme.mode === "off" ? "production" : acme.mode);
  const [s, setS] = useState({ host: acme.host ?? "", directory: acme.directory ?? "", root_ca: acme.root_ca ?? "", contact: acme.contact, terms: false, certificate: "", private_key: "" });
  const changer = (c: Partial<typeof s>) => setS((x) => ({ ...x, ...c }));
  const { envoi, refus, message, envoyer } = useEnvoi();
  const autorite = origine !== "file" && origine !== "off";
  const pret = origine === "file" ? Boolean(s.certificate.trim() && s.private_key.trim()) : origine === "off" || (s.host.trim() !== "" && s.terms);
  const enregistrer = () =>
    envoyer(async () => {
      if (origine === "file") await source.importerCertificat(s.certificate, s.private_key);
      else await source.reglerAcme({ mode: origine, contact: s.contact.trim(), host: s.host.trim(), directory: s.directory.trim(), root_ca: s.root_ca.trim(), terms: s.terms });
      annoncer(origine === "file" ? "Certificat remplacé" : "Réglage enregistré", "Rechargez la page pour l’utiliser.");
      invalider();
      fermer();
    });
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Remplacer le certificat</LayerDialog.Title>
      <LayerDialog.Description>Avec un certificat reconnu, le navigateur n’affiche plus d’avertissement.</LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Radio.Group legend="D’où vient le certificat ?" value={origine} onValueChange={(v) => setOrigine(v as Origine)}>
            {!acme.managed_by_service && <Radio.Item value="production" label="Let’s Encrypt, avec renouvellement automatique" />}
            {!acme.managed_by_service && <Radio.Item value="staging" label="Let’s Encrypt, certificat d’essai" />}
            {!acme.managed_by_service && <Radio.Item value="private" label="L’autorité de mon entreprise (ACME)" />}
            <Radio.Item value="file" label="J’ai déjà un certificat" />
            {!acme.managed_by_service && <Radio.Item value="off" label="Aucune autorité : garder le certificat créé par TWT Deploy" />}
          </Radio.Group>
          {acme.managed_by_service && <p className="m-0 text-sm text-pretty text-kumo-subtle">La demande à une autorité est réglée dans la configuration du service.</p>}
          {origine === "file" && (
            <>
              <InputArea label="Certificat et chaîne (PEM)" placeholder="-----BEGIN CERTIFICATE-----" className="font-mono" rows={4} spellCheck={false} value={s.certificate} onChange={(e) => changer({ certificate: e.target.value })} {...enErreur(refus.certificate)} />
              <InputArea label="Clé privée (PEM)" placeholder="-----BEGIN PRIVATE KEY-----" className="font-mono" rows={4} spellCheck={false} autoComplete="off" value={s.private_key} onChange={(e) => changer({ private_key: e.target.value })} {...enErreur(refus.private_key)} />
            </>
          )}
          {autorite && (
            <>
              <Input label="Nom de la console" placeholder="pxe.exemple.test" spellCheck={false} value={s.host} onChange={(e) => changer({ host: e.target.value })} description="L’autorité doit trouver ce nom et joindre le port 80 du serveur." />
              {origine === "private" && (
                <>
                  <Input label="Répertoire ACME de l’autorité (facultatif)" placeholder="https://ca.exemple.test/acme/directory" spellCheck={false} value={s.directory} onChange={(e) => changer({ directory: e.target.value })} {...(acme.service_authority ? { description: "Vide : l’autorité définie par le service." } : {})} />
                  <InputArea label="Certificat racine (PEM) (facultatif)" placeholder="-----BEGIN CERTIFICATE-----" className="font-mono" rows={4} spellCheck={false} value={s.root_ca} onChange={(e) => changer({ root_ca: e.target.value })} />
                </>
              )}
              <Input label="Adresse de contact (facultatif)" type="email" placeholder="admin@exemple.test" value={s.contact} onChange={(e) => changer({ contact: e.target.value })} />
              <Checkbox label="J’accepte les conditions de l’autorité choisie" checked={s.terms} onCheckedChange={(v) => changer({ terms: Boolean(v) })} />
            </>
          )}
          <Echec message={message} />
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={envoi || !pret} onClick={enregistrer}>Remplacer</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

function Port() {
  const [essai, setEssai] = useState(false);
  const { donnees, erreur } = useLecture(source.portConsole, essai ? 5000 : undefined);
  if (donnees && (donnees.trial !== null) !== essai) setEssai(donnees.trial !== null);
  if (!donnees) return <Attente erreur={erreur} />;
  return <EtatPort key={donnees.port} etat={donnees} nomHote={globalThis.location?.hostname ?? ""} />;
}

export function EtatPort({ etat, nomHote }: { etat: PortConsole; nomHote: string }) {
  const [port, setPort] = useState(String(etat.port));
  const [refus, setRefus] = useState<string>();
  const ouvrir = useRef<HTMLAnchorElement>(null);
  const declencheur = useRef<HTMLButtonElement>(null);
  const portEssaye = etat.trial?.mine ? etat.trial.port : undefined;
  // React peut réutiliser le bouton Essayer pour Annuler l’essai. Le focus va vers le nouveau port
  // si la personne est encore sur ce bouton ou si le navigateur a perdu le focus en le retirant.
  useEffect(() => {
    const bouton = declencheur.current;
    if (portEssaye === undefined || !bouton) return;
    declencheur.current = null;
    if (document.activeElement === bouton || document.activeElement === document.body) ouvrir.current?.focus();
  }, [portEssaye]);
  const correct = /^\d+$/.test(port) && Number(port) > 0 && Number(port) < 65536 && Number(port) !== etat.http_port;
  if (!etat.direct)
    return <Ligne titre="Port de la console" texte="Vous passez par un proxy. Pour changer le port, ouvrez la console directement à l’adresse du serveur." />;
  if (etat.trial) {
    if (!etat.trial.mine) return <Ligne titre="Port de la console" texte="Un autre administrateur essaie un port en ce moment." />;
    const adresse = `https://${nomHote}${etat.trial.port === 443 ? "" : `:${etat.trial.port}`}/settings/console`;
    return (
      <Ligne titre="Port de la console" texte={`Le port ${etat.trial.port} est ouvert à l’essai pendant deux minutes. Ouvrez-le et confirmez là-bas ; sinon, la console garde le port ${etat.port}.`}>
        <span className="flex flex-wrap items-center gap-2">
          <LinkButton ref={ouvrir} size="sm" variant="primary" href={adresse} target="_blank" rel="noopener">Ouvrir le port {etat.trial.port}</LinkButton>
          <Button size="sm" variant="secondary" onClick={() => void executer(source.annulerEssai(), "Essai annulé")}>Annuler l’essai</Button>
        </span>
      </Ligne>
    );
  }
  const essayer = (e: MouseEvent<HTMLButtonElement>) => {
    declencheur.current = document.activeElement === e.currentTarget ? e.currentTarget : null;
    setRefus(undefined);
    source.essayerPort(Number(port)).then(
      () => invalider(),
      (erreur: Error) => {
        declencheur.current = null;
        setRefus(erreur instanceof ErreurApi ? erreur.message : "La demande n’a pas abouti.");
      },
    );
  };
  return (
    <Ligne titre="Port de la console" texte={refus ? <span role="alert" className="text-kumo-danger">{refus} La console reste sur le port {etat.port}.</span>
      : !correct ? (Number(port) === etat.http_port ? `Le port ${etat.http_port} sert déjà au démarrage des appareils.` : "Un nombre entre 1 et 65535.")
      : Number(port) !== etat.port ? `Autorisez d’abord le port ${port} dans votre pare-feu. Rien ne change tant que vous n’avez pas confirmé.`
      : etat.port === 443 ? "443 est le port habituel. En changer modifie l’adresse de la console." : "En changer modifie l’adresse de la console."}>
      <span className="flex items-center gap-2">
        <Input aria-label="Port de la console" size="sm" className="w-20 font-mono" inputMode="numeric" value={port} onChange={(e) => { setPort(e.target.value.trim()); setRefus(undefined); }} {...(correct && !refus ? {} : { "aria-invalid": true })} />
        <Button size="sm" variant="secondary" disabled={!correct || Number(port) === etat.port} onClick={essayer}>Essayer</Button>
      </span>
    </Ligne>
  );
}
