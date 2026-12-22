/**
 * Contrat entre l’interface et le moteur : les clés sont celles du JSON (règles au §2 de
 * `docs/maquettes/console-react/API.md`). Chaque tranche complète la sienne avec son exemple sous
 * `console/contract/`.
 */

/** Droits de `server/src/web/access.rs`. Un administrateur les reçoit tous. */
export type Permission =
  | "devices.read"
  | "devices.write"
  | "devices.delete"
  | "devices.power"
  | "deployments.write"
  | "disks.diagnose"
  | "disks.wipe"
  | "ansible.run"
  | "activity.read"
  | "activity.close"
  | "jobs.read"
  | "presets.read"
  | "presets.write"
  | "images.read"
  | "images.write"
  | "settings.read"
  | "settings.write"
  | "logs.read";

/** Rubriques du menu de `server/src/web/ui.rs`. */
export type Section =
  | "overview"
  | "devices"
  | "activity"
  | "jobs"
  | "images"
  | "presets"
  | "settings"
  | "network"
  | "ipxe"
  | "ansible"
  | "console"
  | "certificates"
  | "updates"
  | "accounts"
  | "profile";

/** `GET /admin/api/me` */
export interface Me {
  /** Nul pour un compte Authentik que PXE Tools ne gère pas encore : il n'a pas de jetons. */
  id: number | null;
  username: string;
  admin: boolean;
  permissions: Permission[];
  sign_in: {
    /** Session et mot de passe gérés par Authentik : pas de déconnexion depuis la console. */
    external: boolean;
    /** Le profil permet de changer le mot de passe. */
    password: boolean;
    break_glass: boolean;
    /** Libellés des fournisseurs d'identité liés au compte. */
    providers: string[];
  };
  sections: Section[];
  /** Déjà mise en forme ; nulle quand le serveur ne la connaît pas (construction locale). */
  version: string | null;
}

/** Corps de toute réponse d'erreur sous `/admin/api/`. */
export interface ApiErrorBody {
  error: string;
  message: string;
  field?: string;
}

/** La part de `GET /admin/api/me` que la coquille affiche. */
export type Moi = Pick<Me, "username" | "admin" | "version"> & { sign_in: Pick<Me["sign_in"], "external"> };

/** `GET /admin/notifications`, tel que le moteur le sert aujourd’hui. */
export interface Notification {
  key: string;
  title: string;
  detail: string;
  href: string;
  tone: "info" | "success" | "error";
  /** Secondes depuis 1970, ou rien quand le moteur ne date pas l’élément. */
  at: number | null;
}

/** L’état affiché, calculé par le serveur (A1). */
export type EtatAppareil =
  | "attendu"
  | "inventaire"
  | "pret"
  | "programmee"
  | "installation"
  | "installe"
  | "echec"
  | "effacement"
  | "diagnostic"
  | "inconnu"
  | "aInventorier";

export interface AppareilResume {
  id: string;
  hostname: string | null;
  mac: string;
  ip: string | null;
  vendor: string;
  model: string;
  serial: string;
  display_state: EtatAppareil;
}

export type Famille = "debian" | "ubuntu" | "windows" | "proxmox" | "fedora" | "almalinux" | "rocky" | "centos" | "rhel" | "alpine";

export interface SystemeResume {
  id: string;
  family: Famille;
  version: string;
}
