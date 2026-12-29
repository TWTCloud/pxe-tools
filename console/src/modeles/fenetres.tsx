/** Créer, importer et exporter un modèle. */
import { source } from "@donnees";
import { Banner, Button, Input, InputArea, LayerDialog, Loader, Select, SensitiveInput } from "@cloudflare/kumo";
import { CopyIcon, FileArrowUpIcon } from "@phosphor-icons/react";
import { useCallback, useRef, useState, type MouseEvent } from "react";
import { ErreurApi, SessionTerminee } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { invalider } from "../api/signal.ts";
import type { Modele } from "../api/types.ts";
import { copier } from "../copie.ts";
import { creerGarde, messageDEchec } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { aller } from "../route.ts";
import { ChampVersion, ChampsAcces, enErreur, type Refus } from "./champs.tsx";
import { FAMILLES_MODELE, SAISIE_VIDE, confirmation, creation, nomFamille, type Saisie } from "./saisie.ts";

/** Un envoi à la fois ; le refus du serveur se place sous son champ, ou en bas de la fenêtre. */
export function useEnvoi() {
  const [garde] = useState(creerGarde);
  const [etat, setEtat] = useState<{ envoi: boolean; refus: Refus; message?: string }>({ envoi: false, refus: {} });
  const envoyer = (action: () => Promise<unknown>) => {
    const envoye = garde(action);
    if (!envoye) return;
    setEtat({ envoi: true, refus: {} });
    envoye.then(
      () => setEtat({ envoi: false, refus: {} }),
      (erreur: Error) => {
        if (erreur instanceof SessionTerminee) return;
        const champ = erreur instanceof ErreurApi ? erreur.champ : undefined;
        setEtat({ envoi: false, refus: champ ? { [champ]: erreur.message } : {}, message: messageDEchec(erreur) });
      },
    );
  };
  return { ...etat, envoyer, refuser: (refus: Refus) => setEtat({ envoi: false, refus }) };
}

export const Echec = ({ message }: { message: string | undefined }) =>
  message ? <p role="alert" className="m-0 text-base text-pretty text-kumo-danger">{message}</p> : null;

export function Creer({ fermer, systeme }: { fermer: () => void; systeme?: string | undefined }) {
  const { donnees: choix, erreur } = useLecture(source.choixModeles);
  const [saisie, setSaisie] = useState<Saisie>(() => ({ ...SAISIE_VIDE, ...(systeme ? { famille: systeme } : {}) }));
  const { envoi, refus, message, envoyer, refuser } = useEnvoi();
  const changer = (c: Partial<Saisie>) => setSaisie((x) => ({ ...x, ...c }));
  const { famille } = saisie;
  const defaut = famille === "debian" ? choix?.series[0]?.value : "";
  const v = { ...saisie, version: saisie.version || (defaut ?? "") };
  const creer = () => {
    const confirme = famille === "windows" ? undefined : confirmation(v, true);
    if (confirme) return refuser({ [v.mdp ? "confirm" : "password"]: confirme });
    envoyer(async () => {
      const { id } = await source.creerModele(creation(v));
      annoncer("Modèle créé", v.nom.trim());
      invalider();
      fermer();
      aller(`/systemes/modeles/${id}`);
    });
  };
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Créer un modèle</LayerDialog.Title>
      <LayerDialog.Description>{famille === "windows" ? "Le modèle fixe l’édition de Windows. Le disque et le compte se choisissent au moment d’installer." : famille === "debian" ? "L’essentiel suffit pour commencer. Le reste se règle ensuite, si besoin." : "Le compte et son mot de passe. Le disque et le nom se choisissent au moment d’installer."}</LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Input label="Nom du modèle" maxLength={100} value={v.nom} onChange={(e) => changer({ nom: e.target.value })} {...enErreur(refus.name)} />
          <Select label="Système" className="w-full" value={famille} onValueChange={(x) => setSaisie({ ...SAISIE_VIDE, nom: saisie.nom, famille: String(x) })} items={Object.fromEntries(FAMILLES_MODELE.map((id) => [id, nomFamille(id)]))} />
          {erreur ? <Echec message={erreur.message} /> : !choix ? <Loader aria-label="Chargement" /> : <ChampVersion v={v} changer={changer} refus={refus} choix={choix} creation />}
          <ChampsAcces v={v} changer={changer} refus={refus} garde={false} />
          <Echec message={message} />
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={envoi || !choix || !v.nom.trim() || (famille === "windows" && !v.version)} onClick={creer}>Créer le modèle</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

const TAILLE_IMPORT = 1024 * 1024;

export function lireModele(texte: string): { modele: Record<string, unknown>; nom: string; famille: string } | string {
  if (new Blob([texte]).size > TAILLE_IMPORT) return "1 Mio au plus.";
  try {
    const modele: unknown = JSON.parse(texte);
    if (!modele || typeof modele !== "object" || Array.isArray(modele)) return "Ce texte n’est pas un modèle.";
    const { name, distro } = modele as Record<string, unknown>;
    if (typeof name !== "string" || !name.trim()) return "Ce modèle n’a pas de nom (« name »).";
    return { modele: modele as Record<string, unknown>, nom: name.trim(), famille: typeof distro === "string" ? distro : "debian" };
  } catch {
    return "Ce texte n’est pas du JSON valide.";
  }
}

export function Importer({ modeles, fermer }: { modeles: Modele[]; fermer: () => void }) {
  const [texte, setTexte] = useState("");
  const [motDePasse, setMotDePasse] = useState("");
  const fichier = useRef<HTMLInputElement>(null);
  const { envoi, message, envoyer } = useEnvoi();
  const lu = texte.trim() ? lireModele(texte) : null;
  const modele = lu && typeof lu !== "string" ? lu : null;
  const existant = modeles.find((m) => m.name === modele?.nom);
  const importer = () => {
    if (!modele) return;
    envoyer(async () => {
      const { id, replaced } = await source.importerModele(modele.modele, modele.famille === "windows" ? "" : motDePasse);
      annoncer(replaced ? "Modèle remplacé" : "Modèle importé", modele.nom);
      invalider();
      fermer();
      aller(`/systemes/modeles/${id}`);
    });
  };
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Importer un modèle</LayerDialog.Title>
      <LayerDialog.Description>Choisissez un fichier exporté par TWT Deploy, ou collez son contenu.</LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <input ref={fichier} type="file" accept="application/json,.json" className="hidden" tabIndex={-1} aria-hidden="true" onChange={(e) => { void e.target.files?.[0]?.text().then(setTexte); }} />
          <Button variant="secondary" icon={FileArrowUpIcon} className="self-start" onClick={() => fichier.current?.click()}>Choisir un fichier</Button>
          <InputArea label="Contenu du modèle (JSON)" className="font-mono" rows={8} value={texte} onChange={(e) => setTexte(e.target.value)} spellCheck={false} {...enErreur(typeof lu === "string" ? lu : undefined)} />
          {existant && <Banner size="sm" variant="alert" title={`« ${existant.name} » existe déjà : ses réglages seront remplacés.`} />}
          {modele && modele.famille !== "windows" && <SensitiveInput label="Mot de passe du compte" value={motDePasse} onValueChange={setMotDePasse} autoComplete="new-password" description={existant ? "Un export n’en contient pas. Laissez vide pour garder celui du modèle remplacé." : "Un export n’en contient pas. De 12 à 128 caractères."} />}
          <Echec message={message} />
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={!modele || envoi} onClick={importer}>{existant ? "Remplacer" : "Importer"}</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

export function Exporter({ id, nom }: { id: string; nom: string }) {
  const { donnees, erreur } = useLecture(useCallback(() => source.exporterModele(id), [id]));
  const texte = donnees ? JSON.stringify(donnees, null, 2) : "";
  const contenu = useRef<HTMLPreElement>(null);
  const copierLeTexte = async (e: MouseEvent<HTMLButtonElement>) => {
    const bouton = e.currentTarget;
    const reussie = await copier(texte, bouton.parentElement ?? bouton, bouton);
    bouton.focus({ preventScroll: true });
    if (reussie) annoncer("Modèle copié");
    else if (contenu.current) getSelection()?.selectAllChildren(contenu.current);
  };
  const enregistrer = () => {
    const adresse = URL.createObjectURL(new Blob([texte], { type: "application/json" }));
    const a = document.createElement("a");
    a.href = adresse;
    a.download = `modele-${id}.json`;
    a.click();
    URL.revokeObjectURL(adresse);
  };
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Exporter « {nom} »</LayerDialog.Title>
      <LayerDialog.Description>Pour le garder ou le reprendre sur un autre serveur TWT Deploy. Aucun mot de passe n’y figure.</LayerDialog.Description>
      <LayerDialog.Body>
        {erreur ? <Echec message={erreur.message} /> : !donnees ? <Loader aria-label="Chargement" /> : (
          <>
            <pre ref={contenu} tabIndex={0} aria-label="Contenu du modèle" className="m-0 max-h-80 overflow-y-auto rounded-lg bg-kumo-elevated p-3 font-mono text-xs leading-5 break-all whitespace-pre-wrap ring ring-kumo-hairline focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">{texte}</pre>
            <div className="mt-3"><Button size="sm" variant="secondary" icon={CopyIcon} onClick={(e) => void copierLeTexte(e)}>Copier</Button></div>
          </>
        )}
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Fermer">
        <LayerDialog.Action disabled={!donnees} onClick={enregistrer}>Enregistrer le fichier</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}
