/** La fenêtre qui reçoit un fichier Windows ou Red Hat : envoyé d’ici, lié, ou déjà sur le serveur. */
import { source } from "@donnees";
import { Banner, Button, Checkbox, Input, LayerDialog, Loader, Meter, Radio, Select } from "@cloudflare/kumo";
import { useEffect, useRef, useState } from "react";
import { SessionTerminee } from "../api/client.ts";
import { useLecture } from "../api/lecture.ts";
import { mediaPret, somme, sommeFacultative, type SaisieMedia } from "../api/media.ts";
import { invalider } from "../api/signal.ts";
import { messageDEchec } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { aller } from "../route.ts";
import { famille } from "../systemes.ts";
import { ChoixEvaluation, ChoixRedHat } from "./editeur.tsx";

export type Editeur = "windows" | "rhel" | "sles";

const TYPES = { "windows-iso": "Fichier ISO (conseillé)", "windows-wim": "Image install.wim", "windows-esd": "Image install.esd", winpe: "Archive WinPE" };

const vide = (editeur: Editeur): SaisieMedia => ({
  kind: editeur === "rhel" ? "rhel9" : editeur === "sles" ? "sles" : "windows-iso",
  origine: editeur === "rhel" ? "editeur" : editeur === "sles" ? "serveur" : "envoi",
  fichier: false, nom: "", lien: "", sha256: "", profile: "", confirme: false,
  dvds: [], jeton: "", versions: [], langue: "fr-fr",
});

export function FenetreMedia({ editeur, fermer }: { editeur: Editeur; fermer: () => void }) {
  const [saisie, setSaisie] = useState(() => vide(editeur));
  const [etat, setEtat] = useState<{ envoi: boolean; part: number; refus?: string }>({ envoi: false, part: 0 });
  const fichier = useRef<File | null>(null);
  const arret = useRef<AbortController | null>(null);
  const changer = (c: Partial<SaisieMedia>) => setSaisie((s) => ({ ...s, ...c }));
  const transfert = etat.envoi && saisie.origine === "envoi";
  const chezEditeur = saisie.origine === "editeur";
  const { donnees: offres, erreur: offresPerdues } = useLecture(chezEditeur || saisie.origine === "lien" ? source.offresMedias : null);

  // Fermer l’onglet interromprait le transfert : seul un écouteur sur la fenêtre peut le faire confirmer.
  useEffect(() => {
    if (!transfert) return;
    const retenir = (e: BeforeUnloadEvent) => e.preventDefault();
    window.addEventListener("beforeunload", retenir);
    return () => window.removeEventListener("beforeunload", retenir);
  }, [transfert]);

  const valider = () => {
    setEtat({ envoi: true, part: 0 });
    arret.current = new AbortController();
    const { kind, origine, nom, lien, sha256, profile, dvds, jeton, versions, langue } = saisie;
    const champs = { kind, profile: kind === "winpe" ? profile : "", sha256: sha256.trim() };
    const envoi = origine === "editeur"
      ? editeur === "rhel" ? source.telechargerRedHat(dvds, jeton.trim()) : source.telechargerEvaluation(versions, langue)
      : origine === "envoi" && fichier.current
        ? source.envoyerMedia(fichier.current, champs, (part) => setEtat({ envoi: true, part }), arret.current.signal)
        : source.importerMedia({ ...champs, source: origine === "lien" ? lien : nom, confirmed: saisie.confirme });
    envoi.then(
      () => {
        annoncer(origine === "envoi" ? "Fichier envoyé" : origine === "editeur" ? "Téléchargement demandé" : "Import demandé", "Le serveur prépare le média. Vous pouvez quitter cette page.", "info");
        invalider();
        fermer();
        aller("/systemes");
      },
      (erreur: Error) => {
        if (erreur instanceof SessionTerminee) return;
        setEtat({ envoi: false, part: 0, refus: messageDEchec(erreur) });
      },
    );
  };

  const nomEditeur = famille(editeur).nom;
  return (
    <LayerDialog.Root open onOpenChange={(o) => !o && !etat.envoi && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Ajouter {nomEditeur}</LayerDialog.Title>
        <LayerDialog.Description>
          {transfert
            ? "Gardez cette page ouverte : la fermer interrompt l’envoi, et il faudrait tout recommencer."
            : chezEditeur
              ? editeur === "rhel"
                ? "TWT Deploy télécharge le DVD chez Red Hat avec votre jeton, le vérifie et prépare le démarrage réseau."
                : "TWT Deploy télécharge les ISO officielles de l’Evaluation Center et calcule leurs empreintes."
              : editeur === "sles"
                ? "Téléchargez l’ISO Full 16.0 (amd64 ou arm64) et relevez son SHA-256 sur le portail SUSE. Placez l’ISO dans le dossier d’import du serveur. L’installation depuis l’ISO Full ne demande pas de clé d’enregistrement."
                : `${editeur === "rhel" ? "Red Hat" : "Microsoft"} demande de récupérer le fichier sur son site. Donnez-le ensuite à TWT Deploy.`}
        </LayerDialog.Description>
        <LayerDialog.Body>
          {transfert ? (
            <>
              <Meter label={fichier.current?.name ?? "Fichier"} value={Math.round(etat.part * 100)} customValue={`${Math.round(etat.part * 100)} %`} className="w-full" indicatorClassName="bg-kumo-contrast bg-none" />
              <div className="mt-5"><Button variant="secondary" onClick={() => arret.current?.abort()}>Arrêter l’envoi</Button></div>
            </>
          ) : (
            <div className="flex flex-col gap-5">
              {editeur !== "sles" && <Radio.Group legend="Où est le fichier ?" value={saisie.origine} onValueChange={(v) => { fichier.current = null; changer({ origine: v as SaisieMedia["origine"], fichier: false, nom: "", lien: "" }); }}>
                <Radio.Item value="editeur" label={editeur === "rhel" ? "Chez Red Hat, avec mon jeton" : "Évaluation de Windows Server, chez Microsoft"} />
                {/* Le serveur ne reçoit d’un navigateur que les médias Windows. */}
                {editeur === "windows" && <Radio.Item value="envoi" label="Sur cet ordinateur" />}
                <Radio.Item value="lien" label="Derrière un lien autorisé sur ce serveur" />
                <Radio.Item value="serveur" label="Déjà dans le dossier d’import du serveur" />
              </Radio.Group>}
              {saisie.origine === "envoi" && (
                <label className="flex min-h-24 cursor-pointer flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-kumo-line px-4 text-base text-kumo-subtle focus-within:ring-2 focus-within:ring-kumo-brand hover:bg-kumo-tint">
                  <span className="font-medium break-all text-kumo-default">{saisie.nom || "Choisir le fichier"}</span>
                  <span className="text-sm">64 Go au plus, un seul envoi à la fois</span>
                  <input type="file" className="sr-only" onChange={(e) => { fichier.current = e.target.files?.[0] ?? null; changer({ fichier: fichier.current !== null, nom: fichier.current?.name ?? "" }); }} />
                </label>
              )}
              {saisie.origine === "lien" && (
                <Input label="Lien de téléchargement" className="font-mono" value={saisie.lien} onChange={(e) => changer({ lien: e.target.value.trim() })} spellCheck={false} description={<AideLien kind={saisie.kind} hotes={offres?.hosts} />} />
              )}
              {saisie.origine === "serveur" && (
                <Input label="Nom du fichier dans le dossier d’import" className="font-mono" value={saisie.nom} onChange={(e) => changer({ nom: e.target.value.trim() })} spellCheck={false} autoCapitalize="none" description="Le nom seul, sans dossier." />
              )}
              {chezEditeur && (
                offresPerdues && !offres ? <p role="alert" className="m-0 text-base text-kumo-danger">{offresPerdues.message}</p>
                  : !offres ? <Loader aria-label="Chargement" />
                    : editeur === "rhel" ? <ChoixRedHat offres={offres} saisie={saisie} changer={changer} />
                      : <ChoixEvaluation offres={offres} saisie={saisie} changer={changer} />
              )}
              {!chezEditeur && (
                <Input
                  label={sommeFacultative(saisie) ? "Empreinte SHA-256 (facultatif)" : "Empreinte SHA-256"} className="font-mono" value={saisie.sha256} onChange={(e) => changer({ sha256: e.target.value, confirme: false })} spellCheck={false} autoComplete="off"
                  {...(saisie.sha256 && !somme(saisie.sha256) ? { error: "64 caractères, de 0 à 9 et de a à f.", "aria-invalid": true } : { description: "La suite de 64 caractères publiée par l’éditeur. Elle prouve que le fichier est intact." })}
                />
              )}
              {!chezEditeur && editeur === "rhel" && saisie.sha256 && (
                <Checkbox label="Cette empreinte vient du site de Red Hat. TWT Deploy signera ce DVD avec la clé Secure Boot du serveur." checked={saisie.confirme} onCheckedChange={(v) => changer({ confirme: Boolean(v) })} />
              )}
              {editeur === "sles" && saisie.sha256 && (
                <Checkbox label="Cette empreinte vient du portail SUSE." checked={saisie.confirme} onCheckedChange={(v) => changer({ confirme: Boolean(v) })} />
              )}
              {!chezEditeur && editeur === "windows" && (
                <Select label="Type de fichier" className="w-full" value={saisie.kind} onValueChange={(v) => changer({ kind: v as SaisieMedia["kind"] })} items={TYPES} />
              )}
              {!chezEditeur && saisie.kind === "winpe" && (
                <Input label="Nom court de cette édition" className="font-mono" value={saisie.profile} onChange={(e) => changer({ profile: e.target.value.trim() })} spellCheck={false} autoCapitalize="none" description="40 caractères au plus : minuscules, chiffres et tirets. Ajoutez d’abord le fichier Windows, puis cette archive." />
              )}
              {!chezEditeur && editeur === "windows" && <Banner size="sm" title="Une licence Windows reste nécessaire pour chaque appareil." />}
              {etat.refus && <p role="alert" className="m-0 text-base text-pretty text-kumo-danger">{etat.refus}</p>}
            </div>
          )}
        </LayerDialog.Body>
        {!transfert && (
          <LayerDialog.Actions dismissLabel="Annuler">
            <LayerDialog.Action disabled={etat.envoi || !mediaPret(saisie)} onClick={valider}>{saisie.origine === "envoi" ? "Envoyer" : chezEditeur ? "Télécharger et préparer" : "Ajouter"}</LayerDialog.Action>
          </LayerDialog.Actions>
        )}
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}

const PAGE_MICROSOFT = "https://www.microsoft.com/fr-fr/software-download/windows";

export function AideLien({ kind, hotes }: { kind: SaisieMedia["kind"]; hotes: string[] | undefined }) {
  const page = (version: string) => <a className="text-kumo-link" href={`${PAGE_MICROSOFT}${version}`} target="_blank" rel="noopener noreferrer" aria-label={`Windows ${version} (nouvel onglet)`}>Windows {version}</a>;
  return (
    <>
      Le lien commence par https://. Le serveur télécharge le fichier lui-même.
      {kind === "windows-iso" && <> Sur la page Microsoft de {page("11")} ou de {page("10")}, choisissez la langue, puis copiez le lien du bouton x64. Il est valable 24 heures.</>}
      {hotes && (hotes.length > 0 ? <> {kind === "windows-iso" ? "Autres sites" : "Sites"} autorisés sur ce serveur : {hotes.join(", ")}.</> : kind !== "windows-iso" && <> Aucun site n’est encore autorisé sur ce serveur pour ce type de fichier.</>)}
    </>
  );
}
