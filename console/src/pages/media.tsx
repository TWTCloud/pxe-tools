/** La fenêtre qui reçoit un fichier Windows ou Red Hat : envoyé d’ici, lié, ou déjà sur le serveur. */
import { source } from "@donnees";
import { Banner, Button, Checkbox, Input, LayerDialog, Meter, Radio, Select } from "@cloudflare/kumo";
import { useEffect, useRef, useState } from "react";
import { SessionTerminee } from "../api/client.ts";
import { mediaPret, somme, sommeFacultative, type SaisieMedia } from "../api/media.ts";
import { invalider } from "../api/signal.ts";
import { messageDEchec } from "../envoi.ts";
import { annoncer } from "../messages.ts";
import { aller } from "../route.ts";

export type Editeur = "windows" | "rhel";

const TYPES = { "windows-iso": "Fichier ISO (conseillé)", "windows-wim": "Image install.wim", "windows-esd": "Image install.esd", winpe: "Archive WinPE" };

const vide = (editeur: Editeur): SaisieMedia => ({
  kind: editeur === "rhel" ? "rhel9" : "windows-iso",
  origine: editeur === "rhel" ? "serveur" : "envoi",
  fichier: false, nom: "", lien: "", sha256: "", profile: "", confirme: false,
});

export function FenetreMedia({ editeur, fermer }: { editeur: Editeur; fermer: () => void }) {
  const [saisie, setSaisie] = useState(() => vide(editeur));
  const [etat, setEtat] = useState<{ envoi: boolean; part: number; refus?: string }>({ envoi: false, part: 0 });
  const fichier = useRef<File | null>(null);
  const arret = useRef<AbortController | null>(null);
  const changer = (c: Partial<SaisieMedia>) => setSaisie((s) => ({ ...s, ...c }));
  const transfert = etat.envoi && saisie.origine === "envoi";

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
    const { kind, origine, nom, lien, sha256, profile } = saisie;
    const champs = { kind, profile: kind === "winpe" ? profile : "", sha256: sha256.trim() };
    const envoi = origine === "envoi" && fichier.current
      ? source.envoyerMedia(fichier.current, champs, (part) => setEtat({ envoi: true, part }), arret.current.signal)
      : source.importerMedia({ ...champs, source: origine === "lien" ? lien : nom, confirmed: saisie.confirme });
    envoi.then(
      () => {
        annoncer(origine === "envoi" ? "Fichier envoyé" : "Import demandé", "Le serveur prépare le média. Vous pouvez quitter cette page.", "info");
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

  const nomEditeur = editeur === "rhel" ? "Red Hat Enterprise Linux" : "Windows";
  return (
    <LayerDialog.Root open onOpenChange={(o) => !o && !etat.envoi && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Ajouter {nomEditeur}</LayerDialog.Title>
        <LayerDialog.Description>
          {transfert
            ? "Gardez cette page ouverte : la fermer interrompt l’envoi, et il faudrait tout recommencer."
            : `${editeur === "rhel" ? "Red Hat" : "Microsoft"} demande de récupérer le fichier sur son site. Donnez-le ensuite à PXE Tools.`}
        </LayerDialog.Description>
        <LayerDialog.Body>
          {transfert ? (
            <>
              <Meter label={fichier.current?.name ?? "Fichier"} value={Math.round(etat.part * 100)} customValue={`${Math.round(etat.part * 100)} %`} className="w-full" indicatorClassName="bg-kumo-contrast bg-none" />
              <div className="mt-5"><Button variant="secondary" onClick={() => arret.current?.abort()}>Arrêter l’envoi</Button></div>
            </>
          ) : (
            <div className="flex flex-col gap-5">
              <Radio.Group legend="Où est le fichier ?" value={saisie.origine} onValueChange={(v) => { fichier.current = null; changer({ origine: v as SaisieMedia["origine"], fichier: false, nom: "", lien: "" }); }}>
                {/* Le serveur ne reçoit d’un navigateur que les médias Windows. */}
                {editeur === "windows" && <Radio.Item value="envoi" label="Sur cet ordinateur" />}
                <Radio.Item value="lien" label="Derrière un lien autorisé sur ce serveur" />
                <Radio.Item value="serveur" label="Déjà dans le dossier d’import du serveur" />
              </Radio.Group>
              {saisie.origine === "envoi" && (
                <label className="flex min-h-24 cursor-pointer flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-kumo-line px-4 text-base text-kumo-subtle focus-within:ring-2 focus-within:ring-kumo-brand hover:bg-kumo-tint">
                  <span className="font-medium break-all text-kumo-default">{saisie.nom || "Choisir le fichier"}</span>
                  <span className="text-sm">64 Go au plus, un seul envoi à la fois</span>
                  <input type="file" className="sr-only" onChange={(e) => { fichier.current = e.target.files?.[0] ?? null; changer({ fichier: fichier.current !== null, nom: fichier.current?.name ?? "" }); }} />
                </label>
              )}
              {saisie.origine === "lien" && (
                <Input label="Lien de téléchargement" className="font-mono" value={saisie.lien} onChange={(e) => changer({ lien: e.target.value.trim() })} spellCheck={false} description="Le lien commence par https://. Le serveur télécharge le fichier lui-même." />
              )}
              {saisie.origine === "serveur" && (
                <Input label="Nom du fichier dans le dossier d’import" className="font-mono" value={saisie.nom} onChange={(e) => changer({ nom: e.target.value.trim() })} spellCheck={false} autoCapitalize="none" description="Le nom seul, sans dossier." />
              )}
              <Input
                label={sommeFacultative(saisie) ? "Empreinte SHA-256 (facultatif)" : "Empreinte SHA-256"} className="font-mono" value={saisie.sha256} onChange={(e) => changer({ sha256: e.target.value, confirme: false })} spellCheck={false} autoComplete="off"
                {...(saisie.sha256 && !somme(saisie.sha256) ? { error: "64 caractères, de 0 à 9 et de a à f.", "aria-invalid": true } : { description: "La suite de 64 caractères publiée par l’éditeur. Elle prouve que le fichier est intact." })}
              />
              {editeur === "rhel" && saisie.sha256 && (
                <Checkbox label="Cette empreinte vient du site de Red Hat. PXE Tools signera ce DVD avec la clé Secure Boot du serveur." checked={saisie.confirme} onCheckedChange={(v) => changer({ confirme: Boolean(v) })} />
              )}
              {editeur === "windows" && (
                <Select label="Type de fichier" className="w-full" value={saisie.kind} onValueChange={(v) => changer({ kind: v as SaisieMedia["kind"] })} items={TYPES} />
              )}
              {saisie.kind === "winpe" && (
                <Input label="Nom court de cette édition" className="font-mono" value={saisie.profile} onChange={(e) => changer({ profile: e.target.value.trim() })} spellCheck={false} autoCapitalize="none" description="40 caractères au plus : minuscules, chiffres et tirets." />
              )}
              {editeur === "windows" && <Banner size="sm" title="Une licence Windows reste nécessaire pour chaque appareil." />}
              <p className="m-0 text-sm text-pretty text-kumo-subtle">
                {editeur === "rhel" ? "Pour télécharger un DVD avec votre jeton Red Hat : " : "Pour une version d’évaluation de Windows Server : "}
                <a href="/settings/images/add" className="text-kumo-link">ouvrez le catalogue de la console actuelle</a>.
              </p>
              {etat.refus && <p role="alert" className="m-0 text-base text-pretty text-kumo-danger">{etat.refus}</p>}
            </div>
          )}
        </LayerDialog.Body>
        {!transfert && (
          <LayerDialog.Actions dismissLabel="Annuler">
            <LayerDialog.Action disabled={etat.envoi || !mediaPret(saisie)} onClick={valider}>{saisie.origine === "envoi" ? "Envoyer" : "Ajouter"}</LayerDialog.Action>
          </LayerDialog.Actions>
        )}
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
