/**
 * Ce que contient un modèle Debian au-delà de l'essentiel : disques, cartes réseau, réglages de l'installateur.
 * Les refus reprennent ceux du moteur (`preset_import/validation.rs`, `preseed/partition.rs`), en plus clair.
 */
import type { Appareil, Modele } from "./donnees.ts";

/* -------------------------------------------------------------------- Disques */

export type Format = "ext4" | "ext3" | "ext2" | "xfs" | "swap" | "efi" | "biosgrub" | "lvm-pv" | "raid-member";

export interface Volume {
  /** Identifiant d'une partition, ou nom d'un volume. */
  id: string;
  format: Format;
  montage: string;
  /** En Mo, comme le moteur. */
  taille: number;
  reste: boolean;
  reserve: string;
  options: string;
}

export interface DisqueRecette {
  chemin: string;
  effacement: "aucun" | "partial" | "full";
  serie: string;
  partitions: Volume[];
}

export interface Groupe { nom: string; supports: string[]; volumes: Volume[] }
export interface Grappe { nom: string; niveau: number; membres: string[]; secours: string[]; lvm: boolean }
export interface Recette { disques: DisqueRecette[]; groupes: Groupe[]; grappes: Grappe[] }

export const FORMATS: Record<Format, { nom: string; aide: string }> = {
  ext4: { nom: "Fichiers (ext4)", aide: "Le format habituel de Debian." },
  xfs: { nom: "Fichiers (XFS)", aide: "Adapté aux très gros fichiers." },
  ext3: { nom: "Fichiers (ext3)", aide: "Ancien format." },
  ext2: { nom: "Fichiers (ext2)", aide: "Ancien format, sans journal." },
  swap: { nom: "Mémoire d’échange", aide: "Prend le relais quand la mémoire vive est pleine." },
  efi: { nom: "Démarrage UEFI (EFI)", aide: "Demandée par les appareils récents. Montée sur /boot/efi." },
  biosgrub: { nom: "Démarrage BIOS", aide: "Pour les anciens appareils. Première du disque, 4 Mo au plus." },
  "lvm-pv": { nom: "Part d’un volume réuni (LVM)", aide: "Se partage ensuite en volumes, plus bas." },
  "raid-member": { nom: "Part d’un groupe RAID", aide: "RAID répartit les données sur plusieurs disques. Le groupe se règle plus bas." },
};

/** Les formats qui portent des fichiers : eux seuls ont un dossier, une réserve et des options. */
export const avecDossier = (f: Format) => ["ext4", "ext3", "ext2", "xfs", "efi"].includes(f);
export const NIVEAUX: Record<string, string> = {
  1: "RAID 1 : copie identique sur chaque disque", 0: "RAID 0 : disques additionnés, sans protection",
  5: "RAID 5 : supporte la perte d’un disque", 6: "RAID 6 : supporte la perte de deux disques", 10: "RAID 10 : copies additionnées",
};
const MINIMUM: Record<number, number> = { 0: 2, 1: 2, 5: 3, 6: 4, 10: 4 };

export const taille = (v: Pick<Volume, "taille" | "reste">): string =>
  v.reste ? "Tout l’espace restant" : v.taille >= 1000 ? `${(v.taille / 1000).toLocaleString("fr-FR", { maximumFractionDigits: 1 })} Go` : `${v.taille} Mo`;

export const volume = (v: Partial<Volume> & Pick<Volume, "id">): Volume => ({ format: "ext4", montage: "", taille: 0, reste: false, reserve: "", options: "", ...v });
const efi = volume({ id: "part1", format: "efi", montage: "/boot/efi", taille: 512 });
const boot = volume({ id: "part2", montage: "/boot", taille: 1000 });
const disque = (d: Partial<DisqueRecette> & Pick<DisqueRecette, "chemin" | "partitions">): DisqueRecette => ({ effacement: "aucun", serie: "", ...d });

/** Des points de départ que le moteur accepte tels quels : personne ne commence par une page vide. */
export const DEPARTS: Record<string, { nom: string; recette: Recette }> = {
  simple: {
    nom: "Un disque, partitions simples",
    recette: { grappes: [], groupes: [], disques: [disque({ chemin: "/dev/sda", partitions: [efi, boot, volume({ id: "part3", format: "swap", taille: 4000 }), volume({ id: "part4", montage: "/", reste: true })] })] },
  },
  lvm: {
    nom: "Un disque, volumes redimensionnables (LVM)",
    recette: {
      grappes: [], disques: [disque({ chemin: "/dev/sda", partitions: [efi, boot, volume({ id: "part3", format: "lvm-pv", reste: true })] })],
      groupes: [{ nom: "vg1", supports: ["part3"], volumes: [volume({ id: "racine", montage: "/", taille: 40000 }), volume({ id: "echange", format: "swap", taille: 4000 }), volume({ id: "donnees", montage: "/srv", reste: true })] }],
    },
  },
  plusieurs: {
    nom: "Deux disques réunis pour les données (LVM)",
    recette: {
      grappes: [],
      disques: [
        disque({ chemin: "/dev/sda", partitions: [efi, boot, volume({ id: "part3", format: "lvm-pv", reste: true })] }),
        disque({ chemin: "/dev/sdb", effacement: "partial", partitions: [volume({ id: "part4", format: "lvm-pv", reste: true })] }),
      ],
      groupes: [{ nom: "vg1", supports: ["part3", "part4"], volumes: [volume({ id: "racine", montage: "/", taille: 60000 }), volume({ id: "echange", format: "swap", taille: 8000 }), volume({ id: "donnees", montage: "/srv", reste: true })] }],
    },
  },
};

const CHEMIN = /^\/dev\/((sd|hd|vd|xvd)[a-z]+|mmcblk\d+|nvme\d+n\d+)$/;
const NOM = /^[a-z0-9_][a-z0-9_-]{0,126}$/i;
const double = (l: string[]) => l.find((x, i) => l.indexOf(x) !== i);
export const partitionsDe = (r: Recette) => r.disques.flatMap((d) => d.partitions);
export const libre = (pris: string[], prefixe: string) => { let i = 1; while (pris.includes(`${prefixe}${i}`)) i += 1; return `${prefixe}${i}`; };

/** Ce qui empêche d'enregistrer. Le moteur ne donne que le premier refus ; l'écran les donne tous. */
export function refusRecette(r: Recette, reference?: Appareil): string[] {
  const refus: string[] = [];
  const chemins = r.disques.map((d) => d.chemin);
  if (r.disques.length === 0) refus.push("Ajoutez au moins un disque.");
  for (const d of r.disques) {
    if (!CHEMIN.test(d.chemin)) refus.push(`« ${d.chemin || "Disque sans chemin"} » n’est pas un disque entier. Exemple : /dev/sda`);
    else if (reference && !reference.disques.some((x) => x.chemin === d.chemin)) refus.push(`${d.chemin} n’existe pas sur l’appareil de référence.`);
    if (d.partitions.length === 0) refus.push(`${d.chemin} n’a aucune partition.`);
    if (d.partitions.filter((p) => p.reste).length > 1) refus.push(`Sur ${d.chemin}, une seule partition peut prendre l’espace restant.`);
    d.partitions.forEach((p, i) => { if (p.format === "biosgrub" && (i > 0 || p.reste || p.taille > 4)) refus.push("La partition de démarrage BIOS doit être la première du disque et faire 4 Mo au plus."); });
  }
  if (double(chemins)) refus.push(`${double(chemins)} est présent deux fois.`);
  const parts = partitionsDe(r);
  const idDouble = double(parts.map((p) => p.id));
  if (idDouble) refus.push(`Deux partitions portent l’identifiant « ${idDouble} ».`);
  const tous = [...parts, ...r.groupes.flatMap((g) => g.volumes)];
  for (const v of tous) {
    if (!v.reste && v.taille <= 0) refus.push(`Donnez une taille à « ${v.id} ».`);
    if (avecDossier(v.format) && !v.montage.startsWith("/")) refus.push(`Donnez un dossier à « ${v.id} ». Exemple : /srv`);
  }
  const montageDouble = double(tous.filter((v) => avecDossier(v.format) && v.montage).map((v) => v.montage));
  if (montageDouble) refus.push(`Le dossier ${montageDouble} est utilisé deux fois.`);
  if (!parts.some((p) => p.montage === "/boot")) refus.push("Il manque une partition pour /boot, directement sur un disque.");
  if (!tous.some((v) => v.montage === "/")) refus.push("Il manque la racine du système, montée sur /.");
  for (const g of r.groupes) {
    if (g.supports.length === 0) refus.push(`Le volume réuni « ${g.nom} » n’utilise aucune partition.`);
    if (g.volumes.filter((v) => v.reste).length > 1) refus.push(`Dans « ${g.nom} », un seul volume peut prendre l’espace restant.`);
  }
  const reunies = [...parts.filter((p) => p.format === "lvm-pv").map((p) => p.id), ...r.grappes.filter((g) => g.lvm).map((g) => g.nom)];
  const servies = r.groupes.flatMap((g) => g.supports);
  for (const p of reunies) if (!servies.includes(p)) refus.push(`« ${p} » n’appartient à aucun volume réuni.`);
  if (double(servies)) refus.push(`« ${double(servies)} » appartient à deux volumes réunis.`);
  const enRaid = r.grappes.flatMap((g) => [...g.membres, ...g.secours]);
  for (const g of r.grappes) if (g.membres.length < (MINIMUM[g.niveau] ?? 2)) refus.push(`« ${g.nom} » demande au moins ${MINIMUM[g.niveau] ?? 2} parts.`);
  for (const p of parts) if (p.format === "raid-member" && !enRaid.includes(p.id)) refus.push(`« ${p.id} » n’appartient à aucun groupe RAID.`);
  if (double(enRaid)) refus.push(`« ${double(enRaid)} » sert deux fois dans les groupes RAID.`);
  return [...new Set(refus)];
}

/** Recettes que le moteur enregistre, puis refuse au moment de préparer l'installation. */
export function refusInstallation(r: Recette): string[] {
  const refus: string[] = [];
  const parts = partitionsDe(r);
  if (r.grappes.length > 0) refus.push("TWT Deploy garde les groupes RAID dans le modèle, mais ne sait pas encore les installer.");
  else if (r.disques.length > 1 && (r.groupes.length === 0 || r.disques.slice(1).some((d) => d.partitions.some((p) => p.format !== "lvm-pv")))) refus.push("Avec plusieurs disques, tout ce qui suit le premier doit servir à un volume réuni (LVM).");
  if (parts.some((p) => p.format === "efi") && parts.some((p) => p.format === "biosgrub")) refus.push("Choisissez un seul démarrage : UEFI ou BIOS.");
  if (parts.some((p) => p.format === "efi" && p.reste)) refus.push("La partition de démarrage UEFI demande une taille fixe.");
  if (r.groupes.some((g) => g.volumes.length === 0)) refus.push("Un volume réuni est vide : ajoutez-y au moins un volume.");
  if ([...parts, ...r.groupes.flatMap((g) => g.volumes)].some((v) => avecDossier(v.format) && !/^\/[a-z0-9/_.-]*$/i.test(v.montage))) refus.push("Un dossier contient un caractère refusé. Lettres sans accent, chiffres, points et tirets seulement.");
  if (r.groupes.some((g) => !NOM.test(g.nom) || g.volumes.some((v) => !NOM.test(v.id)))) refus.push("Un nom de volume contient un caractère refusé.");
  return refus;
}

/* --------------------------------------------------------------------- Réseau */

export interface CarteReseau {
  mac: string;
  mode: "dhcp" | "static" | "disabled";
  ip: string; prefixe: string; passerelle: string; dns: string;
  vlan: string;
  /** Nom du groupe de cartes réunies, vide si la carte reste seule. */
  groupe: string;
  porteuse: boolean;
  repartition: string;
}

export const carteReseau = (c: Partial<CarteReseau> = {}): CarteReseau => ({ mac: "", mode: "dhcp", ip: "", prefixe: "24", passerelle: "", dns: "", vlan: "", groupe: "", porteuse: false, repartition: "active-backup", ...c });

export const REPARTITIONS: Record<string, string> = {
  "active-backup": "Une carte de secours (conseillé)", "802.3ad": "Débit partagé, avec un commutateur LACP (802.3ad)", "balance-rr": "À tour de rôle (balance-rr)",
  "balance-xor": "Selon le destinataire (balance-xor)", broadcast: "Envoi sur toutes les cartes (broadcast)", "balance-tlb": "Envoi équilibré (balance-tlb)", "balance-alb": "Envoi et réception équilibrés (balance-alb)",
};

const IPV4 = /^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/;
const MAC = /^([0-9a-f]{2}:){5}[0-9a-f]{2}$/;
const nombre = (ip: string) => ip.split(".").reduce((n, o) => n * 256 + Number(o), 0);

/** Une adresse fixe est complète ou refusée : le moteur veut la passerelle et le DNS. */
export function refusAdresse(c: Pick<CarteReseau, "ip" | "prefixe" | "passerelle" | "dns">): Partial<Record<"ip" | "prefixe" | "passerelle" | "dns", string>> {
  const p = Number(c.prefixe);
  const prefixeOk = /^\d+$/.test(c.prefixe) && p >= 1 && p <= 32;
  const bloc = 2 ** (32 - p);
  const dns = c.dns.split(/[\s,]+/).filter(Boolean);
  return {
    ...(IPV4.test(c.ip) ? {} : { ip: "Exemple : 192.0.2.40" }),
    ...(prefixeOk ? {} : { prefixe: "De 1 à 32." }),
    ...(!IPV4.test(c.passerelle) ? { passerelle: "Exemple : 192.0.2.1" } : c.passerelle === c.ip ? { passerelle: "Différente de l’adresse de l’appareil." }
      : prefixeOk && IPV4.test(c.ip) && Math.floor(nombre(c.ip) / bloc) !== Math.floor(nombre(c.passerelle) / bloc) ? { passerelle: "Elle doit être dans le même réseau que l’adresse." } : {}),
    ...(dns.length > 0 && dns.every((d) => IPV4.test(d)) ? {} : { dns: "Au moins une adresse. Exemple : 192.0.2.1" }),
  };
}

export function refusCartes(cartes: CarteReseau[], principale: number): string[] {
  const refus: string[] = [];
  const nom = (c: CarteReseau, i: number) => c.mac || `Carte ${i + 1}`;
  cartes.forEach((c, i) => {
    const role = i === principale;
    if (c.mac && !MAC.test(c.mac)) refus.push(`${nom(c, i)} : adresse MAC incorrecte. Exemple : 02:00:00:00:00:01`);
    if (!c.mac && (c.groupe || (!role && c.mode !== "disabled"))) refus.push(`${nom(c, i)} : indiquez son adresse MAC.`);
    if (role && c.mode === "disabled") refus.push("La carte de démarrage ne peut pas être désactivée.");
    if (c.mode === "static" && Object.keys(refusAdresse(c)).length > 0) refus.push(`${nom(c, i)} : adresse fixe incomplète.`);
    if (c.vlan && (role || c.groupe)) refus.push(`${nom(c, i)} : un réseau virtuel (VLAN) est impossible sur la carte de démarrage ou sur une carte réunie.`);
    if (c.vlan && !(/^\d+$/.test(c.vlan) && Number(c.vlan) >= 1 && Number(c.vlan) <= 4094)) refus.push(`${nom(c, i)} : le numéro de VLAN va de 1 à 4094.`);
    if (c.groupe && !/^[a-z][a-z0-9_-]{0,14}$/i.test(c.groupe)) refus.push(`« ${c.groupe} » : 15 caractères au plus, en commençant par une lettre.`);
  });
  const macDouble = double(cartes.map((c) => c.mac).filter(Boolean));
  if (macDouble) refus.push(`${macDouble} est présente deux fois.`);
  for (const g of new Set(cartes.map((c) => c.groupe).filter(Boolean))) {
    const membres = cartes.filter((c) => c.groupe === g);
    if (membres.length < 2) refus.push(`« ${g} » demande au moins deux cartes.`);
    if (membres.filter((c) => c.porteuse).length !== 1) refus.push(`Dans « ${g} », une carte, et une seule, porte l’adresse.`);
    else if (membres.some((c) => c.porteuse && c.mode === "disabled")) refus.push(`Dans « ${g} », la carte qui porte l’adresse est désactivée.`);
  }
  return refus;
}

/* ------------------------------------------------------ Réglages de l'installateur */

export interface Champ {
  cle: string;
  libelle: string;
  type: "texte" | "long" | "oui-non" | "choix";
  /** Ce qui s'applique si le champ reste vide. */
  defaut: string;
  aide?: string;
  choix?: Record<string, string>;
}
export interface Bloc { titre: string; texte?: string; champs: Champ[] }

export const BLOCS: Record<"langue" | "logiciels" | "demarrage", Bloc[]> = {
  langue: [
    {
      titre: "Langue et clavier", champs: [
        { cle: "locale", libelle: "Langue et formats du système", type: "texte", defaut: "fr_FR.UTF-8", aide: "Un code de langue et de pays, comme en_US.UTF-8." },
        { cle: "keymap", libelle: "Clavier", type: "texte", defaut: "fr(latin9)", aide: "us pour un clavier américain, be pour un clavier belge." },
        { cle: "language", libelle: "Langue de l’installateur", type: "texte", defaut: "déduite de la langue du système" },
        { cle: "country", libelle: "Pays", type: "texte", defaut: "déduit de la langue du système" },
        { cle: "supported_locales", libelle: "Autres langues à préparer", type: "texte", defaut: "aucune", aide: "Séparées par des espaces." },
        { cle: "keymap_toggle", libelle: "Raccourci pour changer de clavier", type: "texte", defaut: "choix de l’installateur" },
        { cle: "console_ask_detect", libelle: "Demander à reconnaître le clavier", type: "oui-non", defaut: "choix de l’installateur" },
      ],
    },
    {
      titre: "Heure", champs: [
        { cle: "zone", libelle: "Fuseau horaire", type: "texte", defaut: "Europe/Paris", aide: "Continent et ville, comme America/Montreal, ou UTC." },
        { cle: "ntp", libelle: "Mettre l’heure à jour par le réseau (NTP)", type: "oui-non", defaut: "oui" },
        { cle: "ntp_server", libelle: "Serveur d’heure", type: "texte", defaut: "choix de l’installateur" },
        { cle: "utc", libelle: "L’horloge de l’appareil est en temps universel (UTC)", type: "oui-non", defaut: "oui", aide: "Non seulement si l’appareil démarre aussi Windows." },
      ],
    },
  ],
  logiciels: [
    {
      titre: "Paquets et mises à jour", texte: "Un paquet est un logiciel fourni par Debian.", champs: [
        { cle: "pkgsel_include", libelle: "Paquets à installer", type: "long", defaut: "sudo openssh-server python3 ca-certificates curl", aide: "Votre liste remplace celle d’origine. Séparez les noms par des espaces." },
        { cle: "tasksel", libelle: "Ensembles de logiciels", type: "texte", defaut: "ssh-server standard" },
        { cle: "install_recommends", libelle: "Ajouter les paquets recommandés", type: "oui-non", defaut: "non" },
        { cle: "upgrade", libelle: "Mise à jour pendant l’installation", type: "choix", defaut: "complète", choix: { none: "Aucune", "safe-upgrade": "Simple", "full-upgrade": "Complète" } },
        { cle: "update_policy", libelle: "Mises à jour automatiques ensuite", type: "choix", defaut: "choix de l’installateur", choix: { none: "Désactivées", "unattended-upgrades": "Correctifs de sécurité (unattended-upgrades)", landscape: "Landscape" } },
        { cle: "popcon", libelle: "Envoyer des statistiques d’usage à Debian", type: "oui-non", defaut: "non" },
      ],
    },
    {
      titre: "Serveur de téléchargement", texte: "Le miroir d’où Debian prend ses paquets pendant l’installation, puis pour ses mises à jour.", champs: [
        { cle: "hostname", libelle: "Adresse du miroir", type: "texte", defaut: "deb.debian.org", aide: "Le nom seul, sans http ni dossier." },
        { cle: "directory", libelle: "Dossier du miroir", type: "texte", defaut: "/debian" },
        { cle: "proxy", libelle: "Passer par un proxy", type: "texte", defaut: "aucun", aide: "Exemple : http://proxy.example.com:3128" },
        { cle: "mirror_country", libelle: "Pays du miroir", type: "texte", defaut: "manual, pour utiliser l’adresse ci-dessus" },
      ],
    },
    {
      titre: "Dépôts et pilotes", texte: "Un dépôt est un catalogue de paquets. Certains contiennent des logiciels non libres, dont des pilotes.", champs: [
        { cle: "non_free_firmware", libelle: "Pilotes non libres (non-free-firmware)", type: "oui-non", defaut: "oui", aide: "Nécessaires à beaucoup de cartes réseau et Wi-Fi." },
        { cle: "hw_detect_load_firmware", libelle: "Charger les pilotes reconnus", type: "oui-non", defaut: "oui" },
        { cle: "contrib", libelle: "Dépôt contrib", type: "oui-non", defaut: "oui" },
        { cle: "non_free", libelle: "Dépôt non-free", type: "oui-non", defaut: "non" },
        { cle: "services_select", libelle: "Dépôts complémentaires", type: "texte", defaut: "choix de l’installateur", aide: "Exemple : security, updates" },
        { cle: "disable_services", libelle: "Couper les dépôts complémentaires", type: "oui-non", defaut: "non", aide: "Debian ne recevrait plus ses correctifs de sécurité." },
        { cle: "security_host", libelle: "Adresse du dépôt de sécurité", type: "texte", defaut: "choix de l’installateur" },
      ],
    },
  ],
  demarrage: [
    {
      titre: "Programme de démarrage (GRUB)", texte: "GRUB est le petit programme qui lance Debian quand l’appareil s’allume.", champs: [
        { cle: "bootdev", libelle: "Disque où l’installer", type: "texte", defaut: "le disque choisi par l’installateur", aide: "Exemple : /dev/sda" },
        { cle: "only_debian", libelle: "L’installer quand Debian est seul", type: "oui-non", defaut: "oui" },
        { cle: "with_other_os", libelle: "L’installer aussi à côté d’un autre système", type: "oui-non", defaut: "non" },
      ],
    },
    {
      titre: "À la fin", champs: [
        { cle: "reboot", libelle: "Une fois l’installation terminée", type: "choix", defaut: "redémarrer", choix: { note: "Redémarrer", prompt: "Afficher un message, puis redémarrer", none: "Arrêter l’appareil" } },
        { cle: "eject_cdrom", libelle: "Éjecter le disque d’installation", type: "oui-non", defaut: "choix de l’installateur" },
        { cle: "remote_pubkey_urls", libelle: "Clés SSH à récupérer en ligne", type: "long", defaut: "aucune", aide: "Une adresse HTTPS par ligne, 16 au plus, suivie d’un nom si vous voulez." },
      ],
    },
  ],
};

/* -------------------------------------------------------------------- Le modèle */

export interface ReglagesModele {
  description: string;
  versionPrecise: string;
  hote: string;
  domaine: string;
  nomComplet: string;
  groupes: string;
  root: boolean;
  cles: string;
  reseau: "dhcp" | "fixe" | "cartes";
  fixe: Pick<CarteReseau, "ip" | "prefixe" | "passerelle" | "dns">;
  cartes: CarteReseau[];
  principale: number;
  recette: Recette | null;
  /** Appareil dont l'inventaire propose les disques et les cartes. */
  reference: string;
  options: Record<string, string>;
  playbook: string;
  variables: string;
}

const ORIGINE: ReglagesModele = {
  description: "", versionPrecise: "", hote: "", domaine: "", nomComplet: "", groupes: "sudo", root: false, cles: "", reseau: "dhcp",
  fixe: { ip: "", prefixe: "24", passerelle: "", dns: "" }, cartes: [], principale: 0, recette: null, reference: "", options: {}, playbook: "", variables: "",
};

const EXEMPLES: Record<string, Partial<ReglagesModele>> = {
  standard: { description: "Le point de départ de nos serveurs.", cles: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEXEMPLEFICTIF atelier@example.com" },
  "plusieurs-disques": {
    recette: DEPARTS.plusieurs!.recette, reseau: "cartes", cartes: [
      carteReseau({ mode: "static", ip: "192.0.2.40", passerelle: "192.0.2.1", dns: "192.0.2.1" }),
      carteReseau({ mac: "02:00:00:00:00:42", mode: "disabled" }),
    ],
    options: { zone: "Europe/Brussels", keymap: "be", upgrade: "safe-upgrade" },
  },
};

export const reglagesDe = (m: Modele): ReglagesModele => m.reglages ?? { ...ORIGINE, ...EXEMPLES[m.id] };

export const nombreModifies = (section: keyof typeof BLOCS, options: Record<string, string>) => BLOCS[section].flatMap((b) => b.champs).filter((c) => options[c.cle]).length;

/** Les quatre plans tels que le moteur les garde. */
export function enJson(r: ReglagesModele): Record<"partition_recipe" | "network_plan" | "disk_constraints" | "wipe_plan", object | null> {
  const volumeJson = (v: Volume) => ({
    fs: v.format, ...(v.montage ? { mount: v.montage } : {}), ...(v.reste ? { fill: true } : { size_mb: v.taille }),
    ...(v.reserve ? { reserved_pct: Number(v.reserve) } : {}), ...(v.options ? { mount_options: v.options.split(/[\s,]+/).filter(Boolean) } : {}),
  });
  const { recette } = r;
  const objet = (paires: [string, string][]) => (paires.length > 0 ? Object.fromEntries(paires) : null);
  return {
    partition_recipe: recette && {
      target_disks: recette.disques.map((d) => d.chemin),
      disks: recette.disques.map((d) => ({ path: d.chemin, partitions: d.partitions.map((p) => ({ id: p.id, ...volumeJson(p) })) })),
      raid_arrays: recette.grappes.map((g) => ({ name: g.nom, level: g.niveau, members: g.membres, spares: g.secours, is_pv: g.lvm })),
      vgs: recette.groupes.map((g) => ({ name: g.nom, pvs: g.supports })),
      logical_volumes: recette.groupes.flatMap((g) => g.volumes.map((v) => ({ vg: g.nom, name: v.id, ...volumeJson(v) }))),
    },
    network_plan: r.reseau === "cartes" ? {
      primary: r.principale,
      interfaces: r.cartes.map((c, index) => ({
        index, match_by: c.mac ? "mac" : "primary", mode: c.mode, ...(c.mac ? { match: { mac: c.mac } } : {}),
        ...(c.mode === "static" ? { static: { ip: c.ip, cidr: Number(c.prefixe), gateway: c.passerelle, dns: c.dns.split(/[\s,]+/).filter(Boolean) } } : {}),
        ...(c.vlan ? { vlan: { id: Number(c.vlan) } } : {}),
        ...(c.groupe ? { bond: { name: c.groupe, role: c.porteuse ? "master" : "slave", ...(c.porteuse ? { mode: c.repartition } : {}) } } : {}),
      })),
    } : null,
    disk_constraints: recette && objet(recette.disques.filter((d) => d.serie).map((d) => [d.chemin, d.serie])),
    wipe_plan: recette && objet(recette.disques.filter((d) => d.effacement !== "aucun").map((d) => [d.chemin, d.effacement])),
  };
}

/** Relit un plan collé en JSON. Ce que l'éditeur ne connaît pas n'est pas gardé. */
export function depuisJson(cle: keyof ReturnType<typeof enJson>, plan: Record<string, unknown> | null, r: ReglagesModele): Partial<ReglagesModele> {
  type Brut = Record<string, any>;
  const liste = (x: unknown): Brut[] => (Array.isArray(x) ? x.filter((y) => y && typeof y === "object") : []);
  const textes = (x: unknown): string[] => (Array.isArray(x) ? x.map(String) : []);
  const lireVolume = (v: Brut, id: unknown) => volume({
    id: String(id ?? ""), format: v.fs in FORMATS ? v.fs : "ext4", montage: String(v.mount ?? ""), taille: Number(v.size_mb) || 0, reste: Boolean(v.fill),
    reserve: v.reserved_pct == null ? "" : String(v.reserved_pct), options: textes(v.mount_options).join(" "),
  });
  if (cle === "partition_recipe") {
    if (!plan) return { recette: null };
    return {
      recette: {
        disques: liste(plan.disks).map((d) => {
          const avant = r.recette?.disques.find((x) => x.chemin === d.path);
          return disque({ chemin: String(d.path ?? ""), effacement: avant?.effacement ?? "aucun", serie: avant?.serie ?? "", partitions: liste(d.partitions).map((p) => lireVolume(p, p.id)) });
        }),
        groupes: liste(plan.vgs).map((g) => ({ nom: String(g.name ?? ""), supports: textes(g.pvs), volumes: liste(plan.logical_volumes).filter((v) => v.vg === g.name).map((v) => lireVolume(v, v.name)) })),
        grappes: liste(plan.raid_arrays).map((g) => ({ nom: String(g.name ?? ""), niveau: Number(g.level), membres: textes(g.members), secours: textes(g.spares), lvm: Boolean(g.is_pv) })),
      },
    };
  }
  if (cle === "network_plan") {
    if (!plan) return { reseau: "dhcp", cartes: [] };
    return {
      reseau: "cartes", principale: Number(plan.primary) || 0,
      cartes: liste(plan.interfaces).map((c) => carteReseau({
        mac: String(c.match?.mac ?? "").toLowerCase(), mode: ["static", "disabled"].includes(c.mode) ? c.mode : "dhcp", ip: String(c.static?.ip ?? ""), prefixe: String(c.static?.cidr ?? "24"),
        passerelle: String(c.static?.gateway ?? ""), dns: textes(c.static?.dns).join(" "), vlan: c.vlan?.id ? String(c.vlan.id) : "", groupe: String(c.bond?.name ?? ""), porteuse: c.bond?.role === "master", repartition: String(c.bond?.mode ?? "active-backup"),
      })),
    };
  }
  if (!r.recette) return {};
  return {
    recette: {
      ...r.recette, disques: r.recette.disques.map((d) => (cle === "disk_constraints" ? { ...d, serie: String(plan?.[d.chemin] ?? "") }
        : { ...d, effacement: plan?.[d.chemin] === "partial" || plan?.[d.chemin] === "full" ? plan[d.chemin] as "partial" | "full" : "aucun" })),
    },
  };
}
