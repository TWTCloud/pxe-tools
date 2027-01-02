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
  | "remote_hosts.read"
  | "remote_hosts.write"
  | "applications.read"
  | "applications.write"
  | "applications.access"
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
  /** Nul pour un compte Authentik que TWT Deploy ne gère pas encore : il n'a pas de jetons. */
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
  /** L’adresse du code source de cette version. */
  source: string;
}

/** Corps de toute réponse d'erreur sous `/admin/api/`. */
export interface ApiErrorBody {
  error: string;
  message: string;
  field?: string;
}

/** La part de `GET /admin/api/me` que la coquille affiche. */
export type Moi = Pick<Me, "id" | "username" | "admin" | "permissions" | "sections" | "version" | "source"> & { sign_in: Pick<Me["sign_in"], "external"> };

/** `GET /admin/notifications`, tel que le moteur le sert aujourd’hui. */
export interface Notification {
  key: string;
  title: string;
  detail: string;
  /** Adresse dans les pages HTML. */
  href: string;
  /** Écran de la nouvelle console, à passer à `lien`. */
  app: string;
  tone: "info" | "success" | "error";
  /** Secondes depuis 1970, ou rien quand le moteur ne date pas l’élément. */
  at: number | null;
}

export type Notifications = Notification[];

/** L’état affiché, calculé par le serveur. */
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

/*
 * Les identifiants sont opaques : le moteur sert un entier en texte, la démonstration un nom.
 * Les dates sont en ISO 8601, terminées par `Z`.
 */

/** Ce que la coquille et la recherche affichent d’un appareil. */
export interface AppareilResume {
  id: string;
  /** Le numéro d’appareil, affiché (« Appareil 42 », `#42`) sur la machine en découverte et tapé dans la recherche. */
  number: number;
  hostname: string | null;
  mac: string;
  /** Adresse relevée au dernier inventaire. */
  ip: string | null;
  /** Vide tant que le matériel n’est pas connu. */
  vendor: string;
  model: string;
  serial: string;
  display_state: EtatAppareil;
}

/**
 * Ce que TWT Deploy sait de la machine en ce moment, à part de son état. Aucun signal ne dit « en ligne ».
 * `waiting` : allumée dans le petit système de TWT Deploy, elle attend une instruction jusqu’à `until`.
 * `offline` : l’attente est passée, ou elle n’a plus été vue depuis une heure.
 */
export type Presence = { kind: "rescue" } | { kind: "waiting"; until: string } | { kind: "offline" };

export interface SystemeAppareil {
  family: Famille;
  /** Nulle quand le moteur ne la garde pas (Windows). */
  version: string | null;
  /** Fin de l’installation réussie ; nulle tant qu’elle n’a pas eu lieu. */
  installed_at: string | null;
}

export interface DerniereOperation {
  /** Identifiant de l’action, pour son suivi. */
  id: string;
  kind: "install" | "wipe" | "disktest" | "inventory" | "other";
  /** `closed` : suivi clôturé par un administrateur avant la fin, résultat inconnu. */
  outcome: "pending" | "running" | "success" | "failed" | "cancelled" | "closed";
  at: string;
}

/** Une ligne de `GET /admin/api/devices`. */
export interface AppareilListe extends AppareilResume {
  presence: Presence | null;
  /** Dernier passage par le réseau, lu dans les sessions de démarrage. */
  last_boot_at: string | null;
  created_at: string;
  /** Rendu pour un appareil installé seulement. */
  system: SystemeAppareil | null;
  /** Nulle sans le droit `activity.read`. */
  last_operation: DerniereOperation | null;
}

/**
 * `GET /admin/api/devices`. Paramètres : `q` (nom, adresse IP ou MAC, modèle, numéro de série ; `#42` ne
 * retient que l’appareil 42, `42` le place en tête), `group` (une clé de `counts`), `state` (un `EtatAppareil`),
 * `sort` (`state`, `name`, `recent`, `seen` : dernière apparition),
 * `page`, `per_page` (25, 50 ou 100). Une valeur inconnue est ignorée.
 */
export interface ListeAppareils {
  devices: AppareilListe[];
  /** Appareils qui répondent aux filtres. */
  total: number;
  /** Ramenée à la dernière page si la demande la dépasse. */
  page: number;
  per_page: number;
  /** Sur tout le parc, quels que soient les filtres. */
  counts: {
    all: number;
    ready: number;
    /** Échec, résultat inconnu, à inventorier ou installation programmée. */
    attention: number;
    /** Installation, inventaire, effacement ou test en cours. */
    running: number;
    installed: number;
    failed: number;
  };
}

/** Paramètres de `GET /admin/api/devices` ; un paramètre absent ne filtre pas. */
export interface RequeteListe {
  q?: string;
  group?: "ready" | "attention" | "running" | "installed" | "failed";
  state?: EtatAppareil;
  sort: "state" | "name" | "recent" | "seen";
  page: number;
  per_page: number;
}

/** Corps de `POST /admin/api/devices`. */
export interface NouvelAppareil {
  mac: string;
  hostname?: string;
}

/** Réponse 201 de `POST /admin/api/devices`. */
export interface AppareilCree {
  id: string;
}

export interface ActionAppareil {
  allowed: boolean;
  /** Phrase qui dit pourquoi l’action est refusée. */
  reason: string | null;
}

/** `null` : le compte n’a pas le droit, l’action n’est pas montrée. */
export interface ActionsAppareil {
  install: ActionAppareil | null;
  cancel_install: ActionAppareil | null;
  reboot: ActionAppareil | null;
  shutdown: ActionAppareil | null;
  rediscover: ActionAppareil | null;
  rescue: ActionAppareil | null;
  rescue_exit: ActionAppareil | null;
  /** « Identifier » : permis pour un appareil en découverte seulement ; son écran affiche alors un bandeau. */
  identify: ActionAppareil | null;
  disktest: ActionAppareil | null;
  cancel_disktest: ActionAppareil | null;
  wipe: ActionAppareil | null;
  remove_reservation: ActionAppareil | null;
  /** « Enregistrer comme modèle » : refusé sans installation Debian à reprendre. */
  save_model: ActionAppareil | null;
  correct_status: ActionAppareil | null;
  delete: ActionAppareil | null;
}

/** Une raison pour laquelle aucune installation ne peut être programmée. */
export interface BlocageInstallation {
  code:
    | "pxe_disabled"
    | "catalog_refreshing"
    | "rescue"
    | "busy"
    | "inventory_incomplete"
    | "last_operation_failed"
    | "stale_state"
    | "unknown_architecture"
    | "no_disk";
  message: string;
}

/** La dernière demande de redémarrage ou d’arrêt, tant qu’elle est récente. */
export interface DemandeEnAttente {
  kind: "reboot" | "shutdown" | "rediscover" | "rescue";
  /** `queued` et `sending` : la tâche du serveur ; `waiting_device` : la consigne attend l’appareil. */
  phase: "queued" | "sending" | "waiting_device" | "sent" | "failed";
  /** Tâche du serveur ; nulle sans tâche ou sans le droit `jobs.read`. */
  job_id: string | null;
  /**
   * `DELETE /admin/api/devices/{id}/pending-command` (204) l’annule et retire la tâche du serveur. Faux pendant
   * un inventaire, un effacement ou un test : ils ne s’annulent pas ainsi.
   */
  cancellable: boolean;
}

export interface Partition {
  path: string | null;
  number: number | null;
  size_bytes: number | null;
  fstype: string | null;
  uuid: string | null;
  partuuid: string | null;
  label: string | null;
}

/**
 * Un disque tel que relevé. La santé, le contenu lisible et le disque « système » ne sont pas fournis :
 * l’interface les estime d’après `smart` et `partitions`.
 */
export interface DisqueAppareil {
  path: string;
  vendor: string | null;
  model: string | null;
  serial: string | null;
  firmware: string | null;
  transport: string | null;
  rotational: boolean | null;
  size_bytes: number | null;
  /**
   * Identité qui permet de viser ce disque sans se tromper. `single` : le seul disque de l’appareil, sans numéro de
   * série ni WWID ; `value` est alors sa taille en octets, à renvoyer telle quelle mais pas à montrer.
   */
  identity: { kind: "serial" | "wwid" | "single"; value: string | null; status: "valid" | "ambiguous" | "missing" };
  smart: {
    verdict: "passed" | "failed" | null;
    power_on_hours: number | null;
    temperature_c: number | null;
    reallocated: number | null;
    pending: number | null;
    crc_errors: number | null;
  };
  /** Lecture des partitions ; `null` : inventaire ancien, à refaire. */
  filesystem_status: "available" | "unavailable" | "error" | null;
  /** Système de fichiers posé sur le disque entier. */
  filesystem: { fstype: string | null; uuid: string | null; partuuid: string | null; label: string | null };
  partitions: Partition[];
  /** Détails d’une mémoire eMMC ou d’une carte SD. */
  mmc: {
    type: string | null;
    name: string | null;
    cid: string | null;
    csd: string | null;
    manfid: string | null;
    oemid: string | null;
    date: string | null;
    fwrev: string | null;
    life_time: string | null;
    pre_eol_info: string | null;
    hardware_regions: { path: string | null; parent_path: string | null; size_bytes: number | null; read_only: boolean | null }[];
  } | null;
}

/** Le relevé, limité aux champs que la console montre. Le relevé complet : `inventory.json`. */
export interface Inventaire {
  received_at: string | null;
  vendor: string | null;
  product: string | null;
  serial: string | null;
  board_vendor: string | null;
  board_name: string | null;
  firmware: {
    boot_mode: string | null;
    bios_vendor: string | null;
    bios_version: string | null;
    secure_boot: boolean | null;
    tpm_present: boolean | null;
    tpm_version: string | null;
    kernel: string | null;
  };
  cpu: {
    model: string | null;
    arch: string | null;
    cores: number | null;
    sockets: number | null;
    current_mhz: number | null;
    max_mhz: number | null;
    /** `vmx` (Intel) ou `svm` (AMD). */
    virtualization: string | null;
  };
  memory_bytes: number | null;
  memory_modules: {
    locator: string | null;
    size_mb: number | null;
    type: string | null;
    speed_mts: number | null;
    configured_speed_mts: number | null;
    form_factor: string | null;
    manufacturer: string | null;
    part_number: string | null;
    serial: string | null;
  }[];
  interfaces: {
    name: string | null;
    type: string | null;
    mac: string | null;
    ipv4: string[];
    ipv6: string[];
    driver: string | null;
    pci_vendor_id: string | null;
    pci_device_id: string | null;
    speed_mbps: number | null;
    link: string | null;
    mtu: number | null;
  }[];
  gpus: { slot: string | null; vendor: string | null; model: string | null }[];
  display_connectors: {
    connector: string | null;
    status: string | null;
    first_mode: string | null;
    modes_count: number | null;
    edid_bytes: number | null;
  }[];
  usb_devices: {
    class: string | null;
    vid: string | null;
    pid: string | null;
    vendor_name: string | null;
    product_name: string | null;
    serial: string | null;
    speed_mbps: number | null;
  }[];
  disks: DisqueAppareil[];
}

/** `GET /admin/api/devices/{id}` */
export interface FicheAppareil extends AppareilListe {
  domain: string | null;
  /** `amd64` ou `arm64` ; nulle tant qu’elle n’est pas connue. */
  architecture: string | null;
  notes: string | null;
  /** Envoi des fichiers de démarrage. */
  boot_mode: "http" | "tftp";
  /** Démarrage sur son disque quand rien n’est prévu : `pxe` après une installation, `manual` à la main. */
  local_boot_source: "none" | "pxe" | "manual";
  /** Système prévu, en cours ou dont le résultat reste à vérifier. */
  planned_system: SystemeAppareil | null;
  /** Modèle du système installé ou prévu ; nul sans le droit `presets.read`. */
  preset: { id: string; name: string; description: string | null } | null;
  /** Nul tant qu’aucun relevé n’a été reçu. */
  inventory: Inventaire | null;
  /** Accès de la dernière installation demandée : ils ne prouvent pas que le système en place les accepte. */
  access: { account: string; root_login: boolean; ssh_keys: string[] } | null;
  /** Systèmes que le dernier inventaire a aperçus sur les disques. */
  boot_hint: string | null;
  /** Nulle sans demande récente. */
  pending_request: DemandeEnAttente | null;
  actions: ActionsAppareil;
  blockers: BlocageInstallation[];
  reservation: { address: string; subnet: string } | null;
  /** Nul sans le module Ansible ou sans le droit `ansible.run`. */
  ansible: CommandesAnsible | null;
}

export interface CommandesAnsible {
  /** Redéployer après les changements GitHub qui concernent cet appareil. */
  auto_deploy: boolean;
  redeploy: { allowed: boolean; reason: string | null };
  retry: { allowed: boolean; reason: string | null };
}

/** `GET /admin/api/devices/{id}/history`. `null` : il faut le droit `activity.read`. */
export interface HistoriqueAppareil {
  /** Les douze derniers passages par le réseau, du plus récent au plus ancien. */
  boots:
    | {
        served_at: string;
        client_ip: string | null;
        default_menu: string;
        selected_menu: string | null;
        selected_at: string | null;
      }[]
    | null;
  /** Les vingt-cinq derniers événements. */
  events: { at: string; level: string; message: string }[] | null;
  /** Les vingt dernières installations. */
  installations:
    | {
        id: string;
        action_id: string | null;
        status: string | null;
        ansible_status: string | null;
        started_at: string | null;
        ended_at: string | null;
      }[]
    | null;
  /** Par disque identifié par son numéro de série ou son WWID ; les vingt derniers tests de chacun. */
  disk_history: {
    serial: string;
    path: string;
    tests: {
      id: string;
      at: string | null;
      mode: string;
      /** De A à D ; nulle si le test est incomplet. */
      grade: "A" | "B" | "C" | "D" | null;
      reasons: string[];
      /** Nul quand le test ne lit pas la surface. */
      slowdowns_measured: boolean | null;
    }[];
  }[];
}

/*
 * Actions sur un appareil. Toute écriture envoie du JSON, `{}` quand il n’y a rien à dire. Un refus est une
 * `ApiErrorBody` : 422 pour une demande incorrecte, 409 quand l’état de l’appareil s’y oppose (`disk_changed`
 * si le disque visé n’est plus celui de l’inventaire).
 */

/** `PATCH /admin/api/devices/{id}` (204). Seuls les champs présents changent ; `null` est refusé. */
export interface ReglagesAppareil {
  /** Une chaîne vide efface les notes. */
  notes?: string;
  boot_mode?: "http" | "tftp";
  /** `pxe` n’est accepté que s’il est déjà en place. */
  local_boot_source?: "none" | "manual" | "pxe";
}

/**
 * `POST /admin/api/devices/{id}/status` (204) : clôture le suivi des opérations actives, sans garantir d’arrêt
 * sur la machine. `discovered` : prêt ; `installed` : installé ; `failed` : échec ; `unknown` : à inventorier.
 */
export interface CorrectionEtat {
  status: "discovered" | "installed" | "failed" | "unknown";
}

/** `POST /admin/api/devices/delete`, cent appareils au plus. */
export interface SuppressionAppareils {
  ids: string[];
  confirm: "SUPPRIMER";
}

export interface AppareilsSupprimes {
  deleted: number;
  /** Parmi eux, ceux qu’une installation, un inventaire, un effacement ou un test occupait. */
  in_progress: number;
  /** Déjà absents. */
  missing: number;
}

export type Commande = "reboot" | "shutdown" | "rediscover" | "rescue" | "rescue-exit";

/**
 * Réponse 202 de `POST /admin/api/devices/{id}/actions/{reboot|shutdown|rediscover|rescue|rescue-exit}`.
 * `device` : l’appareil attend et prendra la consigne à son prochain contact ; `server` : une tâche du serveur
 * va le contacter ; nul : rien à lui envoyer (sortie de récupération).
 */
export interface DemandeAcceptee {
  queued_for: "device" | "server" | null;
}

export type ModeTest =
  | "smart_short"
  | "smart_long"
  | "badblocks_quick_ro"
  | "badblocks_long_ro"
  | "badblocks_fixed_rw"
  | "badblocks_quick_rw"
  | "badblocks_long_rw";

/*
 * `disk`, ci-dessous, vaut `chemin:identité` d’un disque de l’inventaire dont l’identité est
 * valide : `${path}:${identity.value}`.
 */

/**
 * `POST /admin/api/devices/{id}/disktests`. Les modes en `_rw` effacent le disque : droit `disks.wipe` et
 * `confirm`. `DELETE …/disktests/current` (204) annule le test.
 */
export interface TestDisques {
  disks: { disk: string; mode: ModeTest }[];
  parallel?: boolean;
  /** Absent : choisi par le serveur. `wait` n’est accepté que si l’appareil attend déjà. */
  post_action?: "wait" | "reboot" | "poweroff";
  confirm?: "DETRUIRE";
}

/** `POST /admin/api/devices/{id}/wipes`. Un effacement ne s’annule pas. */
export interface Effacement {
  targets: { disk: string; mode: "partial" | "full" }[];
  /** `poweroff` par défaut. */
  post_action?: "poweroff" | "reboot";
  confirm: "EFFACER";
}

/** Réponse 201 d’un test ou d’un effacement. */
export interface OperationCreee {
  action_id: string;
}

export type Famille = "debian" | "ubuntu" | "windows" | "proxmox" | "proxmox-backup" | "fedora" | "almalinux" | "rocky" | "centos" | "rhel" | "oracle" | "opensuse" | "sles" | "xcp-ng" | "alpine";

export interface SystemeResume {
  id: string;
  family: Famille;
  version: string;
}

/*
 * Installation (A3). Les champs d’une demande portent les noms des formulaires des pages : une case absente ou
 * fausse n’est pas cochée. Les images, les disques (`chemin:identité`) et les modèles viennent de
 * `GET /admin/api/devices/{id}/install-options`.
 */

export interface ImageDebian {
  applications_unavailable?: string | null;
  id: string;
  version: string;
  series: string;
}

export interface ModeleDebian {
  id: string;
  name: string;
  /** Série imposée par le modèle ; vide : toutes. */
  series: string;
  /** Version imposée par le modèle ; vide : toutes. */
  version: string;
  account: string;
  hostname_pattern: string;
  /** Ce modèle ouvre root : un mot de passe root est demandé. */
  root_login: boolean;
  /** Faux : ni mot de passe ni clé SSH, le mot de passe du compte est demandé à l’installation. */
  has_access: boolean;
}

/** Un modèle d’où partir pour partitionner à la main : sa recette et l’effacement qu’il propose. */
export interface ModeleDepart extends ModeleDebian {
  /** La recette au format du moteur, en JSON ; nulle pour un modèle en disque entier. */
  partition_plan: string | null;
  /** Chemin du disque, ou `*` pour tous, → `partial` ou `full`. */
  wipes: Record<string, string> | null;
}

export interface ImageLinux {
  supports_ansible?: boolean;
  single_disk_unavailable?: string | null;
  applications_unavailable?: string | null;
  id: string;
  family: Famille;
  version: string;
}

export interface ModeleLinux {
  id: string;
  name: string;
  family: Famille;
  /** Vide : toutes les versions. */
  version: string;
  account: string;
  regional?: ReglagesRegionaux;
  admin_user_pubkeys?: string;
}

export interface ReglagesRegionaux {
  locale?: string;
  keymap?: string;
  zone?: string;
}

export interface ModeleWindows {
  id: string;
  name: string;
  /** Édition que le modèle installe. */
  label: string;
  server: boolean;
  /** Une ISO d’évaluation n’accepte pas de clé de produit. */
  evaluation: boolean;
  /** Installation depuis une ISO : disque, confirmation et configuration initiale. */
  iso: boolean;
}

export interface ChoixWindows {
  models: ModeleWindows[];
  languages: { code: string; label: string }[];
  /** Appareil dont l’affectation attend encore : elle serait remplacée. */
  replaces: { id: string; name: string } | null;
}

/** La dernière configuration Debian de l’appareil. Elle se reprend avec `preset: "0"`. */
export interface ConfigurationEnregistree {
  /** Nom du modèle de départ, sous lequel l’installation reste classée. */
  model: string;
  series: string;
  account: string;
  root_login: boolean;
  /** Nul quand aucune image de cette série n’est prête. */
  image: string | null;
  /** Nul quand le disque de la dernière fois n’est plus là. */
  disk: string | null;
}

export interface CarteInstallation {
  mac: string;
  name: string;
  speed_mbps: number | null;
  /** La carte du démarrage PXE, listée en tête. */
  boot: boolean;
}

export interface OptionsInstallation {
  applications?: ApplicationCatalogue[];
  applications_error?: string;
  debian: {
    images: ImageDebian[];
    models: ModeleDebian[];
    /** Les modèles d’où partir pour partitionner à la main. */
    starting_models: ModeleDepart[];
    saved: ConfigurationEnregistree | null;
    /** Domaine enregistré sur l’appareil. */
    domain: string | null;
    /** Réglages fins propres à une installation, sous leur nom de champ `opt_…`. */
    settings: GroupeReglages[];
    /** Les cartes filaires relevées, réglables une par une pour un partitionnement manuel. */
    cards: CarteInstallation[];
  };
  /** Nul sans démarrage UEFI. */
  linux: {
    images: ImageLinux[];
    models: ModeleLinux[];
    regional: { locales: Choix[]; keymaps: Choix[] };
    ansible_ready: boolean;
  } | null;
  /** Nul hors UEFI amd64 vu sur le réseau PXE. */
  windows: ChoixWindows | null;
  disks: string[];
  /** Pendant un test de disque, les seuls disques qui peuvent recevoir Debian. */
  tested_disks: string[] | null;
  network: { reservations: boolean; reserved_ip: string | null; dns: string[] };
  /** Nul sans le droit ou sans le module. `local` : le nom du playbook se saisit. */
  ansible: { mode: "local" | "pending" | "profile"; playbooks: string[] } | null;
}

export type ModeAnsible = "" | "off" | "override";

export interface InstallationDebian {
  applications?: SaisieApplication[];
  hostname: string;
  disk: string;
  image: string;
  preset: string;
  confirm: boolean;
  replace_image?: boolean;
  after_diagnostic?: boolean;
  start_now?: boolean;
  network_mode?: "" | "dhcp" | "reservation" | "static";
  reserved_ip?: string;
  static_ip?: string;
  static_cidr?: string;
  static_gateway?: string;
  static_dns?: string;
  root_password?: string;
  root_password_confirm?: string;
  ansible_mode?: ModeAnsible;
  ansible_role?: string;
  ansible_extra_vars?: string;
  /** Vide : celui du modèle ou de la dernière configuration. Absent : celui de l’appareil reste. */
  domain?: string;
  admin_user_login?: string;
  admin_user_fullname?: string;
  admin_user_groups?: string;
  admin_user_password?: string;
  admin_user_password_confirm?: string;
  admin_user_pubkeys?: string;
  root_login_mode?: "disabled" | "enabled";
  /** Un réglage fin, toujours en texte, y compris pour oui ou non. */
  [reglage: `opt_${string}`]: string;
}

/**
 * `POST /admin/api/devices/{id}/partition-review` : ce qui serait partitionné, effacé et conservé. Aucun mot de passe.
 * Les mêmes champs, confirmés, partent à `POST /admin/api/devices/{id}/install/partition`.
 */
export interface DemandePartition {
  applications?: SaisieApplication[];
  /** Famille Kickstart. Debian laisse ce champ vide. */
  system?: Famille;
  login?: string;
  locale?: string;
  keymap?: string;
  zone?: string;
  hostname: string;
  image: string;
  /** Vide : parti de zéro, sans modèle. */
  preset: string;
  /** La recette des disques au format du moteur, en JSON. */
  partition_recipe: string;
  replace_image?: boolean;
  domain?: string;
  admin_user_login?: string;
  admin_user_fullname?: string;
  admin_user_groups?: string;
  admin_user_pubkeys?: string;
  root_login_mode?: "disabled" | "enabled";
  ansible_mode?: ModeAnsible;
  ansible_role?: string;
  ansible_extra_vars?: string;
  /** « cards » : le réseau se règle carte par carte, avec les champs `net_…`. */
  network_scope?: "cards";
  /** L’adresse MAC, sans deux-points, de la carte principale. */
  network_primary?: string;
  /** `wipe_disk_N` : « mode:chemin:identité ». `opt_…` : un réglage fin. `net_<MAC>_…` : une carte. */
  [champ: `wipe_disk_${number}` | `opt_${string}` | `net_${string}`]: string;
}

export interface ConfirmationPartition extends DemandePartition {
  password?: string;
  password_confirm?: string;
  /** L’empreinte de la vérification confirmée. */
  review: string;
  confirm: boolean;
  /** Demandé quand un disque est effacé avant l’installation. */
  erase?: "EFFACER";
  start_now?: boolean;
  root_password?: string;
  root_password_confirm?: string;
  admin_user_password?: string;
  admin_user_password_confirm?: string;
}

export interface VerificationPartition {
  fingerprint: string;
  version: string;
  series: string;
  architecture: string;
  hostname: string;
  account: string;
  /** Une ligne par partition, grappe, groupe et volume. */
  partitions: string[];
  targets: { path: string; serial: string; size_mb: number }[];
  /** Ni partitionnés ni effacés. */
  preserved: string[];
  /** Nul : le programme d’installation choisit. */
  bootloader: string | null;
  erase: { path: string; serial: string; mode: "partial" | "full" }[];
  network: string[];
  /** Ce que ce réseau change d’autre, à lire avant de confirmer. */
  network_notes: string[];
  password_required: boolean;
  root_password_required: boolean;
  playbook: string | null;
  ansible_source: string | null;
}

/** `GET /admin/api/devices/{id}/model` : ce que le modèle reprendrait de la dernière installation. */
export interface ModelePropose {
  series: string;
  layout: string;
  account: string;
  network: string;
  playbook: string | null;
  /** Le playbook de l’installation n’est plus dans le profil validé : il n’est pas repris. */
  playbook_dropped: boolean;
  /** Des réglages Debian s’écartent des valeurs par défaut. */
  settings: boolean;
  /** Clés publiques proposées, à ajuster. */
  admin_user_pubkeys: string;
}

/** `POST /admin/api/devices/{id}/model` (201 `{id}`). */
export interface NouveauModele {
  name: string;
  admin_user_pubkeys: string;
}

export interface InstallationLinux extends ReglagesRegionaux {
  applications?: SaisieApplication[];
  system?: string;
  preset?: string;
  image: string;
  disk: string;
  hostname: string;
  login?: string;
  proxmox_email?: string;
  password?: string;
  password_confirm?: string;
  confirm: boolean;
  replace_image?: boolean;
  admin_user_pubkeys?: string;
  ansible_mode?: ModeAnsible;
  ansible_role?: string;
  ansible_extra_vars?: string;
}

export interface InstallationWindows {
  preset: string;
  disk?: string;
  confirm?: boolean;
  setup_mode?: "interactive" | "unattended";
  username?: string;
  computer_name?: string;
  locale?: string;
  password?: string;
  product_key?: string;
  ansible_mode?: ModeAnsible;
  ansible_role?: string;
  ansible_extra_vars?: string;
}

/** Le système choisit la route : `POST /admin/api/devices/{id}/install/{systeme}`. */
export type DemandeInstallation =
  | { systeme: "debian"; corps: InstallationDebian }
  | { systeme: "linux"; corps: InstallationLinux }
  | { systeme: "windows"; corps: InstallationWindows };

/** `GET /admin/api/devices/{id}/windows-assignment`. `DELETE` (204) la retire. */
export interface AffectationWindows {
  assignment: {
    label: string;
    unattended: boolean;
    playbook: string | null;
    served: boolean;
    applied: boolean;
    first_boot: boolean;
    expires_at: string | null;
  } | null;
}

/** `GET /admin/api/bulk/models`. */
export interface ModelesGroupes {
  models: { id: string; name: string; series: string; version: string }[];
}

/** `POST /admin/api/bulk/preflight` et `bulk/install`, avec les empreintes de la vérification. */
export interface SelectionGroupee {
  preset_id: string;
  machine_ids: string[];
  fingerprints?: Record<string, string>;
  wake_now?: boolean;
  erase?: "EFFACER";
}

/** Les identifiants de ces deux réponses sont les nombres de l’installation groupée des pages. */
export interface VerificationGroupee {
  targets: {
    id: number;
    label: string;
    state: "ready" | "blocked" | "adapt";
    reasons: string[];
    disks: { path: string; serial: string; size_mb: number }[];
    pre_wipe: { name?: string; mode?: string }[];
    /** Une ligne par carte quand le modèle fixe une adresse, un VLAN ou un agrégat ; vide sinon. */
    network_lines: string[];
    fingerprint?: string;
  }[];
  ready_count: number;
  total: number;
}

export interface ResultatGroupe {
  results: { id: number; ok: boolean; action_id?: number; reason?: string }[];
  started_count: number;
}

/*
 * Suivi, activité, tâches du serveur et accueil.
 */

export type Issue = "pending" | "running" | "success" | "failed" | "cancelled" | "closed" | "skipped" | "aborted" | "needs_confirmation";

export type GenreOperation = "install" | "wipe" | "disktest" | "inventory" | "other";

export interface AppareilVise {
  id: string;
  name: string;
}

export interface Activite {
  /** `action` s’ouvre par son identifiant ; les autres viennent d’opérations sans action. */
  source: "action" | "installation" | "wipe" | "disktest" | "inventory";
  id: string;
  kind: GenreOperation;
  outcome: Issue;
  device: AppareilVise;
  author: string | null;
  message: string | null;
  created_at: string | null;
  updated_at: string | null;
  ended_at: string | null;
}

/** `GET /admin/api/activity` */
export interface ListeActivite {
  items: Activite[];
  page: number;
  has_more: boolean;
}

export interface RequeteActivite {
  type?: "install" | "wipe" | "disktest" | "inventory";
  status?: Issue;
  device?: string;
  q?: string;
  page: number;
}

export type EtatEtape = "done" | "current" | "waiting" | "failed" | "unreported" | "upcoming" | "unreached";

export interface Etape {
  code: string;
  label: string;
  state: EtatEtape;
  /** Le signal ouvre une étape longue au lieu d’en fermer une courte. */
  long: boolean;
  /** Supposée par le serveur, sans signal de l’appareil. */
  assumed: boolean;
  at: string | null;
}

export interface Echec {
  step: string | null;
  message: string;
  explanation: string;
  remedies: string[];
  /** Le dernier message d’erreur reçu de l’appareil. */
  reported: string | null;
  /** L’appareil a signalé l’étape de partitionnement, parfois avant la première écriture. */
  partitioning_reported?: boolean;
  /** Une opération d’effacement s’est terminée avec succès. */
  disk_erased: boolean;
}

export interface DisqueSuivi {
  disk: string;
  mode: string;
  percent: number | null;
  pass: number | null;
  bad_blocks: number | null;
  eta_seconds: number | null;
}

/** `GET /admin/api/actions/{id}` */
export interface SuiviAction {
  id: string;
  kind: GenreOperation;
  outcome: Issue;
  device: AppareilVise;
  author: string | null;
  created_at: string | null;
  ended_at: string | null;
  last_signal_at: string | null;
  steps: Etape[];
  failure: Echec | null;
  ansible_failed: boolean;
  events: { at: string | null; level: string; message: string }[];
  disks: DisqueSuivi[];
  /** Effacement et test de disques seulement, avec le droit `logs.read`. */
  log: string | null;
  downloads: ("install" | "ansible")[];
  actions: {
    cancel: boolean;
    close: boolean;
    reschedule: "install" | "wipe" | "disktest" | "ansible" | null;
  };
}

/** `POST /admin/api/actions/{id}/cancel` */
export interface AnnulationSuivi {
  device_status: string;
}

/** `POST /admin/api/actions/{id}/close` */
export interface ClotureSuivi {
  device_status: string;
  outcome_unknown: boolean;
}

export interface Tache {
  id: string;
  title: string;
  status: string;
  message: string | null;
  progress: number;
  updated_at: string | null;
}

export interface AlerteService {
  /** `delayed` : le service répond, mais n’a pas commencé une tâche. */
  kind: "silent" | "delayed";
  title: string;
  text: string;
}

export interface RequeteTaches {
  filter?: "running" | "failed" | "success" | "pending" | "needs_confirmation";
  page: number;
}

/** `GET /admin/api/jobs` */
export interface ListeTaches {
  items: Tache[];
  page: number;
  has_more: boolean;
  worker: AlerteService | null;
}

/** `GET /admin/api/jobs/{id}` */
export interface DetailTache extends Tache {
  started_at: string | null;
  ended_at: string | null;
  log: string;
  network: { title: string; detail: string; failure: string | null } | null;
  retryable: boolean;
  redhat_token: boolean;
  /** Le modèle dont la version attend un choix entre TWT Deploy et Git. */
  preset: string | null;
}

/** `GET /admin/api/home` : chaque partie est nulle sans le droit qui l’ouvre. */
export interface Accueil {
  network: {
    /** Ce que le serveur finit seul après l’assistant de premier démarrage ; `null` ensuite. */
    preparation: { step: "alpine" | "activation"; failed: boolean; progress: number | null; job: number | null } | null;
    active: boolean;
    ready: boolean;
    tone: string;
    state: string;
    summary: string;
    role: string;
    role_details: string;
    networks: { interface: string; address: string; subnet: string; tone: string; status: string }[];
  } | null;
  worker: AlerteService | null;
  setup: { message: string; action: string; page: string } | null;
  images: { family: Famille; name: string; version: string; arch: string; tone: string; status: string }[] | null;
}


export type EtatSysteme =
  "ready" | "pending" | "downloading" | "stalled" | "finalizing" | "cancelling" | "cancelled" | "disabled" | "missing" | "failed" | "deleting" | "unavailable";

export interface ActionSysteme {
  allowed: boolean;
  reason: string | null;
}

/** Une image gérée par le serveur. `actions` est nul quand rien n’est possible pour ce compte ou pendant un travail. */
export interface Systeme {
  id: string;
  distro: string;
  title: string;
  version: string;
  arch: string;
  state: EtatSysteme;
  enabled: boolean;
  can_cancel_download: boolean;
  progress: number | null;
  error: string | null;
  size_bytes: number | null;
  downloaded_at: string | null;
  updated_at: string | null;
  iso_retained: boolean | null;
  actions: { enable: ActionSysteme; download: ActionSysteme; delete: ActionSysteme } | null;
}

/** Un média de Proxmox, Red Hat ou Windows présent sur le serveur, même incomplet. */
export interface MediaImporte {
  /** Reprise telle quelle dans l’adresse de l’API : `proxmox/9.2-1/amd64`. */
  key: string;
  family: "proxmox" | "proxmox-backup" | "rhel" | "sles" | "windows";
  title: string;
  version: string | null;
  arch: string;
  editions: string[];
  state: "ready" | "missing" | "deleting";
  /** Place rendue par son retrait. */
  size_bytes: number | null;
  /** `null` : le compte n’a pas ce droit, ou le retrait est déjà demandé. */
  delete: ActionSysteme | null;
}

export interface PreparationMedia {
  job: string;
  title: string;
  source: string | null;
  /** `images.write` suffit pour suivre cette tâche ; sinon, il faut `logs.read`. */
  followable: boolean;
  state: "pending" | "running" | "failed";
  message: string | null;
  received_bytes: number | null;
  total_bytes: number | null;
}

export interface Systemes {
  images: Systeme[];
  media: MediaImporte[];
  preparations: PreparationMedia[];
  service: { version: string; state: "ready" | "preparing" | "failed" | "pending"; job: string | null } | null;
  active: boolean;
}

export interface SystemeService {
  name: string;
  version: string;
  state: "absent" | "pending" | "preparing" | "ready" | "failed" | "deleting";
  progress: number | null;
  message: string | null;
  job: string | null;
  operation: "prepare" | "remove" | null;
  stored: boolean;
  actions: { download: ActionSysteme | null; delete: ActionSysteme | null };
}

/** `null` : le compte n’a pas le droit de voir cette liste. */
export interface UsagesSysteme {
  models: { id: string; name: string }[] | null;
  devices: { id: string; label: string; reason: string }[] | null;
}

export type EtatCatalogue =
  | "available"
  | "pending"
  | "downloading"
  | "preparing"
  | "downloaded"
  | "other_languages"
  | "deleting"
  | "failed"
  | "unsupported";

export interface CaseCatalogue {
  value: string;
  state: EtatCatalogue;
}

export interface VersionCatalogue {
  version: string;
  latest: boolean;
  archived: boolean;
  /** Intel / AMD puis ARM. */
  cells: (CaseCatalogue | null)[];
}

export interface FamilleCatalogue {
  code: string;
  title: string;
  series: { name: string | null; channel: string | null; versions: VersionCatalogue[] }[];
}

export interface Catalogue {
  families: FamilleCatalogue[];
  rhel_import: { versions: string[]; arches: string[] };
  sles_import?: { versions: string[]; arches: string[] };
  refresh: { running: boolean; failed: boolean };
  auto: { enabled: boolean; interval_hours: number };
  proxmox_unavailable: boolean;
  pxe_ready: boolean;
}

/** Le stockage des ISO (administrateurs). `directory` vide : le dossier par défaut. */
export interface Stockage {
  directory: string;
  http_root: string;
  default_inbox: string;
  inbox: string;
  /** ISO gardées pour Ubuntu et Proxmox ; nul avec le dossier par défaut. */
  isos: string | null;
}

export interface Dossier {
  name: string;
  path: string;
  /** Raison pour laquelle le dossier ne s’ouvre pas. */
  unavailable: string | null;
  note: string | null;
}

/** Ce que le sélecteur montre : `path` nul pour la liste des emplacements. */
export interface Dossiers {
  path: string | null;
  parent: string | null;
  selectable: boolean;
  can_create: boolean;
  selection_reason: string | null;
  directories: Dossier[];
  truncated: boolean;
}

/** La tâche qui crée le dossier demandé. */
export interface DossierDemande {
  job: string;
  path: string;
}

/** Ce que Red Hat et Microsoft mettent à disposition, à télécharger depuis le serveur. */
export interface OffresMedias {
  redhat: { key: string; version: string; arch: string; size: string | null; state: EtatCatalogue }[];
  evaluation: {
    versions: { version: string; state: EtatCatalogue; languages: string[] }[];
    languages: { code: string; label: string }[];
  };
  /** Hôtes autorisés en plus de ceux de Microsoft pour un import par lien. */
  hosts: string[];
}

export interface ImportMedia {
  kind: "sles" | "rhel9" | "windows-iso" | "windows-wim" | "windows-esd" | "winpe";
  source: string;
  sha256: string;
  profile: string;
  /** La personne atteste qu’une empreinte Red Hat saisie vient de Red Hat. */
  confirmed?: boolean;
}

export type MethodeModele = "winpe" | "automatic" | "debian_guided" | "debian_advanced" | "legacy";

export interface Modele {
  id: string;
  name: string;
  /** Vide pour un compte qui ne peut que consulter. */
  description: string;
  family: string;
  version: string;
  method: MethodeModele;
  devices: number;
  /** Le dépôt Git a changé depuis la dernière synchronisation : un choix est attendu. */
  git_conflict: boolean;
  actions: { duplicate: boolean; delete: ActionSysteme } | null;
}

export interface Modeles {
  presets: Modele[];
  /** Un dépôt Git des modèles est réglé. */
  git: boolean;
}

export interface FicheModele {
  id: string;
  name: string;
  description: string;
  method: MethodeModele;
  family: string;
  /** Faux pour un modèle Proxmox VE d’avant la migration. */
  editable: boolean;
  /** Série Debian, version, ou identifiant de l’édition Windows. */
  version: string;
  login: string;
  has_password: boolean;
  admin_user_pubkeys?: string;
  email: string;
  /** Modèles Windows seulement. */
  edition: { label: string; server: boolean; available: boolean } | null;
  playbook: string;
  /** Nul sans le droit Ansible. */
  ansible: { role: string; vars: string } | null;
  git: { configured: boolean; conflict: string | null };
  devices: number;
  /** Les images qui manquent pour installer ce modèle, à demander au catalogue. Nul s’il ne manque rien. */
  media: { ready: boolean; missing: { image: string; version: string; arch: string }[] } | null;
}

export interface Choix {
  value: string;
  label: string;
}

export interface ChoixModeles {
  series: Choix[];
  editions: (Choix & { server: boolean })[];
  /** Nul sans le droit Ansible. */
  ansible: { mode: "local" | "profile" | "pending"; playbooks: string[] } | null;
}

export interface ChampReglage {
  key: string;
  label: string;
  type: "text" | "choice" | "lines";
  value: string;
  help: string;
  choices: Choix[];
}

export interface GroupeReglages {
  id: string;
  title: string;
  fields: ChampReglage[];
}

/** Les réglages d’un modèle Debian, avec les libellés et les choix du serveur. */
export interface ReglagesDebian {
  groups: GroupeReglages[];
  partition_mode: string;
  /** Les quatre plans sont des textes JSON, vides quand rien n’est réglé. */
  partition_recipe: string;
  network_plan: string;
  disk_constraints: string;
  wipe_plan: string;
  /** Nul sans le droit de consulter les appareils. */
  reference: {
    selected: string;
    devices: { id: string; name: string }[];
    disks: { path: string; model: string; serial: string; size_bytes: number }[];
    interfaces: { name: string; mac: string }[];
    /** `BIOS` ou `UEFI` ; nul sans appareil de référence. */
    boot_mode: string | null;
    /** L’adresse MAC de la carte du démarrage PXE ; nulle sans appareil de référence ou sans relevé. */
    boot_mac: string | null;
  } | null;
}

/** Ce que la console envoie pour créer ou modifier un modèle. */
export interface SaisieModele {
  family?: string;
  name: string;
  description?: string;
  codename?: string;
  version?: string;
  login?: string;
  /** Absent ou vide à la modification : le mot de passe enregistré reste. */
  password?: string;
  email?: string;
  ansible_role?: string;
  ansible_extra_vars?: string;
  admin_user_pubkeys?: string;
}

/**
 * Réglages (A7). Les règles sont celles des pages : le serveur refuse ce que le compte ne peut pas
 * changer, `editable` ne sert qu’à griser.
 */
export interface ReglagesGeneraux {
  editable: { general: boolean; administrator: boolean; session: boolean };
  boot_protocol: "http" | "tftp";
  discovery_wait_minutes: number;
  dns: string[];
  ipxe: boolean;
  session: { idle_minutes: number; max_minutes: number };
}

export interface ServiceServeur {
  id: string;
  name: string;
  details: string;
  tone: string;
  state: string;
}

export interface ServicesServeur {
  services: ServiceServeur[];
}

export type RoleReseau = "console" | "external" | "proxy" | "server";

export interface AdresseReseau {
  /** `interface|adresse`, à renvoyer tel quel. */
  value: string;
  interface: string;
  address: string;
  subnet: string;
  selected: boolean;
}

export interface ReseauPxe {
  role: RoleReseau;
  addresses: AdresseReseau[];
  /** Une interface enregistrée n’est plus détectée. */
  missing_interfaces: boolean;
  custom_subnet: string | null;
  proxy_subnet: string | null;
  dhcp: { first: string; last: string; gateway: string | null; dns: string[] } | null;
  /** Une application du réseau est en file ou en cours. */
  pending: boolean;
}

export interface SaisieReseau {
  role: RoleReseau;
  addresses: string[];
  custom_subnet: string | null;
  proxy_subnet: string | null;
  dhcp: { first: string; last: string; gateway: string; dns: string[]; confirm: boolean } | null;
}

export interface TachesLancees {
  job_ids: string[];
}

export type ModeAcme = "off" | "staging" | "production" | "private";

export interface CertificatConsole {
  certificate: { kind: "instance" | "imported" | "acme"; names: string[]; host: string | null; expires: string | null };
  acme: {
    managed_by_service: boolean;
    mode: ModeAcme;
    contact: string;
    host: string | null;
    directory: string | null;
    root_ca: string | null;
    /** Le service définit déjà une autorité privée : ses deux champs peuvent rester vides. */
    service_authority: boolean;
    progress: "waiting" | "issuing" | "failed" | "active" | null;
  };
}

export interface SaisieAcme {
  mode: ModeAcme;
  contact: string;
  host: string;
  directory: string;
  root_ca: string;
  terms: boolean;
}

export interface PortConsole {
  port: number;
  http_port: number;
  /** Faux derrière un proxy inverse, d’où le port ne se change pas. */
  direct: boolean;
  trial: { port: number; mine: boolean; seconds_left: number } | null;
}

export type PhaseMiseAJour =
  | "idle" | "queued" | "checking" | "install_queued" | "installing" | "available" | "up_to_date" | "installed"
  | "busy" | "changed" | "failed" | "unavailable" | "reboot_queued" | "rebooting" | "reboot_busy" | "reboot_failed";

/** `/settings/updates/status`, servi aussi aux pages. */
export interface EtatMisesAJour {
  phase: PhaseMiseAJour;
  available: boolean;
  message: string;
  /** `app` : la route de la nouvelle console ; `href` sert aux pages du serveur. */
  blockers: { title: string; href: string; app: string; detail: string | null }[];
  progress: number | null;
  reboot_required: boolean;
  release_notes: string;
  installed: Record<string, string>;
  candidates: Record<string, string>;
  /** À renvoyer pour installer ce qui a été montré, et rien d’autre. */
  plan: string;
  channel: "stable" | "test";
  /** Secondes depuis 1970 ; 0 si aucune recherche n’a abouti. */
  checked_at: number;
  auto_check: boolean;
}

/** Ansible (A8). Les secrets ne reviennent jamais : la console sait seulement s’ils sont enregistrés. */
export interface ReglagesAnsible {
  module: {
    /** `unavailable` : sans paquets, l’environnement se prépare hors de la console. */
    state: "installed" | "installing" | "busy" | "absent" | "unavailable";
    enabled: boolean;
    /** Vide : le compte `ansible`. */
    target_user: string;
    workdir: string;
    /** Nul quand le service impose son dossier. */
    playbooks_dir: string | null;
    ssh_pubkey: string;
    private_key_on_worker: boolean;
    playbooks: { source: "local" | "pending" | "profile"; names: string[] };
  };
  webhook: { enabled: boolean; secret_saved: boolean; path: string };
  git: {
    sync_presets: boolean;
    repo_url: string;
    repo_branch: string;
    repo_profile: string;
    approved_sources: boolean;
    github_user: string;
    token_saved: boolean;
  };
  /** Nul si aucune approbation n’est exigée. */
  approval: { candidate: SourcesAApprouver | null; variables: VariablesAApprouver[] } | null;
  /** Un mot de passe du coffre attend la prochaine exécution. */
  vault_pending: boolean;
}

export interface SourcesAApprouver {
  revision: string;
  files: { path: string; sha256: string }[];
  playbooks: {
    name: string;
    /** À renvoyer avec l’approbation : elle ne vaut que pour les fichiers montrés. */
    digest: string;
    approved: boolean;
    /** Ce qui diffère de la dernière approbation ; nul s’il n’y en a pas eu. */
    changes: { added: string[]; modified: string[]; removed: string[] } | null;
  }[];
}

/** Les variables supplémentaires d’un modèle ou d’un appareil. */
export interface VariablesAApprouver {
  playbook: string;
  /** « modèle … » ou « appareil … ». */
  used_by: string[];
  /** L’objet JSON qu’Ansible recevra, ou le texte saisi s’il ne s’approuve pas. Hors ASCII : `\u{…}`. */
  text: string;
  /** À renvoyer avec l’approbation : elle ne vaut que pour le texte montré. */
  digest: string;
  /** Faux si elles ne forment pas un objet JSON simple. */
  approvable: boolean;
  approved: boolean;
}

/** Bilan en lecture seule des réglages Ansible. */
export interface EtatVariablesAnsible {
  approved: number;
  pending: number;
  blocked: number;
}

export type VueAnsible = ReglagesAnsible | { variable_status: EtatVariablesAnsible | null };

export interface SaisieGit {
  sync_presets: boolean;
  repo_url: string;
  repo_branch: string;
  repo_profile: string;
  approved_sources: boolean;
  github_user: string;
  /** Vide : le jeton enregistré est gardé. */
  github_token: string;
  github_token_clear: boolean;
}

export interface SaisieModule {
  enabled: boolean;
  target_user: string;
  ssh_pubkey: string;
  playbooks_dir: string | null;
  webhook_enabled: boolean;
  webhook_secret: string;
  webhook_secret_clear: boolean;
}

export interface SecretWebhook {
  secret: string;
}

export interface TacheAnsible {
  job_id: string;
  /** L’installation que rejoue un réessai. */
  action_id: string | null;
}

/** Comptes, jetons et mot de passe (A9). Aucun mot de passe ni secret ne se relit. */
export interface DroitConnu {
  key: string;
  label: string;
  /** Peut être donné à un jeton. */
  api: boolean;
}

export interface CompteUtilisateur {
  id: string;
  username: string;
  admin: boolean;
  enabled: boolean;
  /** Le compte qui consulte. */
  current: boolean;
  /** Les droits enregistrés ; un administrateur les a tous. */
  rights: string[];
  password: boolean;
  break_glass: boolean;
  /** Ses droits viennent des groupes du fournisseur. */
  by_groups: boolean;
  /** Le compte d’un programme : il utilise l’API et ne se connecte jamais. */
  service: boolean;
  identities: { id: string; label: string; groups: string[] | null }[];
}

export interface DroitsDeGroupe {
  id: string;
  provider: string;
  name: string;
  admin: boolean;
  rights: string[];
}

export interface Comptes {
  /** Faux derrière Authentik tant que la gestion des comptes n’est pas activée. */
  managed: boolean;
  external: boolean;
  providers: boolean;
  rights: DroitConnu[];
  accounts: CompteUtilisateur[];
  group_providers: { name: string; label: string }[];
  groups: DroitsDeGroupe[];
}

export interface Jeton {
  id: string;
  name: string;
  owner: string;
  own: boolean;
  /** Un compte de service l’utilise : son nom peut être aussi celui d’une personne. */
  service: boolean;
  rights: string[];
  state: "active" | "expired" | "revoked";
  /** Nul : sans expiration. */
  expires_at: string | null;
  revoked_at: string | null;
}

export interface Jetons {
  rights: DroitConnu[];
  /** Les droits que ce compte peut donner à un jeton. */
  offered: string[];
  tokens: Jeton[];
}

export interface SecretJeton {
  id: string;
  secret: string;
}

export interface SaisieJeton {
  name: string;
  rights: string[];
  validity: "24h" | "7d" | "30d" | "90d" | "never" | "custom";
  /** `AAAA-MM-JJTHH:MM` en temps universel, pour `custom`. */
  expires_at: string;
  /** Le compte de service qui reçoit le jeton ; vide pour son propre compte. */
  account: string;
}

export interface JournalAcces {
  events: { at: string; actor: string; operation: string; target: string }[];
}

export interface MoyensDeConnexion {
  password: "available" | "external" | "provider" | "reserved";
  /** Au moins un fournisseur d’identité est réglé sur le serveur. */
  providers: boolean;
  methods: string[];
  break_glass: boolean;
  last_break_glass: boolean;
  /** Les fournisseurs qu’il reste possible de lier. */
  link: { name: string; label: string; groups: boolean }[];
  link_by_password: boolean;
}

export interface MotDePasseChange {
  /** La session n’a pas pu être rouverte : il faut se reconnecter. */
  signed_out: boolean;
}

export interface SaisieCompte {
  username: string;
  password: string;
  admin: boolean;
  rights: string[];
  code: string;
  service: boolean;
}

/** Un champ absent garde sa valeur. */
export interface ChangementCompte {
  enabled?: boolean;
  admin?: boolean;
  rights?: string[];
  password?: string;
  unlink?: string[];
  code?: string;
}

export interface SaisieGroupe {
  admin: boolean;
  rights: string[];
}

export type ValeurApplication = string | number | boolean | string[] | null;

type TexteApplication = { fr: string; en: string };

export interface ChampApplication {
  name: string;
  group: string | null;
  type: "string" | "hostname" | "email" | "integer" | "boolean" | "select" | "list";
  label: TexteApplication;
  help?: TexteApplication;
  required: boolean;
  secret: boolean;
  default: ValeurApplication;
  choices?: string[];
  choice_labels?: Record<string, TexteApplication>;
  pattern?: string;
  min?: number;
  max?: number;
}

export interface ApplicationCatalogue {
  id: string;
  name: string;
  description: TexteApplication;
  version: string;
  recommended: { memory_mib: number; disk_gib: number };
  field_groups: Record<string, TexteApplication>;
  fields: ChampApplication[];
}

export interface SaisieApplication {
  application: string;
  settings: Record<string, ValeurApplication>;
  facade: { mode: "public" | "lan" | "behind"; bind?: string };
}

export type CommandeApplication = "update" | "rollback" | "recover" | "backup" | "reset-access" | "restore" | "remove" | "retry";
export type OperationApplication = "install" | Exclude<CommandeApplication, "retry">;

/** Étape, état, puis secondes depuis 1970 à l’heure du serveur de l’application. */
export type PointApplication = [etape: string, etat: string, at: number | null];

export interface ApplicationInstallee {
  id: number;
  name: string;
  application: string;
  address: string | null;
  version: string;
  status: "pending" | "running" | "success" | "failed" | "interrupted";
  operation: OperationApplication;
  step: string | null;
  step_status: string | null;
  reason: string | null;
  last_backup: string | null;
  last_backup_at: string | null;
  initial_access_available?: boolean;
  console_reset_available?: boolean;
  access_expires_at?: string | null;
  target_version: string | null;
  /** « Rester sur cette version ». */
  kept: boolean;
  steps: PointApplication[];
  ended_at: string | null;
}

export interface VersionProposee {
  version: string;
  published_at: string | null;
  notes: { fr: string[]; en: string[] } | null;
  /** L’ancienne version ne saura plus lire les données. */
  changes_data: boolean;
}

export interface ApplicationServeur extends ApplicationInstallee {
  host: { kind: CibleApplication; id: string; name: string };
  available: VersionProposee | null;
}

export interface LectureCatalogue { read_at: string | null; refused_at: string | null }
export interface ApplicationsInstallees { items: ApplicationServeur[]; catalogue: LectureCatalogue }

export interface EvenementApplication {
  id: number;
  operation: OperationApplication | "keep" | "release";
  status: "success" | "failed" | "interrupted";
  from_version: string | null;
  to_version: string | null;
  recovery: string | null;
  actor: string | null;
  started_at: string | null;
  ended_at: string;
}

export interface VersionPrecedente { version: string; backup_at: string; keeps_data: boolean }

export interface DetailApplication extends ApplicationServeur {
  ready: boolean;
  release: { published_at: string | null; digest: string | null };
  previous: VersionPrecedente[];
  history: EvenementApplication[];
  catalogue: LectureCatalogue;
}

export type CibleApplication = "devices" | "remote-hosts";
export interface ApplicationsCible {
  unavailable?: string | null;
  items: ApplicationInstallee[];
  ready: boolean;
}
export interface AccesApplication { login: string; password: string }
export interface ServeurExistant { id: number; name: string; address: string; state: string }
