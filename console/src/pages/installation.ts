/**
 * Les règles de l’assistant d’installation, à part de l’écran. Le moteur reste juge : ces règles évitent
 * seulement d’envoyer une demande qu’il refuserait à coup sûr.
 */
import { ErreurApi } from "../api/client.ts";
import type { DemandeInstallation, DisqueAppareil, Famille, ImageDebian, ImageLinux, InstallationDebian, ModeAnsible, ModeleDebian, ModeleWindows, OptionsInstallation } from "../api/types.ts";
import { ADRESSE_FIXE_EN_ATTENTE } from "../modeles/recette.ts";
import { famille } from "../systemes.ts";

export type Etape = "systeme" | "disque" | "reglages" | "verification";

export type Systeme =
  | { cle: string; type: "debian"; famille: "debian"; nom: string; image: ImageDebian }
  | { cle: string; type: "linux"; famille: Famille; nom: string; image: ImageLinux }
  | { cle: string; type: "windows"; famille: "windows"; nom: string; modeles: ModeleWindows[] };

export function systemesDe({ debian, linux, windows }: OptionsInstallation): Systeme[] {
  const editions = new Map<string, ModeleWindows[]>();
  for (const modele of windows?.models ?? []) editions.set(modele.label, [...(editions.get(modele.label) ?? []), modele]);
  return [
    ...debian.images.map((image): Systeme => ({ cle: `debian-${image.id}`, type: "debian", famille: "debian", nom: `Debian ${image.version}`, image })),
    ...(linux?.images ?? []).map((image): Systeme => ({ cle: `linux-${image.id}`, type: "linux", famille: image.family, nom: `${famille(image.family).nom} ${image.version}`, image })),
    ...[...editions].map(([label, modeles]): Systeme => ({ cle: `windows-${label}`, type: "windows", famille: "windows", nom: label, modeles })),
  ];
}

export interface ModeleChoix {
  id: string;
  nom: string;
  compte: string;
  /** Le modèle vise une version dont aucune image n’est prête : il faut accepter celle-ci à la place. */
  remplace: string | null;
  root: boolean;
}

/** Les modèles que le moteur acceptera avec ce système. */
export function modelesDe(systeme: Systeme, options: OptionsInstallation): ModeleChoix[] {
  if (systeme.type === "windows") return systeme.modeles.map((m) => ({ id: m.id, nom: m.name, compte: "", remplace: null, root: false }));
  if (systeme.type === "debian") {
    const convient = (m: ModeleDebian, image: ImageDebian) => (!m.series || m.series === image.series) && (!m.version || m.version === image.version);
    return options.debian.models
      .filter((m) => convient(m, systeme.image) || !options.debian.images.some((image) => convient(m, image)))
      .map((m) => ({ id: m.id, nom: m.name, compte: m.account, remplace: convient(m, systeme.image) ? null : m.version || m.series, root: m.root_login }));
  }
  const { image } = systeme;
  const images = options.linux?.images ?? [];
  return (options.linux?.models ?? [])
    .filter((m) => m.family === image.family && (!m.version || m.version === image.version || !images.some((i) => i.family === m.family && i.version === m.version)))
    .map((m) => ({ id: m.id, nom: m.name, compte: m.account, remplace: m.version && m.version !== image.version ? m.version : null, root: false }));
}

export interface DisquePropose {
  /** `chemin:identité` ; vide quand le moteur ne peut pas viser ce disque. */
  valeur: string;
  disque: DisqueAppareil;
  refus?: string;
}

export function disquesDe(disques: DisqueAppareil[], options: OptionsInstallation, systeme: Systeme): DisquePropose[] {
  return disques.map((disque) => {
    const valeur = options.disks.find((v) => v.startsWith(`${disque.path}:`)) ?? "";
    const refus = !valeur
      ? "Ce disque n’a pas d’identité sûre : il ne peut pas être désigné."
      : systeme.type !== "debian" && (disque.identity.kind !== "serial" || !/^[A-Za-z0-9._-]+$/.test(disque.identity.value ?? ""))
        ? "Sans numéro de série lisible : impossible avec ce système."
        : options.tested_disks && !options.tested_disks.includes(valeur)
          ? "Le test en cours ne couvre pas ce disque."
          : undefined;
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
}

export const reglagesInitiaux = (nom: string, dns: string[]): Reglages => ({
  nom, modeleId: "", compte: "admin", courriel: "", motDePasse: "", motDePasse2: "", root: "", root2: "", windows: "unattended", langue: "", cle: "",
  reseau: "", ip: "", prefixe: "24", passerelle: "", dns: dns.join(" "), autreImage: false, ansible: "", playbook: "", variables: "",
});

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
}

/** Windows ne demande un compte que lorsque PXE Tools répond à ses questions, à partir d’une ISO. */
export const prepareWindows = ({ systeme, reglages }: Choix) => systeme.type === "windows" && choisitSonDisque(systeme) && reglages.windows === "unattended";

export function erreursDe(choix: Choix): Erreurs {
  const { systeme, modele, reglages: r } = choix;
  const debian = systeme.type === "debian";
  const linux = systeme.type === "linux";
  const proxmox = systeme.famille === "proxmox";
  const prepare = prepareWindows(choix);
  const serveur = estServeurWindows(systeme);
  const sansModele = linux && !modele;
  const erreurs: Erreurs = {};
  const refuser = (champ: keyof Erreurs, motif: string | false) => {
    if (motif) erreurs[champ] = motif;
  };

  refuser("modele", !linux && !modele && "Créez d’abord un modèle pour ce système dans « Modèles d’installation ».");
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
    else refuser("compte", r.compte === "root" ? "« root » est refusé. Choisissez un autre nom." : !COMPTE_LINUX.test(r.compte) && "Minuscules sans accent et chiffres. Exemple : admin");
    refuser("motDePasse", (r.motDePasse.length < 12 || r.motDePasse.length > 128) && "De 12 à 128 caractères.");
    refuser("motDePasse2", r.motDePasse2 !== r.motDePasse && "Les deux mots de passe sont différents.");
  }
  refuser("autreImage", Boolean(modele?.remplace) && !r.autreImage && "Cochez pour continuer.");
  if (debian) {
    if (modele?.root) {
      refuser("root", (r.root.length < 12 || r.root.length > 128) && "De 12 à 128 caractères.");
      refuser("root2", r.root2 !== r.root && "Les deux mots de passe sont différents.");
    }
    refuser("ip", (r.reseau === "static" || (r.reseau === "reservation" && r.ip !== "")) && !IPV4.test(r.ip) && "Exemple : 192.0.2.40");
    if (r.reseau === "static") {
      refuser("prefixe", !/^([1-9]|[12]\d|3[0-2])$/.test(r.prefixe) && "De 1 à 32. Le plus courant : 24");
      refuser("passerelle", r.passerelle !== "" && !IPV4.test(r.passerelle) && "L’adresse de votre routeur. Exemple : 192.0.2.1");
      refuser("dns", !r.dns.split(" ").filter(Boolean).every((d) => IPV4.test(d)) && "Des adresses séparées par des espaces.");
    }
  }
  if (r.ansible === "override") {
    refuser("playbook", !r.playbook && "Choisissez le playbook.");
    refuser("variables", r.variables !== "" && !objetJson(r.variables) && "Un objet JSON, par exemple : {\"role\": \"web\"}");
  }
  return erreurs;
}

const ansible = ({ ansible: mode, playbook, variables }: Reglages) => ({
  ...(mode ? { ansible_mode: mode } : {}),
  ...(mode === "override" ? { ansible_role: playbook, ...(variables ? { ansible_extra_vars: variables } : {}) } : {}),
});

function reseau({ reseau: mode, ip, prefixe, passerelle, dns }: Reglages) {
  if (mode === "") return {};
  if (mode === "reservation") return { network_mode: mode, ...(ip ? { reserved_ip: ip } : {}) };
  if (mode === "static") return { network_mode: mode, static_ip: ip, static_cidr: prefixe, static_gateway: passerelle, static_dns: dns };
  return { network_mode: mode };
}

/** Ce que la vérification annonce : ce qui sera appliqué, pas seulement ce qui est demandé. */
export function libelleReseau({ systeme, reglages: r }: Choix): string {
  if (systeme.type !== "debian") return "Automatique (DHCP)";
  if (r.reseau === "static") return `Adresse fixe ${r.ip}/${r.prefixe}, ${ADRESSE_FIXE_EN_ATTENTE}`;
  if (r.reseau === "reservation") return r.ip ? `${r.ip}, réservée par PXE Tools` : "Réservée par PXE Tools";
  return r.reseau === "dhcp" ? "Automatique (DHCP)" : `Selon le modèle (adresse fixe ${ADRESSE_FIXE_EN_ATTENTE})`;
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
        ...(modele?.root ? { root_password: r.root, root_password_confirm: r.root2 } : {}),
        ...reseau(r),
        ...ansible(r),
      },
    };
  if (systeme.type === "linux")
    return {
      systeme: "linux",
      corps: {
        system: systeme.image.family, image: systeme.image.id, disk: disque, hostname: r.nom, confirm: true,
        ...(modele
          ? { preset: modele.id, ...(modele.remplace ? { replace_image: true } : {}) }
          : systeme.famille === "proxmox"
            ? { proxmox_email: r.courriel, password: r.motDePasse, password_confirm: r.motDePasse2 }
            : { login: r.compte, password: r.motDePasse, password_confirm: r.motDePasse2 }),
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
      ...ansible(r),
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
