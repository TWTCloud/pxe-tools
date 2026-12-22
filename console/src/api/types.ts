/**
 * Contrat entre l’interface et le moteur : les clés sont celles du JSON (règles au §2 de
 * `docs/maquettes/console-react/API.md`). Seules les formes lues par la coquille sont là ; chaque tranche
 * complète la sienne avec son exemple sous `console/contract/`.
 */

/** La part de `GET /admin/api/me` (S3) que la coquille affiche. */
export interface Moi {
  username: string;
  admin: boolean;
  /** Session gérée par le fournisseur d’identité : la console ne la ferme pas elle-même. */
  sign_in: { external: boolean };
  /** Version déjà mise en forme ; nulle quand le serveur ne la connaît pas. */
  version: string | null;
}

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
