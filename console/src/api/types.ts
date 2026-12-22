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
  /** Nulle quand le serveur ne connaît pas sa version (construction locale). */
  version: string | null;
}

/** Corps de toute réponse d'erreur sous `/admin/api/`. */
export interface ApiErrorBody {
  error: string;
  message: string;
  field?: string;
}
