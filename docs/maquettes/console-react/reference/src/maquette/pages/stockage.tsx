/** Le dossier du serveur où déposer les fichiers ISO : le choisir, ou en créer un. Réservé à l’administrateur. */
import { Button, Input, LayerDialog, Loader } from "@cloudflare/kumo";
import { ArrowElbowLeftUpIcon, FolderIcon, FolderPlusIcon } from "@phosphor-icons/react";
import { useRef, useState } from "react";
import { annoncer } from "../magasin.ts";

export const DOSSIER_IMPORT = "/srv/http/media/inbox";

interface Dossier { chemin: string; refus?: string; }

/** Ce que le serveur laisse voir : ses emplacements de stockage, puis leurs sous-dossiers. */
const ARBRE: Record<string, Dossier[]> = {
  "": [{ chemin: "/media" }, { chemin: "/mnt" }, { chemin: "/srv" }, { chemin: "/mnt/archives", refus: "Volume monté en lecture seule." }],
  "/media": [],
  "/mnt": [{ chemin: "/mnt/archives", refus: "Volume monté en lecture seule." }, { chemin: "/mnt/stockage" }],
  "/mnt/stockage": [{ chemin: "/mnt/stockage/iso" }, { chemin: "/mnt/stockage/sauvegardes", refus: "La console ne peut pas ouvrir ce dossier." }],
  "/mnt/stockage/iso": [],
  "/srv": [{ chemin: "/srv/partage", refus: "Ce dossier doit appartenir à root et être protégé en écriture." }],
};
const CHOISISSABLES = ["/mnt/stockage/iso"];
const CREABLES = ["/mnt/stockage", "/mnt/stockage/iso", "/srv"];

export function FenetreStockage({ ouvert, fermer, dossier, choisir }: { ouvert: boolean; fermer: () => void; dossier: string; choisir: (d: string) => void }) {
  const [ici, setIci] = useState("");
  const [crees, setCrees] = useState<string[]>([]);
  const [nom, setNom] = useState<string | null>(null);
  const [creation, setCreation] = useState(false);
  const liste = useRef<HTMLParagraphElement>(null);

  const contenu = [...(ARBRE[ici] ?? []), ...crees.filter((c) => c.slice(0, c.lastIndexOf("/")) === ici).map((chemin): Dossier => ({ chemin }))];
  const possible = CHOISISSABLES.includes(ici) || crees.includes(ici);
  const nomOk = nom !== null && nom.length > 0 && nom.length <= 128 && !nom.includes("/") && !nom.startsWith(".");
  const ouvrir = (chemin: string) => { setIci(chemin); setNom(null); liste.current?.focus(); };
  const parent = ici.split("/").length > 2 ? ici.slice(0, ici.lastIndexOf("/")) : "";
  const creer = () => {
    if (!nomOk) return;
    const chemin = `${ici}/${nom}`;
    setCreation(true);
    window.setTimeout(() => { setCrees((c) => [...c, chemin]); setCreation(false); ouvrir(chemin); }, 1200);
  };
  const rang = "flex min-h-11 w-full items-center gap-3 px-3 py-2 text-left text-base";

  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Changer le dossier d’import</LayerDialog.Title>
        <LayerDialog.Description>TWT Deploy y crée un sous-dossier « inbox » pour vos fichiers. Les copies de travail et les ISO gardées vont à côté.</LayerDialog.Description>
        <LayerDialog.Body>
          <div className="flex flex-col gap-4">
            <p ref={liste} tabIndex={-1} aria-live="polite" className="m-0 text-base font-medium break-all outline-none">{ici ? <span className="donnee whitespace-normal">{ici}</span> : "Emplacements de stockage du serveur"}</p>
            <ul aria-label="Dossiers" className="m-0 list-none overflow-hidden rounded-lg p-0 ring ring-kumo-hairline">
              {ici && (
                <li>
                  <button type="button" onClick={() => ouvrir(parent)} className={`${rang} cursor-pointer text-kumo-subtle hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset`}><ArrowElbowLeftUpIcon size={16} />Dossier précédent</button>
                </li>
              )}
              {contenu.map((d) => (
                <li key={d.chemin} className="border-t border-kumo-hairline first:border-t-0">
                  {d.refus ? (
                    <div className={`${rang} text-kumo-subtle`}>
                      <FolderIcon size={16} className="shrink-0" />
                      <span className="min-w-0"><span className="block break-all">{ici ? d.chemin.slice(ici.length + 1) : d.chemin}</span><span className="block text-sm text-pretty">{d.refus}</span></span>
                    </div>
                  ) : (
                    <button type="button" onClick={() => ouvrir(d.chemin)} className={`${rang} cursor-pointer hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset`}><FolderIcon size={16} weight="fill" className="shrink-0 text-kumo-subtle" /><span className="break-all">{ici ? d.chemin.slice(ici.length + 1) : d.chemin}</span></button>
                  )}
                </li>
              ))}
              {contenu.length === 0 && <li className="border-t border-kumo-hairline px-3 py-3 text-sm text-kumo-subtle first:border-t-0">Aucun sous-dossier.</li>}
            </ul>
            {nom === null ? CREABLES.includes(ici) && <Button size="sm" variant="secondary" icon={FolderPlusIcon} className="self-start" onClick={() => setNom("")}>Créer un dossier ici</Button> : (
              <div className="flex items-start gap-2">
                <div className="min-w-0 flex-1">
                  <Input label="Nom du nouveau dossier" autoFocus value={nom} onChange={(e) => setNom(e.target.value.trimStart())} onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); creer(); } }} spellCheck={false}
                    {...(nom && !nomOk ? { error: "Sans barre oblique, et sans point au début.", "aria-invalid": true } : {})} />
                </div>
                <Button variant="secondary" className="mt-6.5" disabled={!nomOk || creation} onClick={creer}>{creation && <Loader size={13} aria-hidden="true" />}Créer</Button>
              </div>
            )}
            <p className="m-0 text-sm text-pretty text-kumo-subtle">
              {possible ? "Les nouvelles préparations utiliseront ce dossier. Les fichiers déjà en place n’y sont pas déplacés." : ici ? "Ce dossier n’est pas prévu pour TWT Deploy. Choisissez un sous-dossier, ou créez-en un." : `Aujourd’hui : ${dossier}`}
            </p>
            {dossier !== DOSSIER_IMPORT && <Button size="sm" variant="ghost" className="-ml-2 self-start" onClick={() => { choisir(DOSSIER_IMPORT); fermer(); annoncer("Dossier d’origine rétabli", DOSSIER_IMPORT); }}>Revenir au dossier d’origine</Button>}
          </div>
        </LayerDialog.Body>
        <LayerDialog.Actions dismissLabel="Annuler">
          <LayerDialog.Action disabled={!possible} onClick={() => { choisir(`${ici}/inbox`); fermer(); annoncer("Dossier d’import enregistré", `${ici}/inbox`); }}>Choisir ce dossier</LayerDialog.Action>
        </LayerDialog.Actions>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
