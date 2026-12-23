/** Le catalogue : télécharger un système libre, ou donner à PXE Tools un fichier Windows ou Red Hat. */
import { Banner, Button, Checkbox, Collapsible, Input, LayerCard, LayerDialog, Loader, Meter, Radio, Select, SensitiveInput, cn } from "@cloudflare/kumo";
import { ArrowClockwiseIcon, ArrowUpRightIcon, CaretRightIcon, CheckCircleIcon, DownloadSimpleIcon, ListChecksIcon, PlusIcon } from "@phosphor-icons/react";
import { useRef, useState, type ReactNode } from "react";
import { Cadre, EnTete, LogoFamille, Page } from "../composants.tsx";
import { CATALOGUE, famille, type EntreeCatalogue, type Image, type VersionCatalogue } from "../donnees.ts";
import { annoncer, modifier, telecharger, useMaquette } from "../magasin.ts";
import { aller } from "../route.ts";
import { DOSSIER_IMPORT } from "./stockage.tsx";

type Architecture = "Intel / AMD 64 bits" | "ARM 64 bits";
type Demande = { e: EntreeCatalogue; v: VersionCatalogue };
/** Les systèmes cochés, ou `null` hors de la sélection multiple. */
type Selection = { cles: string[]; basculer: (cle: string) => void } | null;

const cle = (d: Demande) => `${d.e.famille}|${d.v.version}`;
const serveurWindows = (d: Demande) => d.e.famille === "windows" && d.v.version.startsWith("Server");
/** Ce que la personne doit d’abord fournir ou choisir : un fichier, un jeton, une langue. */
const aCompleter = (d: Demande) => Boolean(d.e.besoin);

export function Catalogue() {
  const { images } = useMaquette();
  const [architecture, setArchitecture] = useState<Architecture>("Intel / AMD 64 bits");
  const [cles, setCles] = useState<string[] | null>(null);
  // `rang` change à chaque ouverture : le formulaire repart de zéro, mais reste affiché pendant la fermeture.
  const [fenetre, setFenetre] = useState<{ ouverte: boolean; rang: number; d: Demande | null }>({ ouverte: false, rang: 0, d: null });
  const arm = architecture === "ARM 64 bits";
  // Les tailles du catalogue sont celles des DVD Intel : la fenêtre Red Hat donne celles des DVD ARM.
  const sansTaille = <V extends VersionCatalogue>({ taille: _intel, ...v }: V) => v;
  const entrees = arm ? CATALOGUE.filter((e) => e.famille !== "windows").map((e) => ({ ...e, recommandee: sansTaille(e.recommandee), autres: e.autres.map(sansTaille) })) : CATALOGUE;
  const fermer = () => setFenetre((f) => ({ ...f, ouverte: false }));

  const lancer = ({ e, v }: Demande, precision = v.precision?.split(",")[0], processeur: Architecture = architecture) =>
    telecharger({ id: `${e.famille}-${v.version}${processeur === "ARM 64 bits" ? "-arm64" : ""}`, famille: e.famille, version: v.version, ...(precision ? { precision } : {}), architecture: processeur, taille: v.taille ?? "", etat: "attente", progres: 0, ajoutee: "à l’instant", utilisations: 0 });
  const ajouter = (d: Demande) => {
    if (aCompleter(d)) { setFenetre((f) => ({ ouverte: true, rang: f.rang + 1, d })); return; }
    lancer(d);
    annoncer("Téléchargement demandé", `${famille(d.e.famille).nom} ${d.v.version}. Vous pouvez quitter cette page.`, "info");
  };
  const toutLancer = () => {
    const choisis = entrees.flatMap((e) => [e.recommandee, ...e.autres].map((v) => ({ e, v }))).filter((d) => cles?.includes(cle(d)));
    choisis.forEach((d) => lancer(d));
    setCles(null);
    annoncer(choisis.length > 1 ? `${choisis.length} téléchargements demandés` : "Téléchargement demandé", "Vous pouvez quitter cette page.", "info");
  };
  const selection: Selection = cles && { cles, basculer: (c) => setCles((l) => (l?.includes(c) ? l.filter((x) => x !== c) : [...(l ?? []), c])) };
  const presentes = images.filter((i) => i.architecture === architecture);

  return (
    <Page className="max-w-[1000px]">
      <EnTete
        titre="Catalogue" texte="Choisissez un système : PXE Tools le télécharge chez son éditeur et le garde sur ce serveur."
        actions={<>
          <div><Select aria-label="Processeur des appareils" className="max-sm:w-full" value={architecture} onValueChange={(v) => { setArchitecture(v as Architecture); if (cles) setCles([]); }} items={{ "Intel / AMD 64 bits": "Intel / AMD 64 bits", "ARM 64 bits": "ARM 64 bits" }} /></div>
          <Button variant="secondary" icon={ArrowClockwiseIcon} onClick={() => annoncer("Catalogue à jour", "Aucune nouvelle version.")}>Actualiser</Button>
        </>}
      />
      <LayerCard>
        <LayerCard.Primary className="gap-0 overflow-hidden p-0">
          <ul className="m-0 list-none p-0">
            {entrees.map((e) => <LigneCatalogue key={e.famille} e={e} images={presentes} ajouter={ajouter} selection={selection} />)}
          </ul>
        </LayerCard.Primary>
        <LayerCard.Secondary className={cn("flex min-h-[52px] flex-wrap items-center justify-between gap-x-4 gap-y-2 py-2.5 text-sm font-normal text-kumo-subtle", cles && "sticky bottom-0 z-10")}>
          {cles ? (
            <>
              <span aria-live="polite" className="text-kumo-default">{cles.length === 0 ? "Cochez les systèmes à télécharger." : cles.length === 1 ? "1 système choisi" : `${cles.length} systèmes choisis`}</span>
              <span className="flex gap-2">
                <Button size="sm" variant="ghost" onClick={() => setCles(null)}>Annuler</Button>
                <Button size="sm" variant="primary" disabled={cles.length === 0} onClick={toutLancer}>Télécharger la sélection</Button>
              </span>
            </>
          ) : (
            <>
              <span>Dernière vérification hier à 04:00.</span>
              <Button size="sm" variant="ghost" icon={ListChecksIcon} onClick={() => setCles([])}>Choisir plusieurs systèmes</Button>
            </>
          )}
        </LayerCard.Secondary>
      </LayerCard>
      <LayerDialog.Root open={fenetre.ouverte} onOpenChange={(o) => !o && fermer()}>
        {fenetre.d?.e.famille === "rhel" ? <FenetreRedHat key={fenetre.rang} d={fenetre.d} architecture={architecture} fermer={fermer} lancer={lancer} />
          : fenetre.d && serveurWindows(fenetre.d) ? <FenetreEvaluation key={fenetre.rang} d={fenetre.d} fermer={fermer} lancer={lancer} />
            : fenetre.d && <FenetreWindows key={fenetre.rang} fermer={fermer} />}
      </LayerDialog.Root>
    </Page>
  );
}

function EtatVersion({ d, images, ajouter, principal, selection }: { d: Demande; images: Image[]; ajouter: (d: Demande) => void; principal?: boolean; selection: Selection }) {
  const { e, v } = d;
  const image = images.find((i) => i.famille === e.famille && i.version === v.version);
  const nom = `${famille(e.famille).nom} ${v.version}`;
  const fixe = "flex h-8 items-center justify-end gap-2 text-sm whitespace-nowrap text-kumo-subtle";
  if (image?.etat === "telechargement") return <span className={cn("chiffres text-kumo-default!", fixe)}><Loader size={13} aria-hidden="true" />{image.progres} %</span>;
  if (image?.etat === "attente") return <span className={fixe}><Loader size={13} aria-hidden="true" />En attente</span>;
  if (image?.etat === "preparation") return <span className={fixe}><Loader size={13} aria-hidden="true" />Préparation</span>;
  if (image?.etat === "suppression") return <span className={fixe}>Suppression en cours</span>;
  if (image && image.etat !== "echec" && image.etat !== "manquant") return <span className={fixe}><CheckCircleIcon size={15} weight="fill" className="text-kumo-success" />Sur ce serveur</span>;
  if (selection) return aCompleter(d) ? <span className={fixe}>À ajouter seul</span> : <span className="flex h-8 items-center justify-end"><Checkbox aria-label={`Choisir ${nom}`} checked={selection.cles.includes(cle(d))} onCheckedChange={() => selection.basculer(cle(d))} /></span>;
  const demande = aCompleter(d);
  return (
    <span className="flex items-center justify-end gap-3">
      {image?.etat === "echec" && <span className="text-sm text-kumo-danger">Échec</span>}
      <Button size={principal ? "base" : "sm"} variant="secondary" icon={demande ? PlusIcon : DownloadSimpleIcon} aria-label={`${demande ? "Ajouter" : "Télécharger"} ${nom}`} onClick={() => ajouter(d)}>
        {demande ? "Ajouter…" : image ? "Réessayer" : "Télécharger"}
      </Button>
    </span>
  );
}

function LigneCatalogue({ e, images, ajouter, selection }: { e: EntreeCatalogue; images: Image[]; ajouter: (d: Demande) => void; selection: Selection }) {
  const [ouvert, setOuvert] = useState(false);
  const [archives, setArchives] = useState(false);
  const f = famille(e.famille);
  const image = images.find((i) => i.famille === e.famille && i.version === e.recommandee.version);
  const rangees = e.autres.filter((v) => v.archive).length;
  return (
    <li className="border-t border-kumo-hairline first:border-t-0">
      <Collapsible.Root open={ouvert} onOpenChange={setOuvert}>
        <div className={cn("flex items-start gap-x-4 gap-y-3 px-4 py-4 sm:items-center", !selection && "max-sm:flex-wrap")}>
          <Cadre taille="lg"><LogoFamille id={e.famille} taille={24} /></Cadre>
          <div className={cn("min-w-0 flex-1", !selection && "max-sm:basis-[calc(100%-60px)]")}>
            <div className="flex flex-wrap items-baseline gap-x-2">
              <h2 className="m-0 text-lg leading-6 font-medium">{f.nom}</h2>
              <span className="chiffres text-sm text-kumo-subtle">{[e.recommandee.version, e.recommandee.taille].filter(Boolean).join(" · ")}</span>
            </div>
            <p className="m-0 text-base text-pretty text-kumo-subtle">{f.usage}</p>
            {e.famille === "proxmox" && <p className="m-0 text-sm text-pretty text-kumo-subtle">{image?.etat === "echec" ? image.erreur : "Le démarrage par le réseau doit être actif. Prévoyez 8 Go libres sur ce serveur."}</p>}
            {e.autres.length > 0 && (
              <Collapsible.Trigger render={<button type="button" className="mt-1 -ml-1 inline-flex h-7 cursor-pointer items-center gap-1.5 rounded px-1 text-sm text-kumo-subtle hover:text-kumo-default focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none"><CaretRightIcon size={11} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />{e.autres.length > 1 ? "Autres versions" : "Autre version"}<span className="sr-only"> de {f.nom}</span></button>} />
            )}
          </div>
          <div className={cn("shrink-0", !selection && "max-sm:pl-15")}><EtatVersion d={{ e, v: e.recommandee }} images={images} ajouter={ajouter} selection={selection} principal /></div>
        </div>
        <Collapsible.Panel>
          <ul className="m-0 list-none border-t border-kumo-hairline bg-kumo-elevated py-1 pr-4 pl-4 sm:pl-[76px]">
            {e.autres.filter((v) => archives || !v.archive).map((v) => (
              <li key={v.version} className="flex items-center gap-4 border-t border-kumo-hairline py-2 first:border-t-0">
                <span className="min-w-0 flex-1 text-base"><span className="font-medium">{f.nom} {v.version}</span> <span className="text-sm text-kumo-subtle">{[v.precision, v.archive && "archivée", v.taille].filter(Boolean).join(", ")}</span></span>
                <EtatVersion d={{ e, v }} images={images} ajouter={ajouter} selection={selection} />
              </li>
            ))}
            {rangees > 0 && !archives && (
              <li className="border-t border-kumo-hairline py-2">
                <Button size="sm" variant="ghost" className="-ml-2.5" onClick={() => setArchives(true)}>{rangees > 1 ? `Afficher les ${rangees} versions archivées` : "Afficher la version archivée"}</Button>
              </li>
            )}
          </ul>
        </Collapsible.Panel>
      </Collapsible.Root>
    </li>
  );
}

/* -------------------------------------------------------------------- Windows */

const nomSeul = (nom: string) => nom !== "" && !nom.includes("/");
const estSomme = (s: string) => /^[0-9a-f]{64}$/i.test(s.trim());

function ChampSomme({ valeur, changer, aide, facultative }: { valeur: string; changer: (v: string) => void; aide: string; facultative?: boolean }) {
  return (
    <Input label={facultative ? "Empreinte SHA-256 (facultatif)" : "Empreinte SHA-256"} className="font-mono" value={valeur} onChange={(e) => changer(e.target.value)} spellCheck={false} autoComplete="off"
      {...(valeur && !estSomme(valeur) ? { error: "64 caractères, de 0 à 9 et de a à f.", "aria-invalid": true } : { description: aide })} />
  );
}

function ChampFichier({ valeur, changer, exemple }: { valeur: string; changer: (v: string) => void; exemple: string }) {
  return (
    <Input label="Nom du fichier dans le dossier d’import" className="font-mono" placeholder={exemple} value={valeur} onChange={(e) => changer(e.target.value.trim())} spellCheck={false} autoCapitalize="none"
      {...(valeur.includes("/") ? { error: "Le nom seul, sans dossier.", "aria-invalid": true } : { description: `Déposez-le d’abord dans ${DOSSIER_IMPORT}.` })} />
  );
}

const Externe = ({ children }: { children: ReactNode }) => (
  <a href="#/systemes/catalogue" onClick={(e) => { e.preventDefault(); annoncer("Maquette", "La page de l’éditeur s’ouvrirait dans un nouvel onglet.", "info"); }} className="inline-flex items-center gap-1 self-start text-base text-kumo-link">{children} <ArrowUpRightIcon size={13} /></a>
);

const TYPES_WINDOWS: Record<string, { libelle: string; exemple: string; aide?: string }> = {
  iso: { libelle: "Fichier ISO (conseillé)", exemple: "Win11_25H2_French_x64.iso" },
  wim: { libelle: "Image install.wim", exemple: "install.wim", aide: "Une image Windows déjà extraite d’un ISO, ou préparée par vos soins." },
  esd: { libelle: "Image install.esd", exemple: "install.esd", aide: "La même chose qu’un fichier WIM, plus compressée." },
  winpe: { libelle: "Archive WinPE", exemple: "winpe-atelier.zip", aide: "WinPE est le petit Windows qui lance l’installation. L’archive .zip contient le vôtre, avec sa propre procédure. Importez d’abord l’image Windows qu’elle installe." },
};

/** Taille d’exemple du fichier envoyé : l’avancement vient du navigateur, qui connaît les octets partis. */
const ENVOI = 7.2;

function FenetreWindows({ fermer }: { fermer: () => void }) {
  const [source, setSource] = useState("envoi");
  const [type, setType] = useState("iso");
  const [avance, setAvance] = useState(false);
  const [v, setV] = useState({ fichier: "", lien: "", somme: "", edition: "" });
  const [envoi, setEnvoi] = useState<number | null>(null);
  const minuterie = useRef(0);
  const t = TYPES_WINDOWS[type]!;
  const changer = (c: Partial<typeof v>) => setV((x) => ({ ...x, ...c }));

  const lienOk = /^https:\/\/\S+$/.test(v.lien);
  const evaluation = v.lien.startsWith("https://software-static.download.prss.microsoft.com/");
  const editionOk = type !== "winpe" || /^[a-z0-9-]{1,40}$/.test(v.edition);
  const sommeOk = v.somme ? estSomme(v.somme) : source === "envoi" || (source === "lien" && evaluation);
  const pret = editionOk && sommeOk && (source === "lien" ? lienOk : nomSeul(v.fichier));

  const terminer = () => {
    const id = `windows-${Date.now()}`;
    modifier((e) => ({ images: [{ id, famille: "windows", version: "11 25H2", architecture: "Intel / AMD 64 bits", taille: "", etat: "preparation", erreur: "Vérification du fichier, puis extraction des éditions.", ajoutee: "à l’instant", utilisations: 0 }, ...e.images.filter((i) => i.famille !== "windows" || i.version !== "11 25H2")] }));
    window.setTimeout(() => modifier((e) => ({ images: e.images.map((i) => (i.id === id ? { ...i, etat: "prete", editions: ["Windows 11 Famille", "Windows 11 Professionnel", "Windows 11 Éducation"] } : i)) })), 6000);
    annoncer(source === "envoi" ? "Fichier envoyé" : "Import demandé", "Le serveur prépare Windows. Vous pouvez quitter cette page.", "info");
    fermer();
    aller("/systemes");
  };
  const valider = () => {
    if (source !== "envoi") { terminer(); return; }
    setEnvoi(0);
    let fait = 0;
    minuterie.current = window.setInterval(() => {
      fait = Math.min(100, fait + 4);
      setEnvoi(fait);
      if (fait === 100) { window.clearInterval(minuterie.current); terminer(); }
    }, 300);
  };
  const arreter = () => { window.clearInterval(minuterie.current); setEnvoi(null); annoncer("Envoi interrompu", "Recommencez-le quand vous voulez.", "info"); };

  if (envoi !== null)
    return (
      <LayerDialog.Content>
        <LayerDialog.Title>Envoi du fichier au serveur</LayerDialog.Title>
        <LayerDialog.Description>Gardez cette page ouverte : la fermer interrompt l’envoi, et il faudrait tout recommencer.</LayerDialog.Description>
        <LayerDialog.Body>
          <Meter label={v.fichier} value={envoi} customValue={`${((ENVOI * envoi) / 100).toLocaleString("fr-FR", { minimumFractionDigits: 1, maximumFractionDigits: 1 })} sur ${ENVOI.toLocaleString("fr-FR")} Go · ${envoi} %`} className="w-full" indicatorClassName="bg-kumo-contrast bg-none" />
          <div className="mt-5"><Button variant="secondary" onClick={arreter}>Arrêter l’envoi</Button></div>
        </LayerDialog.Body>
      </LayerDialog.Content>
    );

  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Ajouter Windows</LayerDialog.Title>
      <LayerDialog.Description>Microsoft demande de télécharger Windows depuis son site. Récupérez le fichier ISO ou son lien, puis donnez-le à PXE Tools.</LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <div className="flex flex-wrap gap-x-5 gap-y-1"><Externe>Page de Windows 11</Externe><Externe>Page de Windows 10</Externe></div>
          <Radio.Group legend={type === "iso" ? "Où est le fichier ISO ?" : "Où est le fichier ?"} value={source} onValueChange={(x) => { setSource(String(x)); changer({ fichier: "", lien: "" }); }}>
            <Radio.Item value="envoi" label="Sur cet ordinateur" />
            <Radio.Item value="lien" label={type === "iso" ? "J’ai le lien donné par Microsoft" : "Derrière un lien autorisé sur ce serveur"} />
            <Radio.Item value="serveur" label="Déjà sur le serveur PXE Tools" />
          </Radio.Group>
          {source === "envoi" && (
            <button type="button" onClick={() => changer({ fichier: t.exemple })} className="flex min-h-24 cursor-pointer flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-kumo-line px-4 text-base text-kumo-subtle hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none">
              {v.fichier ? <><span className="font-medium break-all text-kumo-default">{v.fichier}</span><span className="text-sm">Cliquez pour en choisir un autre.</span></> : <><span className="font-medium text-kumo-default">Choisir le fichier</span><span className="text-sm">64 Go au plus, un seul envoi à la fois</span></>}
            </button>
          )}
          {source === "lien" && (
            <Input label="Lien de téléchargement" className="font-mono" placeholder="https://software.download.prss.microsoft.com/…" value={v.lien} onChange={(e) => changer({ lien: e.target.value.trim() })} spellCheck={false}
              {...(v.lien && !lienOk ? { error: "Le lien commence par https://", "aria-invalid": true } : { description: type === "iso" ? "Le lien du bouton « 64-bit Download », valable 24 heures. Le serveur télécharge le fichier lui-même." : "L’administrateur du serveur fixe la liste des sites autorisés." })} />
          )}
          {source === "serveur" && <ChampFichier valeur={v.fichier} changer={(fichier) => changer({ fichier })} exemple={t.exemple} />}
          <ChampSomme valeur={v.somme} changer={(somme) => changer({ somme })} facultative={source === "envoi" || (source === "lien" && evaluation)}
            aide={source === "lien" ? "Une suite de 64 caractères publiée par Microsoft à côté du téléchargement. Elle prouve que le fichier est intact." : "Une suite de 64 caractères publiée par l’éditeur. Elle prouve que le fichier est intact."} />
          {type === "winpe" && <Input label="Nom court de cette édition" className="font-mono" placeholder="poste-atelier" value={v.edition} onChange={(e) => changer({ edition: e.target.value.trim() })} spellCheck={false} autoCapitalize="none" {...(v.edition && !editionOk ? { error: "40 caractères au plus : minuscules, chiffres et tirets.", "aria-invalid": true } : { description: "Il servira à la choisir dans un modèle." })} />}
          <Collapsible.Root open={avance} onOpenChange={setAvance}>
            <Collapsible.Trigger render={<Button variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", avance && "rotate-90")} />Mon fichier n’est pas un ISO</Button>} />
            <Collapsible.Panel>
              <div className="pt-3"><Select label="Type de fichier" className="w-full" value={type} onValueChange={(x) => { setType(String(x)); changer({ fichier: "" }); }} items={Object.fromEntries(Object.entries(TYPES_WINDOWS).map(([k, x]) => [k, x.libelle]))} description={t.aide ?? "Le fichier que Microsoft propose au téléchargement."} /></div>
            </Collapsible.Panel>
          </Collapsible.Root>
          <Banner size="sm" title="Une licence Windows reste nécessaire pour chaque appareil." />
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={!pret} onClick={valider}>{source === "envoi" ? "Envoyer" : source === "lien" ? "Télécharger" : "Ajouter"}</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

type Lancer = (d: Demande, precision?: string, processeur?: Architecture) => void;

const LANGUES = ["Français", "Anglais (États-Unis)", "Allemand", "Espagnol", "Italien", "Japonais", "Russe", "Chinois simplifié"];

function FenetreEvaluation({ d, fermer, lancer }: { d: Demande; fermer: () => void; lancer: Lancer }) {
  const [langue, setLangue] = useState("Français");
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Ajouter Windows {d.v.version}</LayerDialog.Title>
      <LayerDialog.Description>Une version d’essai offerte par Microsoft, à réserver aux tests. PXE Tools la télécharge lui-même : environ {d.v.version.includes("2025") ? "8" : "5"} Go.</LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Select label="Langue" className="w-full" value={langue} onValueChange={(x) => setLangue(String(x))} items={Object.fromEntries(LANGUES.map((l) => [l, l]))} description="Éditions Standard et Datacenter, avec ou sans bureau." />
          <Banner size="sm" title="Elle fonctionne 180 jours, après une activation en ligne dans les 10 premiers jours." />
          <p className="m-0 text-sm text-pretty text-kumo-subtle">Vous avez une licence ? Ajoutez plutôt votre propre ISO de Windows Server, avec le bouton « Ajouter… » de Windows.</p>
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action onClick={() => { lancer(d, `Évaluation, ${langue.toLowerCase()}`); fermer(); annoncer("Téléchargement demandé", `Windows ${d.v.version}. Vous pouvez quitter cette page.`, "info"); }}>Télécharger</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

/* -------------------------------------------------------------------- Red Hat */

const DVD: { version: string; processeur: Architecture; taille: string }[] = [
  { version: "9.9", processeur: "Intel / AMD 64 bits", taille: "15,1 Go" }, { version: "9.9", processeur: "ARM 64 bits", taille: "13,0 Go" },
  { version: "9.8", processeur: "Intel / AMD 64 bits", taille: "14,5 Go" }, { version: "9.8", processeur: "ARM 64 bits", taille: "12,4 Go" },
];
const cleDvd = (x: (typeof DVD)[number]) => `${x.version}|${x.processeur}`;

function FenetreRedHat({ d, architecture, fermer, lancer }: { d: Demande; architecture: Architecture; fermer: () => void; lancer: Lancer }) {
  const { images } = useMaquette();
  const presents = (x: (typeof DVD)[number]) => images.some((i) => i.famille === "rhel" && i.version === x.version && i.architecture === x.processeur && i.etat !== "echec");
  const depart = `${d.v.version}|${architecture}`;
  const [source, setSource] = useState("jeton");
  const [choisis, setChoisis] = useState([depart]);
  const [dvd, setDvd] = useState(depart);
  const [v, setV] = useState({ jeton: "", fichier: "", lien: "", somme: "" });
  const autre = dvd === "autre";
  const lienOk = /^https:\/\/\S+$/.test(v.lien);
  const pret = source === "jeton" ? v.jeton.length > 8 && choisis.length > 0 : (source === "lien" ? lienOk : nomSeul(v.fichier)) && (!autre || estSomme(v.somme));
  const valider = () => {
    const liste = source === "jeton" ? DVD.filter((x) => choisis.includes(cleDvd(x))) : DVD.filter((x) => cleDvd(x) === dvd);
    liste.forEach((x) => lancer({ e: d.e, v: { version: x.version, taille: x.taille } }, undefined, x.processeur));
    if (autre) annoncer("Import demandé", "Le serveur vérifie puis prépare le DVD.", "info");
    fermer();
    aller("/systemes");
  };
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>Ajouter Red Hat Enterprise Linux</LayerDialog.Title>
      <LayerDialog.Description>Red Hat demande un compte. Un compte développeur gratuit suffit.</LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Radio.Group legend="Comment l’obtenir ?" value={source} onValueChange={(x) => setSource(String(x))}>
            <Radio.Item value="jeton" label="Télécharger avec mon jeton Red Hat (conseillé)" />
            <Radio.Item value="serveur" label="Le DVD est déjà sur le serveur PXE Tools" />
            <Radio.Item value="lien" label="Le DVD est derrière un lien autorisé sur ce serveur" />
          </Radio.Group>
          {source === "jeton" ? (
            <>
              <SensitiveInput label="Jeton d’accès Red Hat" value={v.jeton} onValueChange={(jeton) => setV({ ...v, jeton })} description="Il se crée sur le portail client de Red Hat. PXE Tools l’oublie dès que le téléchargement commence." />
              <Checkbox.Group legend="DVD à télécharger" value={choisis} allValues={DVD.map(cleDvd)} onValueChange={setChoisis} {...(choisis.length === 0 ? { error: "Choisissez au moins un DVD." } : {})}>
                {DVD.map((x) => <Checkbox.Item key={cleDvd(x)} value={cleDvd(x)} disabled={presents(x)} label={`${x.version}, ${x.processeur}, ${presents(x) ? "déjà demandé" : x.taille}`} />)}
              </Checkbox.Group>
            </>
          ) : (
            <>
              <Select label="DVD" className="w-full" value={dvd} onValueChange={(x) => setDvd(String(x))} items={{ ...Object.fromEntries(DVD.map((x) => [cleDvd(x), `Red Hat ${x.version}, ${x.processeur}`])), autre: "Un autre DVD de Red Hat 9" }} {...(autre ? {} : { description: "PXE Tools vérifie lui-même l’empreinte officielle de ce DVD." })} />
              {source === "serveur" ? <ChampFichier valeur={v.fichier} changer={(fichier) => setV({ ...v, fichier })} exemple="rhel-9.9-x86_64-dvd.iso" />
                : <Input label="Lien du DVD" className="font-mono" placeholder="https://depot.example.com/rhel-9.9-x86_64-dvd.iso" value={v.lien} onChange={(e) => setV({ ...v, lien: e.target.value.trim() })} spellCheck={false} {...(v.lien && !lienOk ? { error: "Le lien commence par https://", "aria-invalid": true } : { description: "L’administrateur du serveur fixe la liste des sites autorisés." })} />}
              {autre && <ChampSomme valeur={v.somme} changer={(somme) => setV({ ...v, somme })} aide="Red Hat la publie à côté du DVD. Elle prouve que le fichier est intact." />}
            </>
          )}
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={!pret} onClick={valider}>{source === "serveur" ? "Ajouter" : "Télécharger"}</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}
