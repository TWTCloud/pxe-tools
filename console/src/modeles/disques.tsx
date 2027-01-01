/** Les disques d’un modèle Debian. Une ligne par partition ; une petite fenêtre pour en changer une. Repris de la maquette. */
import { Banner, Button, Checkbox, Collapsible, DropdownMenu, Input, LayerDialog, Radio, Select, cn } from "@cloudflare/kumo";
import { CaretDownIcon, CaretRightIcon, CheckCircleIcon, PencilSimpleIcon, PlusIcon } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import type { ReglagesDebian } from "../api/types.ts";
import { Carte } from "../composants.tsx";
import {
  DEPARTS, FORMATS, NIVEAUX, avecDossier, bilans, exemples, libre, partitionsDe, refusInstallation, refusRecette, taille, volume,
  type Bilan, type DisqueRecette, type Format, type Grappe, type Groupe, type Recette, type Volume,
} from "./recette.ts";

const EFFACEMENTS = { aucun: "Non", partial: "Rapide : début et fin du disque", full: "Complet : tout le disque, plusieurs heures" };

/** Une fenêtre à la fois. `rang` : -1 pour un ajout. */
type Ouverte =
  | { genre: "partition"; disque: number; rang: number }
  | { genre: "volume"; groupe: number; rang: number }
  | { genre: "disque" | "groupe" | "grappe"; rang: number };

export type Reference = NonNullable<ReglagesDebian["reference"]>;

const nomDisque = (d: Reference["disks"][number]) => [d.path, d.size_bytes > 0 && taille({ taille: Math.round(d.size_bytes / 1_000_000), reste: false }), d.model].filter(Boolean).join(", ");

export function ChoixReference({ reference, changer, quoi }: { reference: Reference; changer: (id: string) => void; quoi: string }) {
  return (
    <Select label="Appareil de référence (facultatif)" className="w-full" value={reference.selected} onValueChange={(v) => changer(String(v))}
      items={{ "": "Aucun, modèle général", ...Object.fromEntries(reference.devices.map((a) => [a.id, a.name])) }}
      description={`Son inventaire propose ${quoi}, et TWT Deploy vérifie que le modèle lui convient. Ce choix est enregistré aussitôt.`} />
  );
}

export function Problemes({ titre, liste }: { titre: string; liste: string[] }) {
  if (liste.length === 0) return null;
  return <Banner variant="alert" title={titre} description={<ul className="m-0 list-disc pl-4">{liste.map((l) => <li key={l}>{l}</li>)}</ul>} />;
}

/** Le même éditeur pour une installation : les disques sont ceux de l’appareil, et aucun modèle n’est touché. */
export interface PourInstaller {
  disques: Reference["disks"];
  departs: { nom: string; recette: Recette }[];
  refus: string[];
  kickstart?: boolean;
}

export function EditeurDisques({ recette, changer, reference, choisirReference, pourInstaller }: {
  recette: Recette | null;
  changer: (r: Recette | null) => void;
  /** Nul sans le droit de consulter les appareils. */
  reference: Reference | null;
  choisirReference: (id: string) => void;
  pourInstaller?: PourInstaller;
}) {
  const [ouverte, setOuverte] = useState<Ouverte | null>(null);
  const connus = pourInstaller?.disques ?? (reference?.selected ? reference.disks : []);
  const refus = recette && !pourInstaller ? refusRecette(recette, connus.map((d) => d.path)) : [];
  const installation = recette && !pourInstaller && refus.length === 0 ? refusInstallation(recette) : [];
  const parts = recette ? partitionsDe(recette) : [];
  const kickstart = Boolean(pourInstaller?.kickstart);
  const raid = !kickstart || connus.length >= 2;
  const poses = connus.length > 0 ? exemples(connus.map((d) => d.path), reference?.boot_mode === "BIOS") : [];
  const departs = pourInstaller?.departs ?? (poses.length > 0 ? poses : Object.values(DEPARTS));
  const places = recette ? bilans(recette, Object.fromEntries(connus.filter((d) => d.size_bytes > 0).map((d) => [d.path, Math.floor(d.size_bytes / 1_000_000)]))) : null;

  return (
    <div className="flex flex-col gap-5">
      {!pourInstaller && (
        <Radio.Group legend="Comment préparer les disques ?" appearance="card" value={recette ? "recette" : "guide"} onValueChange={(v) => changer(v === "guide" ? null : departs[0]!.recette)}>
          <Radio.Item value="guide" label="Un disque entier (conseillé)" description="Vous choisissez le disque au moment d’installer. Debian s’occupe du reste." />
          <Radio.Item value="recette" label="Sur mesure" description="Le modèle fixe les disques, leurs partitions et leur taille. Pour des appareils identiques." />
        </Radio.Group>
      )}
      {recette && (
        <>
          <Carte titre="Point de départ" commande={
            <DropdownMenu>
              <DropdownMenu.Trigger render={<Button size="sm" variant="secondary">Repartir d’un exemple<CaretDownIcon size={12} className="text-kumo-subtle" /></Button>} />
              <DropdownMenu.Content>{departs.map((d) => <DropdownMenu.Item key={d.nom} onClick={() => changer(d.recette)}>{d.nom}</DropdownMenu.Item>)}</DropdownMenu.Content>
            </DropdownMenu>
          }>
            {reference && !pourInstaller ? <ChoixReference reference={reference} changer={choisirReference} quoi="ses disques" />
              : <p className="m-0 text-sm text-kumo-subtle">Partir d’un exemple puis ajuster les disques.</p>}
          </Carte>
          <Problemes titre="À corriger avant d’enregistrer" liste={refus} />
          <Problemes titre="Ce modèle sera refusé au moment d’installer" liste={installation} />
          <Problemes titre="À corriger avant de continuer" liste={pourInstaller?.refus ?? []} />
          {refus.length === 0 && installation.length === 0 && (pourInstaller?.refus.length ?? 0) === 0 && parts.length > 0 && (
            <p className="m-0 flex items-start gap-2 text-base text-kumo-default"><CheckCircleIcon size={18} weight="fill" className="mt-0.5 shrink-0 text-kumo-success" /><span>{resumeRecette(recette)}</span></p>
          )}

          {recette.disques.map((d, n) => (
            <Carte key={n} titre={<span className="donnee text-kumo-default">{d.chemin || "Disque à choisir"}</span>} corps="p-0"
              commande={<Button size="sm" variant="ghost" icon={PencilSimpleIcon} onClick={() => setOuverte({ genre: "disque", rang: n })}>Régler<span className="sr-only"> le disque {d.chemin}</span></Button>}>
              <Place bilan={places?.disques[n]} />
              {(d.effacement !== "aucun" || d.serie) && <p className="m-0 border-b border-kumo-hairline px-4 py-2.5 text-sm text-kumo-subtle">{[d.effacement === "partial" ? "Effacement rapide avant d’installer." : d.effacement === "full" ? "Effacement complet avant d’installer, plusieurs heures." : "", d.serie && `Seulement le disque de numéro de série ${d.serie}.`].filter(Boolean).join(" ")}</p>}
              <Lignes volumes={d.partitions} vide="Aucune partition." ouvrir={(rang) => setOuverte({ genre: "partition", disque: n, rang })} />
              <Ajout onClick={() => setOuverte({ genre: "partition", disque: n, rang: -1 })}>Ajouter une partition</Ajout>
            </Carte>
          ))}
          {(!kickstart || recette.disques.length < Math.min(2, connus.length)) && <Button variant="secondary" icon={PlusIcon} className="self-start" onClick={() => setOuverte({ genre: "disque", rang: -1 })}>Ajouter un disque</Button>}

          {recette.groupes.map((g, n) => (
            <Carte key={g.nom} titre={<>Volume réuni « <span className="text-kumo-default">{g.nom}</span> »</>} corps="p-0"
              commande={<Button size="sm" variant="ghost" icon={PencilSimpleIcon} onClick={() => setOuverte({ genre: "groupe", rang: n })}>Régler<span className="sr-only"> le volume réuni {g.nom}</span></Button>}>
              <p className="m-0 border-b border-kumo-hairline px-4 py-2.5 text-sm text-kumo-subtle">Réunit {g.supports.map((s) => ouEst(recette, s)).join(" et ") || "aucune partition"}.</p>
              <Place bilan={places?.groupes[n]} />
              <Lignes volumes={g.volumes} vide="Aucun volume." ouvrir={(rang) => setOuverte({ genre: "volume", groupe: n, rang })} />
              <Ajout onClick={() => setOuverte({ genre: "volume", groupe: n, rang: -1 })}>Ajouter un volume</Ajout>
            </Carte>
          ))}
          {recette.grappes.map((g, n) => (
            <Carte key={g.nom} titre={<>Groupe RAID « <span className="text-kumo-default">{g.nom}</span> »</>} commande={<Button size="sm" variant="ghost" icon={PencilSimpleIcon} onClick={() => setOuverte({ genre: "grappe", rang: n })}>Régler<span className="sr-only"> le groupe RAID {g.nom}</span></Button>}>
              <p className="m-0 text-base">{NIVEAUX[g.niveau]}</p>
              <p className="m-0 mt-0.5 text-sm text-kumo-subtle">Avec {g.membres.map((m) => ouEst(recette, m)).join(", ") || "aucune partition"}.{g.secours.length > 0 && ` En réserve : ${g.secours.map((m) => ouEst(recette, m)).join(", ")}.`}{g.lvm && " Sert ensuite à un volume réuni."}</p>
              <Place bilan={places?.grappes[n]} classe="mt-2" />
            </Carte>
          ))}
          <Repli titre="Réunir des disques" ouvertAuDepart={parts.some((p) => ["lvm-pv", "raid-member"].includes(p.format)) && recette.groupes.length + recette.grappes.length === 0}>
            <Proposition titre="Volume réuni (LVM)" texte="Additionne plusieurs partitions, puis se découpe en volumes que l’on peut agrandir plus tard. Donnez d’abord l’usage « Part d’un volume réuni » à une partition." action="Ajouter un volume réuni" surAction={() => setOuverte({ genre: "groupe", rang: -1 })} />
            {raid && <Proposition titre="Groupe RAID" texte={kickstart ? RAID_KICKSTART : `Répartit les données sur plusieurs disques, le plus souvent pour survivre à la panne de l’un d’eux. ${RAID_A_INSTALLER}`} action="Ajouter un groupe RAID" surAction={() => setOuverte({ genre: "grappe", rang: -1 })} />}
          </Repli>
          <Fenetres r={recette} ouverte={ouverte} fermer={() => setOuverte(null)} maj={changer} reference={connus} installation={pourInstaller !== undefined} kickstart={kickstart} raid={raid} />
        </>
      )}
    </div>
  );
}

const RAID_A_INSTALLER = "Chaque disque porte les mêmes partitions : une de démarrage, UEFI ou BIOS, puis les parts RAID.";
const RAID_KICKSTART = "Le RAID 1 utilise deux disques. Chacun commence par une partition UEFI, suivie des parts RAID.";

/** La place restante. Par défaut sous l’entête d’un disque ou d’un volume réuni. */
const Place = ({ bilan, classe = "border-b border-kumo-hairline px-4 py-2.5" }: { bilan: Bilan | null | undefined; classe?: string }) =>
  bilan ? <p className={cn("m-0 text-sm", classe, bilan.depasse ? "text-kumo-danger" : "text-kumo-subtle")}>{bilan.texte}</p> : null;

const Ajout = ({ onClick, children }: { onClick: () => void; children: ReactNode }) => (
  <div className="border-t border-kumo-hairline px-4 py-2"><Button size="sm" variant="ghost" icon={PlusIcon} className="-ml-2.5" onClick={onClick}>{children}</Button></div>
);

function ouEst(r: Recette, id: string): string {
  const d = r.disques.find((x) => x.partitions.some((p) => p.id === id));
  return d ? `${id} (${d.chemin})` : id;
}

export function resumeRecette(r: Recette): string {
  const parts = partitionsDe(r);
  const demarrage = parts.some((p) => p.format === "efi") ? "Pour les appareils en mode UEFI." : "Pour les appareils en mode BIOS.";
  const effaces = r.disques.filter((d) => d.effacement !== "aucun").map((d) => d.chemin);
  return `${r.disques.length > 1 ? `Utilise ${r.disques.map((d) => d.chemin).join(" et ")}` : `Utilise ${r.disques[0]?.chemin}`}, dont le contenu sera perdu. ${demarrage}${effaces.length > 0 ? ` ${effaces.join(" et ")} ${effaces.length > 1 ? "sont effacés" : "est effacé"} d’abord.` : ""}`;
}

function Repli({ titre, ouvertAuDepart = false, children }: { titre: string; ouvertAuDepart?: boolean; children: ReactNode }) {
  const [ouvert, setOuvert] = useState(ouvertAuDepart);
  return (
    <Collapsible.Root open={ouvert} onOpenChange={setOuvert}>
      <Collapsible.Trigger render={<Button variant="ghost" size="sm" className="-ml-2.5"><CaretRightIcon size={12} className={cn("transition-transform duration-200", ouvert && "rotate-90")} />{titre}</Button>} />
      <Collapsible.Panel><div className="flex flex-col gap-4 pt-3 pb-1">{children}</div></Collapsible.Panel>
    </Collapsible.Root>
  );
}

function Proposition({ titre, texte, action, surAction }: { titre: string; texte: string; action: string; surAction: () => void }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
      <div className="min-w-0 flex-1 basis-72"><div className="text-base font-medium">{titre}</div><div className="mt-0.5 text-sm text-pretty text-kumo-subtle">{texte}</div></div>
      <Button size="sm" variant="secondary" onClick={surAction}>{action}</Button>
    </div>
  );
}

/** Une ligne se lit d’un coup d’œil : à quoi elle sert, son format, sa taille. Elle s’ouvre d’un clic. */
function Lignes({ volumes, vide, ouvrir }: { volumes: Volume[]; vide: string; ouvrir: (rang: number) => void }) {
  if (volumes.length === 0) return <p className="m-0 px-4 py-4 text-base text-kumo-subtle">{vide}</p>;
  return (
    <ul className="m-0 list-none p-0">
      {volumes.map((v, i) => (
        <li key={i} className="border-t border-kumo-hairline first:border-t-0">
          <button type="button" onClick={() => ouvrir(i)} className="flex min-h-12 w-full cursor-pointer items-center gap-3 px-4 py-2 text-left hover:bg-kumo-tint focus-visible:ring-2 focus-visible:ring-kumo-brand focus-visible:outline-none focus-visible:ring-inset">
            <span className="min-w-0 flex-1 sm:flex sm:items-baseline sm:gap-3">
              <span className="block text-base font-medium sm:w-48 sm:shrink-0">{usage(v)}</span>
              <span className="block truncate text-sm text-kumo-subtle">{[v.id, avecDossier(v.format) ? v.montage || "sans dossier" : "", avecDossier(v.format) && v.format !== "efi" ? v.format : ""].filter(Boolean).join(" · ")}</span>
            </span>
            <span className="chiffres shrink-0 text-sm">{taille(v)}</span>
            <CaretRightIcon size={12} className="shrink-0 text-kumo-subtle" />
          </button>
        </li>
      ))}
    </ul>
  );
}

const usage = (v: Volume): string => {
  if (!avecDossier(v.format) || v.format === "efi") return { efi: "Démarrage UEFI", biosgrub: "Démarrage BIOS", swap: "Mémoire d’échange", "lvm-pv": "Part d’un volume réuni", "raid-member": "Part d’un groupe RAID" }[v.format as string] ?? v.format;
  return { "/": "Système", "/boot": "Lancement de Debian", "/home": "Dossiers personnels", "/srv": "Données", "/var": "Journaux et bases" }[v.montage] ?? "Fichiers";
};

/* ------------------------------------------------------------------- Fenêtres */

const remplacer = <T,>(liste: T[], rang: number, x: T): T[] => (rang < 0 ? [...liste, x] : liste.map((y, i) => (i === rang ? x : y)));
const retirer = <T,>(liste: T[], rang: number): T[] => liste.filter((_, i) => i !== rang);

function Fenetres({ r, ouverte, fermer, maj, reference, installation, kickstart, raid }: { r: Recette; ouverte: Ouverte | null; fermer: () => void; maj: (r: Recette) => void; reference: Reference["disks"]; installation: boolean; kickstart: boolean; raid: boolean }) {
  const finir = (suite: Recette) => { maj(suite); fermer(); };
  const disques = (n: number, d: DisqueRecette) => ({ ...r, disques: remplacer(r.disques, n, d) });
  /** Renommer une partition la renomme aussi là où elle sert ; la retirer l’en enlève. */
  const suivre = (suite: Recette, avant: string | undefined, apres: string | null): Recette => {
    const l = (ids: string[]) => ids.flatMap((id) => (id !== avant ? [id] : apres === null ? [] : [apres]));
    return { ...suite, groupes: suite.groupes.map((g) => ({ ...g, supports: l(g.supports) })), grappes: suite.grappes.map((g) => ({ ...g, membres: l(g.membres), secours: l(g.secours) })) };
  };
  let contenu: ReactNode = null;
  if (ouverte?.genre === "partition") {
    const d = r.disques[ouverte.disque]!;
    const v = d.partitions[ouverte.rang];
    contenu = <FenetreVolume v={v} neuf={volume({ id: libre(partitionsDe(r).map((p) => p.id), "part"), format: kickstart ? "xfs" : "ext4", montage: "/srv", reste: !d.partitions.some((p) => p.reste) })} partition kickstart={kickstart} raid={raid}
      valider={(x) => finir(suivre(disques(ouverte.disque, { ...d, partitions: remplacer(d.partitions, ouverte.rang, x) }), v?.id, x.id))}
      supprimer={() => finir(suivre(disques(ouverte.disque, { ...d, partitions: retirer(d.partitions, ouverte.rang) }), v?.id, null))} />;
  } else if (ouverte?.genre === "volume") {
    const g = r.groupes[ouverte.groupe]!;
    const avec = (volumes: Volume[]) => ({ ...r, groupes: remplacer(r.groupes, ouverte.groupe, { ...g, volumes }) });
    contenu = <FenetreVolume v={g.volumes[ouverte.rang]} neuf={volume({ id: libre(g.volumes.map((x) => x.id), "lv"), format: kickstart ? "xfs" : "ext4", montage: "/srv", reste: !g.volumes.some((x) => x.reste) })} partition={false} kickstart={kickstart} raid={raid}
      valider={(x) => finir(avec(remplacer(g.volumes, ouverte.rang, x)))} supprimer={() => finir(avec(retirer(g.volumes, ouverte.rang)))} />;
  } else if (ouverte?.genre === "disque") {
    const d = r.disques[ouverte.rang];
    contenu = <FenetreDisque d={d} seul={r.disques.length <= 1 && r.grappes.length === 0 && d !== undefined} reference={reference} installation={installation} valider={(x) => {
      const suite = disques(ouverte.rang, x);
      // Le moteur n’accepte un numéro de série imposé que pour une recette à un seul disque.
      finir(suite.disques.length > 1 ? { ...suite, disques: suite.disques.map((y) => ({ ...y, serie: "" })) } : suite);
    }}
      supprimer={() => finir((d?.partitions ?? []).reduce((s, p) => suivre(s, p.id, null), { ...r, disques: retirer(r.disques, ouverte.rang) }))} />;
  } else if (ouverte?.genre === "groupe") {
    const prises = r.groupes.filter((_, i) => i !== ouverte.rang).flatMap((g) => g.supports);
    const possibles = [...partitionsDe(r).filter((p) => p.format === "lvm-pv").map((p) => p.id), ...r.grappes.filter((g) => g.lvm).map((g) => g.nom)].filter((id) => !prises.includes(id));
    contenu = <FenetreGroupe g={r.groupes[ouverte.rang]} neuf={libre(r.groupes.map((g) => g.nom), "vg")} possibles={possibles} ou={(id) => ouEst(r, id)}
      valider={(g) => finir({ ...r, groupes: remplacer(r.groupes, ouverte.rang, g) })} supprimer={() => finir({ ...r, groupes: retirer(r.groupes, ouverte.rang) })} />;
  } else if (ouverte?.genre === "grappe") {
    const g = r.grappes[ouverte.rang];
    contenu = <FenetreGrappe g={g} neuf={libre(r.grappes.map((x) => x.nom), "md")} possibles={partitionsDe(r).filter((p) => p.format === "raid-member").map((p) => p.id)} ou={(id) => ouEst(r, id)} kickstart={kickstart}
      valider={(x) => finir(suivre({ ...r, grappes: remplacer(r.grappes, ouverte.rang, x) }, g?.nom, x.lvm ? x.nom : null))} supprimer={() => finir(suivre({ ...r, grappes: retirer(r.grappes, ouverte.rang) }, g?.nom, null))} />;
  }
  return <LayerDialog.Root open={contenu !== null} onOpenChange={(o) => !o && fermer()}>{contenu}</LayerDialog.Root>;
}

const Retirer = ({ existe, surClic, children }: { existe: boolean; surClic: () => void; children: ReactNode }) =>
  existe ? <Button size="sm" variant="secondary-destructive" className="self-start" onClick={surClic}>{children}</Button> : null;

function FenetreVolume({ v: depart, neuf, partition, kickstart, raid, valider, supprimer }: { v: Volume | undefined; neuf: Volume; partition: boolean; kickstart: boolean; raid: boolean; valider: (v: Volume) => void; supprimer: () => void }) {
  const [v, setV] = useState(depart ?? neuf);
  const [mo, setMo] = useState(v.taille ? String(v.taille) : "");
  const dossier = avecDossier(v.format);
  const formats = (Object.keys(FORMATS) as Format[])
    .filter((f) => partition || !["efi", "biosgrub", "lvm-pv", "raid-member"].includes(f))
    .filter((f) => !kickstart || (!["biosgrub", "ext2", "ext3"].includes(f) && (raid || f !== "raid-member")));
  const tailleOk = v.reste || (/^\d+$/.test(mo) && Number(mo) > 0);
  const pret = v.id.trim() !== "" && tailleOk && (!dossier || v.montage.startsWith("/")) && (!v.reserve || (/^\d+$/.test(v.reserve) && Number(v.reserve) <= 50));
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>{depart ? `${partition ? "Partition" : "Volume"} ${depart.id}` : partition ? "Ajouter une partition" : "Ajouter un volume"}</LayerDialog.Title>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Select label="Usage" className="w-full" value={v.format} items={Object.fromEntries(formats.map((f) => [f, FORMATS[f].nom]))} description={FORMATS[v.format].aide}
            onValueChange={(x) => { const f = x as Format; setV({ ...v, format: f, montage: f === "efi" ? "/boot/efi" : avecDossier(f) ? (v.montage === "/boot/efi" ? "/srv" : v.montage) : "", reste: f === "biosgrub" || f === "efi" ? false : v.reste }); if (f === "biosgrub") setMo("1"); if (f === "efi") setMo("512"); }} />
          {dossier && v.format !== "efi" && <Input label="Dossier" className="font-mono" value={v.montage} onChange={(e) => setV({ ...v, montage: e.target.value.trim() })} spellCheck={false} {...(v.montage.startsWith("/") ? { description: "/ pour le système, /boot pour son lancement, /srv pour des données." } : { error: "Un dossier commence par /. Exemple : /srv", "aria-invalid": true })} />}
          <Radio.Group legend="Taille" value={v.reste ? "reste" : "fixe"} onValueChange={(x) => setV({ ...v, reste: x === "reste" })}>
            <Radio.Item value="fixe" label="Une taille fixe" />
            <Radio.Item value="reste" label="Tout l’espace restant" disabled={v.format === "efi" || v.format === "biosgrub"} />
          </Radio.Group>
          {!v.reste && <Input label="Taille en Mo" inputMode="numeric" value={mo} onChange={(e) => setMo(e.target.value.trim())} {...(mo && !tailleOk ? { error: "Un nombre entier, plus grand que zéro.", "aria-invalid": true } : { description: tailleOk ? `Soit ${taille({ taille: Number(mo), reste: false })}.` : "1 Go fait 1 000 Mo." })} />}
          <Repli titre="Avancé">
            <Input label={partition ? "Identifiant" : "Nom du volume"} className="font-mono" value={v.id} onChange={(e) => setV({ ...v, id: e.target.value.trim() })} spellCheck={false} description={partition ? "Sert à la désigner dans un volume réuni ou un groupe RAID." : "Lettres sans accent, chiffres et tirets."} />
            {!kickstart && dossier && ["ext2", "ext3", "ext4"].includes(v.format) && <Input label="Espace réservé au système, en % (facultatif)" inputMode="numeric" value={v.reserve} onChange={(e) => setV({ ...v, reserve: e.target.value.trim() })} description="De 0 à 50. Évite un blocage quand le disque est plein." />}
            {dossier && !(kickstart && v.format === "efi") && <Input label="Options de montage (facultatif)" className="font-mono" placeholder="noatime nodev" value={v.options} onChange={(e) => setV({ ...v, options: e.target.value })} spellCheck={false} description="Séparées par des espaces." />}
          </Repli>
          <Retirer existe={depart !== undefined} surClic={supprimer}>{partition ? "Retirer cette partition" : "Retirer ce volume"}</Retirer>
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler">
        <LayerDialog.Action disabled={!pret} onClick={() => valider({ ...v, taille: v.reste ? 0 : Number(mo), reserve: dossier ? v.reserve : "", options: dossier ? v.options : "" })}>{depart ? "Appliquer" : "Ajouter"}</LayerDialog.Action>
      </LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

function FenetreDisque({ d, seul, reference, installation, valider, supprimer }: { d: DisqueRecette | undefined; seul: boolean; reference: Reference["disks"]; installation: boolean; valider: (d: DisqueRecette) => void; supprimer: () => void }) {
  const [v, setV] = useState<DisqueRecette>(d ?? { chemin: reference[0]?.path ?? "/dev/sdb", effacement: "aucun", serie: "", partitions: [] });
  const proposes = reference.map((x): [string, string] => [x.path, nomDisque(x)]);
  if (proposes.length > 0 && v.chemin && !proposes.some(([c]) => c === v.chemin)) proposes.push([v.chemin, `${v.chemin}, absent de cet appareil`]);
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>{d ? `Disque ${d.chemin}` : "Ajouter un disque"}</LayerDialog.Title>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          {proposes.length > 0 ? <Select label="Disque" className="w-full" value={v.chemin} onValueChange={(x) => setV({ ...v, chemin: String(x) })} items={Object.fromEntries(proposes)} description={installation ? "Les disques découverts sur cet appareil." : "Les disques de l’appareil de référence."} />
            : <Input label="Chemin du disque" className="font-mono" value={v.chemin} onChange={(e) => setV({ ...v, chemin: e.target.value.trim() })} spellCheck={false} description="/dev/sda pour le premier disque SATA, /dev/nvme0n1 pour le premier NVMe. L’inventaire d’un appareil l’indique." />}
          {!installation && <Select label="L’effacer avant d’installer" className="w-full" value={v.effacement} onValueChange={(x) => setV({ ...v, effacement: x as DisqueRecette["effacement"] })} items={EFFACEMENTS} description="Installer remplace déjà les partitions. À choisir seulement si une ancienne installation gêne." />}
          {seul && !installation && <Input label="Numéro de série exigé (facultatif)" className="font-mono" value={v.serie} onChange={(e) => setV({ ...v, serie: e.target.value.trim() })} spellCheck={false} description="L’installation s’arrête si l’appareil contient un autre disque. Le modèle ne sert alors qu’à un seul appareil." />}
          <Retirer existe={d !== undefined} surClic={supprimer}>{installation ? "Retirer ce disque" : "Retirer ce disque du modèle"}</Retirer>
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler"><LayerDialog.Action disabled={!v.chemin.startsWith("/dev/")} onClick={() => valider(v)}>{d ? "Appliquer" : "Ajouter"}</LayerDialog.Action></LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

function CasesParts({ legende, valeurs, possibles, ou, changer }: { legende: string; valeurs: string[]; possibles: string[]; ou: (id: string) => string; changer: (v: string[]) => void }) {
  return (
    <Checkbox.Group legend={legende} value={valeurs} allValues={possibles} onValueChange={changer}>
      {possibles.map((p) => <Checkbox.Item key={p} value={p} label={ou(p)} />)}
    </Checkbox.Group>
  );
}

function FenetreGroupe({ g, neuf, possibles, ou, valider, supprimer }: { g: Groupe | undefined; neuf: string; possibles: string[]; ou: (id: string) => string; valider: (g: Groupe) => void; supprimer: () => void }) {
  const [v, setV] = useState<Groupe>(g ?? { nom: neuf, supports: possibles, volumes: [] });
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>{g ? `Volume réuni « ${g.nom} »` : "Ajouter un volume réuni"}</LayerDialog.Title>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Input label="Nom" className="font-mono" value={v.nom} onChange={(e) => setV({ ...v, nom: e.target.value.trim() })} spellCheck={false} description="Lettres sans accent, chiffres et tirets." />
          {possibles.length > 0 ? <CasesParts legende="Partitions à réunir" valeurs={v.supports} possibles={possibles} ou={ou} changer={(supports) => setV({ ...v, supports })} />
            : <Banner size="sm" title="Aucune partition libre. Donnez d’abord l’usage « Part d’un volume réuni » à une partition." />}
          <Retirer existe={g !== undefined} surClic={supprimer}>Retirer ce volume réuni</Retirer>
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler"><LayerDialog.Action disabled={!v.nom || v.supports.length === 0} onClick={() => valider(v)}>{g ? "Appliquer" : "Ajouter"}</LayerDialog.Action></LayerDialog.Actions>
    </LayerDialog.Content>
  );
}

function FenetreGrappe({ g, neuf, possibles, ou, kickstart, valider, supprimer }: { g: Grappe | undefined; neuf: string; possibles: string[]; ou: (id: string) => string; kickstart: boolean; valider: (g: Grappe) => void; supprimer: () => void }) {
  const [v, setV] = useState<Grappe>(g ?? { nom: neuf, niveau: 1, membres: possibles, secours: [], lvm: true });
  return (
    <LayerDialog.Content closeLabel="Fermer">
      <LayerDialog.Title>{g ? `Groupe RAID « ${g.nom} »` : "Ajouter un groupe RAID"}</LayerDialog.Title>
      <LayerDialog.Description>{kickstart ? RAID_KICKSTART : RAID_A_INSTALLER}</LayerDialog.Description>
      <LayerDialog.Body>
        <div className="flex flex-col gap-5">
          <Input label="Nom" className="font-mono" value={v.nom} onChange={(e) => setV({ ...v, nom: e.target.value.trim() })} spellCheck={false} />
          {!kickstart && <Select label="Protection" className="w-full" value={String(v.niveau)} onValueChange={(x) => setV({ ...v, niveau: Number(x), ...(x === "0" ? { secours: [] } : {}) })} items={NIVEAUX} />}
          {possibles.length > 0 ? (
            <>
              <CasesParts legende="Partitions du groupe" valeurs={v.membres} possibles={possibles} ou={ou} changer={(membres) => setV({ ...v, membres, secours: v.secours.filter((s) => !membres.includes(s)) })} />
              {!kickstart && v.niveau !== 0 && possibles.some((p) => !v.membres.includes(p)) && <CasesParts legende="En réserve, si un disque tombe en panne" valeurs={v.secours} possibles={possibles.filter((p) => !v.membres.includes(p))} ou={ou} changer={(secours) => setV({ ...v, secours })} />}
            </>
          ) : <Banner size="sm" title="Aucune partition libre. Donnez d’abord l’usage « Part d’un groupe RAID » à des partitions." />}
          <Checkbox label="S’en servir dans un volume réuni" checked={v.lvm} onCheckedChange={(x) => setV({ ...v, lvm: Boolean(x) })} />
          <Retirer existe={g !== undefined} surClic={supprimer}>Retirer ce groupe RAID</Retirer>
        </div>
      </LayerDialog.Body>
      <LayerDialog.Actions dismissLabel="Annuler"><LayerDialog.Action disabled={!v.nom || v.membres.length === 0} onClick={() => valider(v)}>{g ? "Appliquer" : "Ajouter"}</LayerDialog.Action></LayerDialog.Actions>
    </LayerDialog.Content>
  );
}
