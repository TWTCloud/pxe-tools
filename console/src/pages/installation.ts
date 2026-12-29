/**
 * Les règles de l’assistant d’installation, à part de l’écran. Le moteur reste juge : ces règles évitent
 * seulement d’envoyer une demande qu’il refuserait à coup sûr.
 */
import { ErreurApi } from "../api/client.ts";
import type { DemandeInstallation, DisqueAppareil, Famille, GroupeReglages, ImageDebian, ImageLinux, InstallationDebian, ModeAnsible, ModeleDebian, ModeleLinux, ModeleWindows, OptionsInstallation } from "../api/types.ts";
import { estProxmox, famille, utiliseKickstart } from "../systemes.ts";

export type Etape = "systeme" | "disque" | "reglages" | "applications" | "verification";

export type Systeme =
  | { cle: string; type: "debian"; famille: "debian"; nom: string; image: ImageDebian }
  | { cle: string; type: "linux"; famille: Famille; nom: string; image: ImageLinux }
  | { cle: string; type: "windows"; famille: "windows"; nom: string; modeles: ModeleWindows[] };

export function proposeAnsible(systeme: Systeme): boolean {
  return systeme.type !== "linux"
    || systeme.image.supports_ansible === true;
}

export function systemesDe({ debian, linux, windows }: OptionsInstallation): Systeme[] {
  const editions = new Map<string, ModeleWindows[]>();
  for (const modele of windows?.models ?? []) editions.set(modele.label, [...(editions.get(modele.label) ?? []), modele]);
  return [
    ...debian.images.map((image): Systeme => ({ cle: `debian-${image.id}`, type: "debian", famille: "debian", nom: `Debian ${image.version}`, image })),
    ...(linux?.images ?? []).map((image): Systeme => ({ cle: `linux-${image.id}`, type: "linux", famille: image.family, nom: `${famille(image.family).nom} ${image.version}`, image })),
    ...[...editions].map(([label, modeles]): Systeme => ({ cle: `windows-${label}`, type: "windows", famille: "windows", nom: label, modeles })),
  ];
}

/** La valeur de modèle qui, pour le moteur, désigne la dernière configuration de l’appareil. */
export const REPRISE = "0";

export interface ModeleChoix {
  id: string;
  nom: string;
  compte: string;
  /** Le modèle vise une version dont aucune image n’est prête : il faut accepter celle-ci à la place. */
  remplace: string | null;
  root: boolean;
  /** Faux : ni mot de passe ni clé SSH, le mot de passe du compte se saisit ici. */
  acces: boolean;
  linux?: ModeleLinux;
}

/** Les modèles Debian utilisables avec cette image : ceux qui la visent, et ceux dont aucune image n’est prête. */
export function choixDebian<M extends ModeleDebian>(modeles: M[], image: ImageDebian, images: ImageDebian[]): (ModeleChoix & { modele: M })[] {
  const convient = (m: ModeleDebian, i: ImageDebian) => (!m.series || m.series === i.series) && (!m.version || m.version === i.version);
  return modeles
    .filter((m) => convient(m, image) || !images.some((i) => convient(m, i)))
    .map((m) => ({ id: m.id, nom: m.name, compte: m.account, remplace: convient(m, image) ? null : m.version || m.series, root: m.root_login, acces: m.has_access, modele: m }));
}

/** Les modèles que le moteur acceptera avec ce système. */
export function modelesDe(systeme: Systeme, options: OptionsInstallation): ModeleChoix[] {
  if (systeme.type === "windows") return systeme.modeles.map((m) => ({ id: m.id, nom: m.name, compte: "", remplace: null, root: false, acces: true }));
  if (systeme.type === "debian") {
    // La dernière configuration passe devant : la reprendre est le geste courant d’une réinstallation.
    const { saved } = options.debian;
    const reprise: ModeleDebian[] = saved
      ? [{ id: REPRISE, name: `Dernière configuration de cet appareil · ${saved.model}`, series: saved.series, version: "", account: saved.account, hostname_pattern: "", root_login: saved.root_login, has_access: true }]
      : [];
    return choixDebian([...reprise, ...options.debian.models], systeme.image, options.debian.images).map(({ modele: _source, ...choix }) => choix);
  }
  const { image } = systeme;
  const images = options.linux?.images ?? [];
  return (options.linux?.models ?? [])
    .filter((m) => m.family === image.family && (!m.version || m.version === image.version || !images.some((i) => i.family === m.family && i.version === m.version)))
    .map((m) => ({ id: m.id, nom: m.name, compte: m.account, remplace: m.version && m.version !== image.version ? m.version : null, root: false, acces: true, linux: m }));
}

export interface DisquePropose {
  /** `chemin:identité` ; vide quand le moteur ne peut pas viser ce disque. */
  valeur: string;
  disque: DisqueAppareil;
  refus?: string;
}

/** Ce que l’installateur du système ne saurait pas retrouver : les règles de `install_disks`, `windows.rs` et `linux.rs` du moteur. */
function refusDuSysteme(systeme: Systeme, { identity: { kind, value } }: DisqueAppareil): string | undefined {
  const { type, famille: id } = systeme;
  if (type === "debian") return undefined;
  if (!/^[A-Za-z0-9._-]+$/.test(value ?? "")) return "Son numéro de série contient un caractère que ce système ne sait pas relire.";
  if (type === "linux" && kind === "single") return systeme.image.single_disk_unavailable ?? undefined;
  if (type === "windows" && kind === "wwid" && !value!.startsWith("NAA.6")) return "Windows ne reconnaît pas l’identifiant de ce disque.";
  return undefined;
}

export function disquesDe(disques: DisqueAppareil[], options: OptionsInstallation, systeme: Systeme): DisquePropose[] {
  return disques.map((disque) => {
    const valeur = options.disks.find((v) => v.startsWith(`${disque.path}:`)) ?? "";
    const refus = !valeur
      ? "Ce disque n’a pas d’identité sûre : il ne peut pas être désigné."
      : refusDuSysteme(systeme, disque)
        ?? (options.tested_disks && !options.tested_disks.includes(valeur) ? "Le test en cours ne couvre pas ce disque." : undefined);
    return { valeur, disque, ...(refus ? { refus } : {}) };
  });
}

/** Une ISO Windows partitionne le disque choisi ici ; les autres médias posent la question sur l’appareil. */
export const choisitSonDisque = (systeme: Systeme) => systeme.type !== "windows" || (systeme.modeles[0]?.iso ?? false);

export const estServeurWindows = (systeme: Systeme) => systeme.type === "windows" && (systeme.modeles[0]?.server ?? false);

export interface Reglages {
  nom: string;
  modeleId: string;
  compte: string;
  courriel: string;
  motDePasse: string;
  motDePasse2: string;
  root: string;
  root2: string;
  windows: "unattended" | "interactive";
  langue: string;
  clavier: string;
  fuseau: string;
  cle: string;
  reseau: NonNullable<InstallationDebian["network_mode"]>;
  ip: string;
  prefixe: string;
  passerelle: string;
  dns: string;
  autreImage: boolean;
  ansible: ModeAnsible;
  playbook: string;
  variables: string;
  /* Propres à une installation Debian : laissés vides, ils gardent ceux du modèle. */
  domaine: string;
  identifiant: string;
  nomComplet: string;
  groupes: string;
  secret: string;
  secret2: string;
  cles: string;
  racine: "" | "disabled" | "enabled";
  /** Réglages fins, sous leur nom de champ `opt_…`. */
  fins: Record<string, string>;
  /** Partitionnement manuel : le réseau se règle carte par carte au lieu de suivre le modèle. */
  parCarte: boolean;
  cartes: ChampsCartes;
}

/** Le réseau carte par carte, sous les noms de champ du moteur. */
export type ChampsCartes = { network_primary?: string; [champ: `net_${string}`]: string };

export const reglagesInitiaux = (nom: string, dns: string[], domaine = ""): Reglages => ({
  nom, modeleId: "", compte: "admin", courriel: "", motDePasse: "", motDePasse2: "", root: "", root2: "", windows: "unattended", langue: "", clavier: "", fuseau: "", cle: "",
  reseau: "", ip: "", prefixe: "24", passerelle: "", dns: dns.join(" "), autreImage: false, ansible: "", playbook: "", variables: "",
  domaine, identifiant: "", nomComplet: "", groupes: "", secret: "", secret2: "", cles: "", racine: "", fins: {},
  parCarte: false, cartes: {},
});

/** Le choix fait pour cette installation passe devant le modèle. */
export const ouvreRoot = (modele: ModeleChoix | undefined, { racine }: Reglages) => (racine ? racine === "enabled" : Boolean(modele?.root));

/** Le modèle retenu : celui qui est choisi, sinon le premier quand le système en demande un. */
export function modeleRetenu(systeme: Systeme, modeles: ModeleChoix[], id: string): ModeleChoix | undefined {
  return modeles.find((m) => m.id === id) ?? (systeme.type === "linux" ? undefined : modeles[0]);
}

const IPV4 = /^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/;
const NOM = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;
const DOMAINE = /^(?=.{3,253}$)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/i;
const COMPTE_LINUX = /^[a-z_][a-z0-9_-]{0,31}$/;
const COMPTE_WINDOWS = /^[A-Za-z0-9._-]{0,19}[A-Za-z0-9_-]$/;
const COMPTES_WINDOWS_RESERVES = ["administrator", "administrateur", "guest", "invité", "defaultaccount", "wdagutilityaccount", "system", "defaultuser0"];
const CLE_PRODUIT = /^([A-Z0-9]{5}-){4}[A-Z0-9]{5}$/i;

/** Règle de Windows Server : trois sortes de caractères sur quatre, sans le nom du compte intégré. */
const motDePasseServeur = (m: string) =>
  m.length >= 8 && m.length <= 127 && [/\p{Ll}/u, /\p{Lu}/u, /[0-9]/, /[!-/:-@[-`{-~]/].filter((r) => r.test(m)).length >= 3 && !/administrator|administrateur|administrador/i.test(m);

const objetJson = (texte: string) => {
  try {
    const valeur: unknown = JSON.parse(texte);
    return typeof valeur === "object" && valeur !== null && !Array.isArray(valeur);
  } catch {
    return false;
  }
};

export type Erreurs = Partial<Record<keyof Reglages | "modele", string>>;

export interface Choix {
  systeme: Systeme;
  modele: ModeleChoix | undefined;
  reglages: Reglages;
  /** Partitionnement saisi à la main : sans modèle possible, et sans réglage réseau. */
  manuel?: boolean;
}

/** Windows ne demande un compte que lorsque TWT Deploy répond à ses questions, à partir d’une ISO. */
export const prepareWindows = ({ systeme, reglages }: Choix) => systeme.type === "windows" && choisitSonDisque(systeme) && reglages.windows === "unattended";

export function erreursDe(choix: Choix): Erreurs {
  const { systeme, modele, reglages: r } = choix;
  const debian = systeme.type === "debian";
  const linux = systeme.type === "linux";
  const kickstart = linux && utiliseKickstart(systeme.famille);
  const proxmox = estProxmox(systeme.famille);
  const prepare = prepareWindows(choix);
  const serveur = estServeurWindows(systeme);
  const sansModele = linux && !modele;
  const erreurs: Erreurs = {};
  const refuser = (champ: keyof Erreurs, motif: string | false) => {
    if (motif) erreurs[champ] = motif;
  };

  const manuel = choix.manuel ?? false;
  refuser("modele", !linux && !modele && !manuel && "Créez d’abord un modèle pour ce système dans « Modèles d’installation ».");
  if (debian || linux)
    refuser("nom", proxmox ? !DOMAINE.test(r.nom) && "Proxmox demande un nom complet, avec un point. Exemple : serveur-01.exemple.test"
      : !NOM.test(r.nom) && "Lettres sans accent, chiffres et tirets seulement. Exemple : atelier-10");
  if (prepare) {
    refuser("nom", (!NOM.test(r.nom) || r.nom.length > 15 || !/[a-z]/.test(r.nom)) ? "15 caractères au plus, avec au moins une lettre. Lettres sans accent, chiffres et tirets."
      : !serveur && r.nom === r.compte.toLowerCase() && "Différent du nom du compte.");
    refuser("langue", !r.langue && "Choisissez la langue de votre fichier ISO.");
    if (serveur) {
      refuser("motDePasse", !motDePasseServeur(r.motDePasse) && "8 à 127 caractères, avec trois sortes parmi : minuscules, majuscules, chiffres, signes. Sans le mot « administrateur ».");
      refuser("cle", r.cle !== "" && !CLE_PRODUIT.test(r.cle) && "Cinq groupes de cinq caractères séparés par des tirets.");
    } else {
      refuser("compte", COMPTES_WINDOWS_RESERVES.includes(r.compte.toLowerCase()) ? "Ce nom est réservé par Windows. Choisissez-en un autre."
        : !COMPTE_WINDOWS.test(r.compte) && "20 caractères au plus, sans espace ni accent. Exemple : admin");
      refuser("motDePasse", (r.motDePasse.length < 8 || r.motDePasse.length > 127) && "De 8 à 127 caractères.");
    }
  }
  if (sansModele) {
    if (proxmox) refuser("courriel", !/^\S+@\S+\.\S+$/.test(r.courriel) && "Proxmox y envoie ses alertes. Exemple : admin@exemple.test");
    else if (systeme.famille !== "xcp-ng") refuser("compte", r.compte === "root" ? "« root » est refusé. Choisissez un autre nom." : !COMPTE_LINUX.test(r.compte) && "Minuscules sans accent et chiffres. Exemple : admin");
    refuser("motDePasse", (r.motDePasse.length < 12 || r.motDePasse.length > 128) && "De 12 à 128 caractères.");
    refuser("motDePasse2", r.motDePasse2 !== r.motDePasse && "Les deux mots de passe sont différents.");
  }
  refuser("autreImage", Boolean(modele?.remplace) && !r.autreImage && "Cochez pour continuer.");
  if (debian) {
    refuser("domaine", r.domaine !== "" && !r.domaine.split(".").every((partie) => NOM.test(partie)) && "Un nom de domaine, par exemple atelier.example.");
    refuser("identifiant", r.identifiant !== "" ? (r.identifiant === "root" || !COMPTE_LINUX.test(r.identifiant)) && "Minuscules sans accent et chiffres, 32 au plus. « root » est réservé."
      : manuel && !modele && "Sans modèle, indiquez l’identifiant du compte à créer.");
    const sansAcces = (modele ? !modele.acces : manuel) && !r.cles.trim();
    if (sansAcces && !r.secret && !r.secret2) refuser("secret", "Sans clé SSH, saisissez le mot de passe du compte.");
    if (r.secret || r.secret2) {
      refuser("secret", (r.secret.length < 12 || r.secret.length > 128) && "De 12 à 128 caractères.");
      refuser("secret2", r.secret2 !== r.secret && "Les deux mots de passe sont différents.");
    }
    if (ouvreRoot(modele, r)) {
      refuser("root", (r.root.length < 12 || r.root.length > 128) && "De 12 à 128 caractères.");
      refuser("root2", r.root2 !== r.root && "Les deux mots de passe sont différents.");
    }
    refuser("ip", !manuel && (r.reseau === "static" || (r.reseau === "reservation" && r.ip !== "")) && !IPV4.test(r.ip) && "Exemple : 192.0.2.40");
    if (!manuel && r.reseau === "static") {
      refuser("prefixe", !/^([1-9]|[12]\d|3[0-2])$/.test(r.prefixe) && "De 1 à 32. Le plus courant : 24");
      refuser("passerelle", r.passerelle !== "" && !IPV4.test(r.passerelle) && "L’adresse de votre routeur. Exemple : 192.0.2.1");
      refuser("dns", !r.dns.split(" ").filter(Boolean).every((d) => IPV4.test(d)) && "Des adresses séparées par des espaces.");
    }
  }
  if (debian || kickstart) {
    const lignes = r.cles.split(/\r?\n/).map((ligne) => ligne.trim()).filter(Boolean);
    refuser("cles", (new TextEncoder().encode(r.cles).length > 8192
      || lignes.some((ligne) => /[\r]|PRIVATE KEY-----/.test(ligne) || !/^(?:ssh-(?:rsa|ed25519|dss)|ecdsa-sha2-[a-z0-9-]+)[\t\f ]+[A-Za-z0-9+/]+={0,2}(?:[\t\f ]|$)/.test(ligne)))
      && "Indiquez une clé SSH publique par ligne.");
  }
  if (proposeAnsible(systeme) && r.ansible === "override") {
    refuser("playbook", !r.playbook && "Choisissez le playbook.");
    refuser("variables", r.variables !== "" && !objetJson(r.variables) && "Un objet JSON, par exemple : {\"role\": \"web\"}");
  }
  return erreurs;
}

export const demandeAnsible = ({ ansible: mode, playbook, variables }: Reglages) => ({
  ...(mode ? { ansible_mode: mode } : {}),
  ...(mode === "override" ? { ansible_role: playbook, ...(variables ? { ansible_extra_vars: variables } : {}) } : {}),
});

export const reglagesKickstart = (r: Reglages) => ({
  ...(r.langue ? { locale: r.langue } : {}),
  ...(r.clavier ? { keymap: r.clavier } : {}),
  ...(r.fuseau.trim() ? { zone: r.fuseau.trim() } : {}),
  ...(r.cles.trim() ? { admin_user_pubkeys: r.cles } : {}),
});

function reseau({ reseau: mode, ip, prefixe, passerelle, dns }: Reglages) {
  if (mode === "") return {};
  if (mode === "reservation") return { network_mode: mode, ...(ip ? { reserved_ip: ip } : {}) };
  if (mode === "static") return { network_mode: mode, static_ip: ip, static_cidr: prefixe, static_gateway: passerelle, static_dns: dns };
  return { network_mode: mode };
}

const remplies = (champs: Record<string, string>) => Object.fromEntries(Object.entries(champs).filter(([, valeur]) => valeur.trim() !== ""));

/** Comme la page, le domaine part toujours ; les autres champs vides gardent la valeur du modèle. */
export const surcharges = (r: Reglages) => ({
  domain: r.domaine,
  ...remplies({ admin_user_login: r.identifiant, admin_user_fullname: r.nomComplet, admin_user_groups: r.groupes, admin_user_pubkeys: r.cles, root_login_mode: r.racine, ...r.fins }),
});

export const secretDuCompte = (r: Reglages) => (r.secret || r.secret2 ? { admin_user_password: r.secret, admin_user_password_confirm: r.secret2 } : {});

const lignesDe = (texte: string) => texte.split("\n").filter((ligne) => ligne.trim()).length;

/** Ce qui différera du modèle, pour la vérification. Un mot de passe n’est jamais répété. */
export function surchargesDites(r: Reglages, groupes: GroupeReglages[], avecModele = true): { libelle: string; valeur: string }[] {
  const cles = lignesDe(r.cles);
  const fins = groupes.flatMap((g) => g.fields).map((champ) => {
    const saisi = (r.fins[champ.key] ?? "").trim();
    const dit = !saisi ? ""
      // L’adresse d’un mandataire peut porter des identifiants.
      : champ.key === "opt_proxy" ? "Défini"
      : champ.type === "choice" ? (champ.choices.find((c) => c.value === saisi)?.label ?? saisi)
      : champ.type === "lines" ? `${lignesDe(saisi)} URL`
      : saisi;
    return { libelle: champ.label, valeur: dit };
  });
  return [
    { libelle: "Domaine DNS", valeur: r.domaine },
    { libelle: "Nom complet", valeur: r.nomComplet.trim() },
    { libelle: "Groupes", valeur: r.groupes.trim() },
    { libelle: "Mot de passe", valeur: r.secret ? "Nouveau, pour cette installation" : "" },
    { libelle: "Clés SSH", valeur: !cles ? "" : avecModele ? `${cles} à la place de celles du modèle` : String(cles) },
    { libelle: "Connexion root", valeur: r.racine === "disabled" ? "Désactivée" : r.racine ? "Autorisée" : "" },
    ...fins,
  ].filter((ligne) => ligne.valeur !== "");
}

export function demandeDe(choix: Choix, disque: string, { enTest, redemarrer }: { enTest: boolean; redemarrer: boolean }): DemandeInstallation {
  const { systeme, modele, reglages: r } = choix;
  if (systeme.type === "debian")
    return {
      systeme: "debian",
      corps: {
        hostname: r.nom, disk: disque, image: systeme.image.id, preset: modele?.id ?? "", confirm: true,
        ...(modele?.remplace ? { replace_image: true } : {}),
        ...(enTest ? { after_diagnostic: true } : {}),
        ...(redemarrer ? { start_now: true } : {}),
        ...(ouvreRoot(modele, r) ? { root_password: r.root, root_password_confirm: r.root2 } : {}),
        ...surcharges(r),
        ...secretDuCompte(r),
        ...reseau(r),
        ...demandeAnsible(r),
      },
    };
  if (systeme.type === "linux")
    return {
      systeme: "linux",
      corps: {
        system: systeme.image.family, image: systeme.image.id, disk: disque, hostname: r.nom, confirm: true,
        ...(utiliseKickstart(systeme.famille) ? reglagesKickstart(r) : {}),
        ...(proposeAnsible(systeme) ? demandeAnsible(r) : {}),
        ...(modele
          ? { preset: modele.id, ...(modele.remplace ? { replace_image: true } : {}) }
          : {
            password: r.motDePasse, password_confirm: r.motDePasse2,
            ...(estProxmox(systeme.famille) ? { proxmox_email: r.courriel }
              : systeme.famille === "xcp-ng" ? {} : { login: r.compte }),
          }),
      },
    };
  const iso = choisitSonDisque(systeme);
  const serveur = estServeurWindows(systeme);
  return {
    systeme: "windows",
    corps: {
      preset: modele?.id ?? "",
      ...(iso ? { disk: disque, confirm: true, setup_mode: r.windows } : {}),
      ...(prepareWindows(choix)
        ? { computer_name: r.nom, locale: r.langue, password: r.motDePasse, ...(serveur ? (r.cle ? { product_key: r.cle } : {}) : { username: r.compte }) }
        : {}),
      ...demandeAnsible(r),
    },
  };
}

export interface Retour {
  /** Où revenir pour corriger. */
  etape: Etape;
  message: string;
}

/**
 * Après un refus. Un conflit (409) veut dire que le modèle, l’image ou l’inventaire a changé depuis la
 * vérification : on reprend au disque. Une saisie refusée (422) ramène aux réglages.
 */
export function apresRefus(erreur: Error, message = erreur.message): Retour {
  const statut = erreur instanceof ErreurApi ? erreur.statut : 0;
  return { etape: statut === 409 ? "disque" : statut === 422 ? "reglages" : "verification", message };
}
