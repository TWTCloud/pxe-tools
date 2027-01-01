/** Les ISO conservées et les hyperviseurs autorisés à les lire. */
import { source } from "@donnees";
import { Button, Input, Switch } from "@cloudflare/kumo";
import { useState } from "react";
import { useLecture } from "../api/lecture.ts";
import type { ImportIso, ReglagesPartageIso, TacheIso } from "../api/partage-iso.ts";
import { invalider } from "../api/signal.ts";
import { Confirmation, Copiable } from "../composants.tsx";
import { creerGarde, executer } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { Attente, Section } from "./communs.tsx";
import { adressesSaisies } from "./divers.tsx";

const enCours = (tache: TacheIso | null) => tache?.status === "pending" || tache?.status === "running";

export function PartageIso() {
  const [suivi, setSuivi] = useState(false);
  const { donnees, erreur } = useLecture(source.partageIso.etat, suivi ? 3000 : undefined);
  const attente = !!donnees && (enCours(donnees.share.job) || donnees.images.some((image) => enCours(image) || enCours(image.removal)));
  if (attente !== suivi) setSuivi(attente);
  return (
    <Section id="partage-iso">
      {!donnees ? <Attente erreur={erreur} /> : (
        <div className="flex flex-col gap-6">
          {erreur && <Attente erreur={erreur} />}
          <ReglerPartage
            key={JSON.stringify([donnees.share.enabled, donnees.share.clients, donnees.share.keep_debian_iso])}
            etat={donnees.share}
          />
          <div className="border-t border-kumo-hairline pt-4">
            <h3 className="mt-0 mb-2 text-base font-semibold">ISO disponibles sur le partage</h3>
            {donnees.published.length > 0
              ? <ul className="m-0 list-disc space-y-1 pl-5">{donnees.published.map((nom) => <li key={nom} className="break-all">{nom}</li>)}</ul>
              : <p className="m-0 text-sm text-kumo-subtle">Aucune ISO actuellement partagée.</p>}
          </div>
          <div className="border-t border-kumo-hairline pt-4">
            <h3 className="mt-0 mb-2 text-base font-semibold">ISO ajoutées par URL</h3>
            <Imports images={donnees.images} />
            {!donnees.share.unavailable && <AjouterIso />}
          </div>
        </div>
      )}
    </Section>
  );
}

function ReglerPartage({ etat }: { etat: ReglagesPartageIso }) {
  const [enabled, setEnabled] = useState(etat.enabled);
  const [clients, setClients] = useState(etat.clients.join(" "));
  const [keep_debian_iso, garderDebian] = useState(etat.keep_debian_iso);
  const [garde] = useState(creerGarde);
  const [envoi, setEnvoi] = useState(false);
  const adresses = adressesSaisies(clients);
  const change = enabled !== etat.enabled || keep_debian_iso !== etat.keep_debian_iso || adresses.join(" ") !== etat.clients.join(" ");
  const enregistrer = () => {
    const demande = garde(() => executer(source.partageIso.regler({ enabled, clients: adresses, keep_debian_iso }), "Réglage enregistré"));
    if (!demande) return;
    setEnvoi(true);
    void demande.finally(() => setEnvoi(false));
  };
  return (
    <form className="flex flex-col gap-4" onSubmit={(e) => { e.preventDefault(); enregistrer(); }}>
      {etat.unavailable && <p className="m-0 text-sm text-kumo-subtle">{etat.unavailable}</p>}
      <Switch label="Activer le partage NFS en lecture seule" checked={enabled} onCheckedChange={setEnabled} disabled={envoi || (!!etat.unavailable && !enabled)} />
      <Input
        label="Adresses IPv4 et sous-réseaux autorisés"
        description="Séparez les adresses par des espaces. Réservez l’accès au réseau des hyperviseurs."
        value={clients}
        onChange={(e) => setClients(e.target.value)}
        disabled={envoi || (!!etat.unavailable && !etat.enabled)}
        className="font-mono"
      />
      <Switch label="Conserver les ISO Debian téléchargées" checked={keep_debian_iso} onCheckedChange={garderDebian} disabled={envoi} />
      <p className="m-0 text-sm text-kumo-subtle">Cette option concerne les versions du catalogue téléchargées sous forme d’ISO. La version Debian téléchargée en netboot ne fournit pas d’ISO.</p>
      <div className="flex justify-end">
        <Button type="submit" variant="primary" disabled={
          envoi || enCours(etat.job) || (!change && etat.job?.status !== "failed")
          || (enabled && (!!etat.unavailable || adresses.length === 0))
        }>Enregistrer le partage</Button>
      </div>
      {enCours(etat.job) && <p role="status" className="m-0 text-sm text-kumo-subtle">Application du réglage NFS…</p>}
      {etat.job?.status === "failed" && <p role="alert" className="m-0 text-sm text-kumo-danger">{etat.job.error ?? "Le réglage NFS n’a pas pu être appliqué."}</p>}
      {etat.enabled && etat.job?.status === "success" && (
        <div className="flex flex-wrap gap-x-4 gap-y-2 text-sm">
          <span>Chemin NFS <Copiable nom="Copier le chemin NFS" valeur={etat.export} /></span>
          <span>Options de montage <Copiable nom="Copier les options de montage NFS" valeur={etat.mount_options} /></span>
        </div>
      )}
    </form>
  );
}

function AjouterIso() {
  const [garde] = useState(creerGarde);
  const [envoi, setEnvoi] = useState(false);
  return (
    <form className="mt-4 flex flex-col gap-3" onSubmit={(e) => {
      e.preventDefault();
      const formulaire = e.currentTarget;
      const donnees = new FormData(formulaire);
      const demande = garde(() => executer(source.partageIso.ajouter({
        name: String(donnees.get("name") ?? "").trim(),
        url: String(donnees.get("url") ?? "").trim(),
        sha256: String(donnees.get("sha256") ?? "").trim(),
      }), "Téléchargement de l’ISO demandé"));
      if (!demande) return;
      setEnvoi(true);
      void demande.then((ok) => { if (ok) formulaire.reset(); }).finally(() => setEnvoi(false));
    }}>
      <Input name="name" label="Nom du fichier ISO (facultatif)" placeholder="alpine-virt.iso" maxLength={100} />
      <Input name="url" type="url" label="Adresse HTTPS de l’ISO" maxLength={4096} required />
      <Input name="sha256" label="Empreinte SHA-256" description="Copiez l’empreinte publiée par l’éditeur de l’image." maxLength={64} pattern="[0-9A-Fa-f]{64}" className="font-mono" required />
      <div className="flex justify-end"><Button type="submit" variant="secondary" disabled={envoi}>Télécharger l’ISO</Button></div>
    </form>
  );
}

function Imports({ images }: { images: ImportIso[] }) {
  const [selection, setSelection] = useState<ImportIso | null>(null);
  return (
    <>
      {images.length > 0 && (
        <ul className="m-0 list-none divide-y divide-kumo-hairline p-0">
          {images.map((image) => (
            <li key={image.id} className="flex flex-wrap items-center justify-between gap-3 py-3">
              <div className="min-w-0 flex-1">
                <p className="m-0 break-all text-sm font-medium">{image.filename}</p>
                {enCours(image.removal) ? <p className="m-0 text-sm text-kumo-subtle">Retrait demandé.</p>
                  : image.status === "running" ? <progress max={100} value={image.progress} aria-label={`Téléchargement de ${image.filename}`} />
                  : image.status === "success" ? <p className="m-0 text-sm text-kumo-subtle">Empreinte vérifiée</p>
                  : image.status === "pending" ? <p className="m-0 text-sm text-kumo-subtle">Téléchargement en attente.</p>
                  : image.status === "failed" ? <p role="alert" className="m-0 text-sm text-kumo-danger">{image.error ?? "Le téléchargement a échoué."}</p>
                  : null}
                {image.removal?.status === "failed" && <p role="alert" className="m-0 text-sm text-kumo-danger">{image.removal.error ?? "Le retrait a échoué."}</p>}
              </div>
              <Button size="sm" variant="secondary-destructive" aria-label={`Retirer ${image.filename}`}
                disabled={image.status === "running" || enCours(image.removal)} onClick={() => setSelection(image)}>Retirer…</Button>
            </li>
          ))}
        </ul>
      )}
      <Confirmation ouvert={!!selection} fermer={() => setSelection(null)} danger
        titre="Retirer cette ISO ?" action="Retirer l’ISO"
        texte={`Le serveur retire ${selection?.filename ?? ""} du partage et du disque. Éjectez d’abord l’ISO des machines virtuelles qui l’utilisent.`}
        surAction={async () => {
          if (!selection) return;
          await source.partageIso.retirer(selection.id);
          annoncer("Retrait de l’ISO demandé");
          invalider();
        }}
      />
    </>
  );
}
