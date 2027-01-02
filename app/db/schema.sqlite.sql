-- Schema initial — TWT Deploy admin DB
-- Idempotent : utilisable en CREATE TABLE IF NOT EXISTS via wrapper Python/PHP au déploiement

PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS presets (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    name            TEXT NOT NULL UNIQUE,
    description     TEXT,
    distro          TEXT NOT NULL,                          -- NOM d'OS ('debian'), cohérent avec catalog_entries.distro / os_images.distro
    codename        TEXT,                                   -- release ('trixie'). Source du codename apt-suite + path netboot (modèle distro-name)
    version_full    TEXT,                                   -- point release de l'OS (ex 13.4.0). NULL = fallback latest os_images downloaded du distro.
    network_mode    TEXT NOT NULL DEFAULT 'dhcp',
    static_ip       TEXT,
    static_netmask  TEXT,                                   -- legacy: notation pointée, conservé en lecture pour rollback
    static_cidr     INTEGER,                                -- préfixe CIDR (1-32), source de vérité depuis migration
    static_gateway  TEXT,
    static_dns      TEXT,  -- JSON array d'adresses DNS explicitement configurées
    partition_mode          TEXT NOT NULL DEFAULT 'default',
    partition_custom_json   TEXT,                                   -- plan arborescent (target_disks, disks, raid_arrays, vgs, logical_volumes)
    admin_user_login        TEXT NOT NULL,
    admin_user_pwhash       TEXT,
    admin_user_password_cipher TEXT,                            -- Crypto::encrypt(clair) via master.key — affichage en clair dans l'aperçu
    admin_user_groups       TEXT DEFAULT 'sudo',
    admin_user_pubkeys      TEXT,
    ansible_role            TEXT,
    ansible_extra_vars      TEXT,
    -- Champs avancés (preseed Debian étendu) : exposés dans l'UI sous forme
    -- de fieldsets repliables. NULL = utiliser les valeurs hardcodées
    -- actuelles dans le template preseed-base.cfg.j2 (compat descendante).
    advanced_config_json    TEXT,                                   -- groupes optionnels : localization, mirror, timezone, packages, apt, bootloader, finish, post_install
    root_login_mode         TEXT NOT NULL DEFAULT 'disabled',       -- 'enabled' (root + late_command useradd) | 'disabled' (passwd/make-user natif d-i)
    admin_user_fullname     TEXT,                                   -- passwd/user-fullname (requis si root_login_mode='disabled')
    domain                  TEXT,
    pre_wipe_mode           TEXT NOT NULL DEFAULT 'aucun',
    pre_wipe_mode_json      TEXT,
    based_on_machine_id     INTEGER,
    hostname_pattern        TEXT,
    hostname_random         INTEGER NOT NULL DEFAULT 0,
    variant                  TEXT NOT NULL DEFAULT 'debian',          -- 'debian' | 'proxmox-ve' (PVE 9 = Debian 13 + couche Ansible proxmox_ve posée au 1er boot)
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS machines (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    mac             TEXT NOT NULL UNIQUE COLLATE NOCASE,
    hostname        TEXT,
    domain          TEXT,
    status          TEXT NOT NULL DEFAULT 'unknown',
    preset_id       INTEGER REFERENCES presets(id) ON DELETE SET NULL,        -- legacy : conservé pour rollback, plus utilisé par preseed.php depuis le snapshot
    install_config_json TEXT,                                                 -- snapshot complet de la config d'install (source de vérité depuis 2026-05-07)
    inventory_json  TEXT,
    notes           TEXT,
    last_seen_at    DATETIME,
    boot_mode       TEXT NOT NULL DEFAULT 'http',  -- 'http' (rapide) ou 'tftp' (fiable, pour VMs/firmwares lents)
    local_boot_source TEXT NOT NULL DEFAULT 'none', -- none | pxe (install réussie) | manual (admin)
    rescue_mode     INTEGER NOT NULL DEFAULT 0,    -- 1 = prochain boot servira le menuentry rescue (Debian d-i en récupération)
    auto_deploy     INTEGER NOT NULL DEFAULT 0,    -- autorise un redéploiement Ansible déclenché par le webhook
    next_action     TEXT,                          -- consigne lue par discover.sh en boucle de poll : NULL=wait (rester allumée), 'poweroff', 'reboot'
    awaiting_action_until DATETIME,                -- timestamp UTC d'expiration de la fenêtre d'attente post-discovery (durée configurée à l’entrée en attente). NULL = pas en attente.
    boot_arch       TEXT,                          -- Spec D.4 : arch détectée au discovery (uname -m → mapping amd64/arm64) — sert /netboot/<distro>/<boot_arch>/
    root_password_hash TEXT,                       -- Spec F.2 : hash root pwd per-machine (override global setting)
    root_password_cipher TEXT,                     -- Crypto::encrypt(clair) via master.key — affichage en clair dans l'aperçu
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS dhcp_reservations (
    machine_id INTEGER PRIMARY KEY REFERENCES machines(id) ON DELETE CASCADE,
    interface TEXT NOT NULL,
    subnet TEXT NOT NULL,
    address TEXT NOT NULL,
    UNIQUE(interface, subnet, address)
);

-- Serveurs que TWT Deploy n'a pas installés. Jamais dans `machines`, dont les lignes reçoivent
-- les ordres de démarrage réseau et d'effacement. AUTOINCREMENT : les tâches et les codes
-- portent cet identifiant, qui ne doit pas désigner un autre serveur après un retrait.
CREATE TABLE IF NOT EXISTS remote_hosts (
    id                    INTEGER PRIMARY KEY AUTOINCREMENT,
    name                  TEXT NOT NULL UNIQUE COLLATE NOCASE,      -- nom dans l'inventaire Ansible
    address               TEXT NOT NULL,                            -- IPv4, IPv6 ou nom DNS
    port                  INTEGER NOT NULL DEFAULT 22 CHECK(port BETWEEN 1 AND 65535),
    account               TEXT NOT NULL CHECK(account <> 'root'),
    playbook              TEXT NOT NULL,
    variables             TEXT,                                     -- objet JSON, ou NULL
    host_group            TEXT,
    state                 TEXT NOT NULL DEFAULT 'unverified'
                          CHECK(state IN ('unverified', 'ready', 'failed', 'blocked')),
    fingerprint           TEXT,                                     -- empreinte retenue (SHA256:…), ou NULL
    identity_source       TEXT CHECK(identity_source IN ('declared', 'pasted', 'given', 'first_contact')),
    identity_by           TEXT,                                     -- auteur du choix ci-dessus
    presented_fingerprint TEXT,                                     -- empreinte différente, cause du blocage
    code_cipher           TEXT,                                     -- code à usage unique chiffré par master.key
    code_expires_at       INTEGER,
    checks_json           TEXT,                                     -- dernier contrôle réussi à se connecter
    checked_at            DATETIME,
    created_by            TEXT NOT NULL,
    created_at            DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS machine_events (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id      INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    level           TEXT NOT NULL DEFAULT 'info',  -- info | action | warning | error
    message         TEXT NOT NULL,
    checkpoint      TEXT NULL,    -- code structuré du catalogue ActionCheckpoints (NULL = log libre)
    action_id       INTEGER NULL REFERENCES actions(id),  -- lie l'event à l'action en cours
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    request_id      TEXT NULL     -- clé X-PXE-Checkpoint-Id : un renvoi n'enregistre pas deux fois
);
CREATE INDEX IF NOT EXISTS idx_machine_events_machine_ts ON machine_events(machine_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_machine_events_action ON machine_events(action_id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_machine_events_request ON machine_events(action_id, request_id)
    WHERE request_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS installations (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id      INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    started_at      DATETIME,
    ended_at        DATETIME,
    install_status  TEXT,
    ansible_status  TEXT,
    ansible_log     TEXT,
    install_log     TEXT,                                 -- log d-i capturé batch POST late_command (LOGCAP01 — limite applicative 5 MB)
    action_id       INTEGER NULL REFERENCES actions(id),  -- action parent (2026-05-16)
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- Catalogue signé reçu depuis l'installation du module. Sans contenu, le catalogue installé fait foi.
CREATE TABLE IF NOT EXISTS application_catalogue (
    id           INTEGER PRIMARY KEY CHECK(id=1),
    engine       TEXT,
    version      TEXT,
    digest       TEXT,
    files_json   TEXT,
    read_at      DATETIME,
    refused_at   DATETIME
);

-- Fiche figée d'une version : ses images, ses fichiers et leurs empreintes ne changent jamais.
CREATE TABLE IF NOT EXISTS application_releases (
    id                    INTEGER PRIMARY KEY AUTOINCREMENT,
    application           TEXT NOT NULL,
    name                  TEXT NOT NULL,
    version               TEXT NOT NULL,
    digest                TEXT NOT NULL,
    images_json           TEXT NOT NULL,
    files_json            TEXT NOT NULL,
    data_compatible_from  TEXT,
    published_at          TEXT,
    created_at            DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(application, version, digest)
);

CREATE TABLE IF NOT EXISTS application_installs (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id          INTEGER REFERENCES machines(id) ON DELETE CASCADE,
    machine_action_id   INTEGER REFERENCES actions(id) ON DELETE CASCADE,
    remote_host_id      INTEGER REFERENCES remote_hosts(id) ON DELETE CASCADE,
    remote_fingerprint  TEXT,
    application         TEXT NOT NULL,
    version             TEXT NOT NULL,
    address             TEXT,
    settings_json       TEXT NOT NULL,
    settings_cipher     TEXT,
    facade_json         TEXT NOT NULL,
    step                TEXT,
    step_status         TEXT,
    status              TEXT NOT NULL DEFAULT 'pending'
                        CHECK(status IN ('pending','running','success','failed','interrupted')),
    reason              TEXT,
    access_cipher       TEXT,
    access_expires_at   INTEGER,
    access_request_id   INTEGER,
    operation           TEXT NOT NULL DEFAULT 'install',
    operation_id        INTEGER,
    update_version      TEXT,
    last_backup         TEXT,
    last_backup_at      DATETIME,
    release_id          INTEGER REFERENCES application_releases(id),
    target_release_id   INTEGER REFERENCES application_releases(id),
    restore_from        TEXT,
    replaced_backup     TEXT,
    kept_version        INTEGER NOT NULL DEFAULT 0 CHECK(kept_version IN (0, 1)),
    requested_by        TEXT,
    failed_step         TEXT,
    steps_json          TEXT,
    created_at          DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    started_at          DATETIME,
    updated_at          DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    ended_at            DATETIME,
    CHECK((machine_id IS NOT NULL AND machine_action_id IS NOT NULL
           AND remote_host_id IS NULL AND remote_fingerprint IS NULL)
       OR (machine_id IS NULL AND machine_action_id IS NULL
           AND remote_host_id IS NOT NULL AND remote_fingerprint IS NOT NULL)),
    CHECK((access_cipher IS NULL) = (access_expires_at IS NULL)),
    UNIQUE(machine_id, machine_action_id, application),
    UNIQUE(remote_host_id, application)
);
-- The existing worker owns a single Ansible execution slot. Claim it atomically.
CREATE UNIQUE INDEX IF NOT EXISTS idx_application_running ON application_installs(status)
    WHERE status='running';
CREATE INDEX IF NOT EXISTS idx_application_pending ON application_installs(id)
    WHERE status='pending';

CREATE TABLE IF NOT EXISTS application_history (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    install_id    INTEGER NOT NULL REFERENCES application_installs(id) ON DELETE CASCADE,
    operation     TEXT NOT NULL,
    status        TEXT NOT NULL,
    from_version  TEXT,
    to_version    TEXT,
    release_id    INTEGER REFERENCES application_releases(id),
    backup        TEXT,
    failed_step   TEXT,
    step          TEXT,
    step_status   TEXT,
    reason        TEXT,
    steps_json    TEXT,
    actor         TEXT,
    started_at    DATETIME,
    ended_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_application_history ON application_history(install_id, id);

-- Le worker, le serveur et la reprise après redémarrage closent une opération : un seul endroit l'inscrit.
CREATE TRIGGER IF NOT EXISTS application_installs_history AFTER UPDATE OF status ON application_installs
WHEN OLD.status='running' AND NEW.status IN ('success','failed','interrupted') BEGIN
    INSERT INTO application_history(install_id,operation,status,from_version,to_version,release_id,backup,
                                    failed_step,step,step_status,reason,steps_json,actor,started_at)
    VALUES (NEW.id,NEW.operation,NEW.status,
            CASE WHEN NEW.operation<>'install' THEN OLD.version END,
            CASE WHEN NEW.status='success' THEN NEW.version ELSE COALESCE(NEW.update_version,OLD.version) END,
            NEW.release_id,
            CASE WHEN NEW.operation='backup' AND NEW.status='success' THEN NEW.last_backup ELSE NEW.replaced_backup END,
            NEW.failed_step,NEW.step,NEW.step_status,NEW.reason,NEW.steps_json,NEW.requested_by,NEW.started_at);
END;

CREATE TABLE IF NOT EXISTS wipes (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id      INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    disks_json      TEXT NOT NULL,                                  -- ex: ["/dev/sda","/dev/nvme0n1"]
    wipe_mode       TEXT NOT NULL,                                  -- 'partial' | 'full'
    wipe_status     TEXT NOT NULL DEFAULT 'pending',                -- pending | running | success | failed
    post_action     TEXT NOT NULL DEFAULT 'poweroff',               -- 'reboot' | 'poweroff' (action après fin)
    started_at      DATETIME,
    ended_at        DATETIME,
    log             TEXT,
    chain_install_config_json TEXT DEFAULT NULL,                    -- snapshot install_config + hostname + domain à appliquer post-wipe (feature wipe→install enchaîné)
    action_id       INTEGER NULL REFERENCES actions(id),            -- action parent (2026-05-16)
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS disk_tests (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id      INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    jobs_json       TEXT NOT NULL,                                  -- [{"disk":"/dev/sda","mode":"smart_short"},...]
    parallel        INTEGER NOT NULL DEFAULT 0,                     -- 0 = séquentiel, 1 = parallèle
    job_status      TEXT NOT NULL DEFAULT 'pending',                -- pending | running | success | failed
    post_action     TEXT NOT NULL DEFAULT 'poweroff',               -- 'reboot' | 'poweroff'
    started_at      DATETIME,
    ended_at        DATETIME,
    log             TEXT,
    results_json    TEXT,                                           -- [{"disk":"/dev/sda","mode":"smart_short","verdict":"passed","bad_blocks":0,"duration_s":120,"completed_at":"..."},...]
    progress_json   TEXT,                                           -- {"/dev/sda":{"mode","phase","pass","pct","bad","elapsed_s","eta_s","updated_at"}} — progression live par disque (agent, ~10 s)
    in_session      INTEGER NOT NULL DEFAULT 0,                     -- 1 = test enchaîné depuis l'attente discovery (sans reboot), post_action 'wait'
    action_id       INTEGER NULL REFERENCES actions(id),            -- action parent (2026-05-16)
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS disk_smart_snapshots (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id      INTEGER NOT NULL,
    test_id         INTEGER NOT NULL,
    serial          TEXT NOT NULL,
    device          TEXT,
    phase           TEXT NOT NULL,
    smart_json      TEXT NOT NULL,
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT uq_disk_smart_snapshots_test_serial_phase UNIQUE (test_id, serial, phase),
    CONSTRAINT fk_disk_smart_snapshots_machine FOREIGN KEY (machine_id) REFERENCES machines(id) ON DELETE CASCADE,
    CONSTRAINT fk_disk_smart_snapshots_test FOREIGN KEY (test_id) REFERENCES disk_tests(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_disk_smart_snapshots_serial_created
    ON disk_smart_snapshots(serial, created_at);

CREATE INDEX IF NOT EXISTS idx_machines_status      ON machines(status);
CREATE INDEX IF NOT EXISTS idx_installations_status ON installations(ansible_status, machine_id);
CREATE INDEX IF NOT EXISTS idx_wipes_pending        ON wipes(wipe_status, machine_id);
CREATE INDEX IF NOT EXISTS idx_disk_tests_pending   ON disk_tests(job_status, machine_id);
CREATE INDEX IF NOT EXISTS idx_wipes_action         ON wipes(action_id);
CREATE INDEX IF NOT EXISTS idx_installations_action ON installations(action_id);
CREATE INDEX IF NOT EXISTS idx_disk_tests_action    ON disk_tests(action_id);

CREATE TRIGGER IF NOT EXISTS machines_updated AFTER UPDATE ON machines BEGIN
    UPDATE machines SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS presets_updated AFTER UPDATE ON presets BEGIN
    UPDATE presets SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.id;
END;

-- Paramètres globaux (key-value). Modifiables à chaud depuis l'UI /settings.
-- Source de vérité runtime ; data.json reste figé au déploiement Ansible.
-- Les clés exposées sont déclarées en const Admin\Models\Setting::KNOWN.
CREATE TABLE IF NOT EXISTS settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_at  DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TRIGGER IF NOT EXISTS settings_updated AFTER UPDATE ON settings BEGIN
    UPDATE settings SET updated_at = CURRENT_TIMESTAMP WHERE key = NEW.key;
END;

-- Init jobs : bootstrap initial du serveur PXE (download Debian, MOK, GRUB, etc.)
-- Distinct de `installations` (qui concerne les machines clientes Ansible-déployées).
-- Les rows sont créées par worker.py au premier démarrage si les volumes sont vides,
-- puis traitées séquentiellement. L'UI /init poll cette table pour afficher le progress.
CREATE TABLE IF NOT EXISTS init_jobs (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    job_type            TEXT NOT NULL,                 -- ex: bootstrap:download_debian
    status              TEXT NOT NULL DEFAULT 'pending',  -- pending | running | success | failed | skipped
    progress_percent    INTEGER NOT NULL DEFAULT 0,    -- 0..100 (informatif, peut rester 0/100 si non instrumenté)
    message             TEXT,                          -- description courte affichée dans l'UI
    log                 TEXT,                          -- stdout/stderr du script bootstrap
    started_at          DATETIME,
    ended_at            DATETIME,
    updated_at          DATETIME,                      -- heartbeat worker (stale watchdog côté UI)
    created_at          DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_init_jobs_pending ON init_jobs(status, id);

-- ---------------------------------------------------------------------------
-- Tables historiquement créées par migrate.php (data-migration) — déplacées
-- ici pour parité avec schema.mysql.sql + bootstrap fresh propre.
-- ---------------------------------------------------------------------------

-- users (Spec B) — auth locale bcrypt
CREATE TABLE IF NOT EXISTS users (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    username        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash   TEXT NOT NULL,
    created_at      DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_login_at   DATETIME,
    is_admin        INTEGER NOT NULL DEFAULT 0 CHECK(is_admin IN (0, 1)),
    enabled         INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0, 1)),
    permissions     INTEGER NOT NULL DEFAULT 0 CHECK(permissions >= 0),
    external        INTEGER NOT NULL DEFAULT 0 CHECK(external IN (0, 1)),
    session_epoch   INTEGER NOT NULL DEFAULT 0,
    managed_password_hash TEXT,
    -- Compte d'un programme : jamais de connexion. Un administrateur crée ses jetons d'API.
    service         INTEGER NOT NULL DEFAULT 0 CHECK(service=0 OR (service=1 AND is_admin=0 AND external=0
        AND password_hash='!' AND COALESCE(managed_password_hash,'!')='!'))
);

CREATE TABLE IF NOT EXISTS api_tokens (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    secret_hash  BLOB NOT NULL UNIQUE CHECK(length(secret_hash) = 32),
    scopes       INTEGER NOT NULL CHECK(scopes > 0),
    created_at   INTEGER NOT NULL DEFAULT (unixepoch()),
    expires_at   INTEGER NOT NULL,
    rotated_at   INTEGER,
    revoked_at   INTEGER
);
CREATE INDEX IF NOT EXISTS api_tokens_owner ON api_tokens(user_id);

-- Clé d'unicité fournie par l'appelant de l'API : la même demande renvoyée rend
-- la même opération au lieu d'en lancer une seconde.
CREATE TABLE IF NOT EXISTS api_requests (
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    request_key  TEXT NOT NULL,
    fingerprint  TEXT NOT NULL,
    action_id    INTEGER NOT NULL UNIQUE REFERENCES actions(id) ON DELETE CASCADE,
    created_at   INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (user_id, request_key)
);

-- Playbooks joués par l'API : la demande est l'adresse appelée, qui dit tout.
-- Une relance déjà en attente répond à plusieurs clés.
CREATE TABLE IF NOT EXISTS api_runs (
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    request_key  TEXT NOT NULL,
    request      TEXT NOT NULL,
    job_id       INTEGER NOT NULL REFERENCES init_jobs(id) ON DELETE CASCADE,
    created_at   INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (user_id, request_key)
);

CREATE TABLE IF NOT EXISTS api_application_requests (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id       INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    request_key   TEXT NOT NULL,
    fingerprint   TEXT NOT NULL,
    install_id    INTEGER NOT NULL REFERENCES application_installs(id) ON DELETE CASCADE,
    UNIQUE(user_id, request_key)
);

-- Identités OpenID Connect liées à un compte local. Le compte est retrouvé
-- par l'émetteur et le sujet, jamais par l'adresse e-mail.
CREATE TABLE IF NOT EXISTS user_identities (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    issuer       TEXT NOT NULL,
    subject      TEXT NOT NULL,
    created_at   INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE(issuer, subject)
);
CREATE INDEX IF NOT EXISTS user_identities_owner ON user_identities(user_id);

-- Groupes transmis par le fournisseur à la dernière connexion de l'identité, tels
-- quels. Les droits d'un compte géré par groupes en sont recalculés.
CREATE TABLE IF NOT EXISTS identity_groups (
    identity_id  INTEGER NOT NULL REFERENCES user_identities(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    PRIMARY KEY(identity_id, name)
);

-- Droits accordés aux membres d'un groupe d'un fournisseur. L'émetteur est noté
-- sans barre oblique finale ; le nom se compare à l'identique.
CREATE TABLE IF NOT EXISTS group_rights (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    issuer       TEXT NOT NULL,
    name         TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 512),
    is_admin     INTEGER NOT NULL DEFAULT 0 CHECK(is_admin IN (0, 1)),
    permissions  INTEGER NOT NULL DEFAULT 0,
    UNIQUE(issuer, name)
);

-- Code remis à une personne refusée : un administrateur le saisit pour lier
-- cette identité à un compte. Ni nom ni e-mail n'est conservé.
CREATE TABLE IF NOT EXISTS identity_requests (
    code_hash    BLOB PRIMARY KEY CHECK(length(code_hash) = 32),
    issuer       TEXT NOT NULL,
    subject      TEXT NOT NULL,
    expires_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS access_events (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    actor        TEXT NOT NULL,
    operation    TEXT NOT NULL,
    target       TEXT NOT NULL,
    created_at   INTEGER NOT NULL DEFAULT (unixepoch())
);

-- os_images — catalogue distros téléchargeables (Spec E)
-- v2 : 1 row par (distro, version_full, arch). `version` legacy = codename
-- Debian (ex "trixie") ; `version_full` (ex "13.4.0") est la source de vérité
-- pour la mineure téléchargée. Une row existe ⇒ admin a explicitement
-- demandé ce téléchargement (pas de pré-seed).
CREATE TABLE IF NOT EXISTS os_images (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    distro              TEXT NOT NULL,
    version             TEXT NOT NULL,                                          -- legacy v1 : codename Debian (trixie). Cohabite avec version_full pour back-compat workers.
    arch                TEXT NOT NULL DEFAULT 'amd64',
    kernel_url          TEXT,                                                   -- nullable : NULL en extract_method='iso_extract' (kernel/initrd extraits de l'ISO ; le chemin netboot est calculé par les templates, ces colonnes sont vestigiales)
    initrd_url          TEXT,                                                   -- nullable : idem kernel_url
    firmware_url        TEXT,
    iso_url             TEXT,                                                   -- v2 : URL ISO si extract_method='iso_extract'
    extract_method      TEXT NOT NULL DEFAULT 'direct',                         -- 'direct' | 'iso_extract'
    enabled             INTEGER NOT NULL DEFAULT 0,
    status              TEXT NOT NULL DEFAULT 'pending',
    progress_percent    INTEGER NOT NULL DEFAULT 0,
    message             TEXT,
    downloaded_at       DATETIME,
    size_bytes          INTEGER,
    error_msg           TEXT,
    minor_version       TEXT,                                                   -- v1 : "13.4" (legacy, encore renseigné par bootstrap:refresh_catalog v1)
    channel             TEXT,                                                   -- 'stable' | 'oldstable' | 'testing' | 'unstable'
    codename            TEXT,                                                   -- v2 : Debian/Ubuntu (trixie, noble). NULL pour Fedora/Alma/etc.
    major               INTEGER,                                                -- v2 : 13, 24, 41 — groupement tableaux picker
    version_full        TEXT,                                                   -- v2 : canonique "13.4.0", "24.04.2", "41" (NULL temporairement après ALTER legacy, NOT NULL en pratique fresh)
    updated_at          DATETIME,
    created_at          DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(distro, version, arch)
);
-- v2 : index UNIQUE additionnel sur version_full (pas UNIQUE direct dans la
-- table pour éviter la contrainte NOT NULL implicite et garder ALTER simple).
CREATE UNIQUE INDEX IF NOT EXISTS idx_os_images_full ON os_images(distro, version_full, arch)
    WHERE version_full IS NOT NULL;

-- catalog_entries — cache des versions disponibles à télécharger (alimenté par
-- bootstrap:refresh_catalog_v2 qui itère sur DistroCatalog::all()). Distinct de
-- `os_images` qui ne contient que ce que l'admin a commandé.
CREATE TABLE IF NOT EXISTS catalog_entries (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    distro              TEXT NOT NULL,
    codename            TEXT,
    major               INTEGER,
    version_full        TEXT NOT NULL,
    channel             TEXT,
    arch                TEXT NOT NULL,
    kernel_url          TEXT,
    initrd_url          TEXT,
    firmware_url        TEXT,
    iso_url             TEXT,
    extract_method      TEXT NOT NULL DEFAULT 'direct',
    discovered_at       DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(distro, version_full, arch)
);
CREATE INDEX IF NOT EXISTS idx_catalog_entries_distro ON catalog_entries(distro, major DESC, version_full DESC);

-- discoveries — cycles hardware discovery (Spec C)
CREATE TABLE IF NOT EXISTS discoveries (
    id                       INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id               INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    started_at               DATETIME,
    ended_at                 DATETIME,
    discovery_status         TEXT NOT NULL DEFAULT 'running',
    last_phase               TEXT,
    ip_addr                  TEXT,
    inventory_snapshot_json  TEXT,
    action_id                INTEGER NULL REFERENCES actions(id),   -- action parent (2026-05-16)
    created_at               DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_discoveries_machine  ON discoveries(machine_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_discoveries_running  ON discoveries(discovery_status, machine_id);
CREATE INDEX IF NOT EXISTS idx_discoveries_action   ON discoveries(action_id);

-- task_phases — phases fines des tâches longues (install Debian, wipe, ansible).
-- Pingées en live depuis les preseeds (early/late_command) et le worker python
-- via GET /api/task-phase pour permettre un suivi temps réel UI (pattern GH Actions).
-- Le couple (task_type, task_id) joue le rôle de FK logique vers installations/wipes
-- (pas de vraie FK car les types pointent vers tables différentes).
CREATE TABLE IF NOT EXISTS task_phases (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    task_type    TEXT NOT NULL,                  -- 'install' | 'wipe' | 'ansible'
    task_id      INTEGER NOT NULL,               -- installations.id ou wipes.id
    phase_key    TEXT NOT NULL,                  -- 'preseed-loaded', 'partman-done', ...
    status       TEXT NOT NULL DEFAULT 'pending',-- pending | running | success | failed | skipped
    started_at   DATETIME,
    ended_at     DATETIME,
    message      TEXT,                           -- ligne descriptive optionnelle
    log_excerpt  TEXT,                           -- dernières lignes log si pertinent
    created_at   DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(task_type, task_id, phase_key)
);
CREATE INDEX IF NOT EXISTS idx_task_phases_lookup ON task_phases(task_type, task_id);

-- Une opération finie ferme ses étapes restées « running » : leur fin n'a pas été
-- reçue, elles passent à « unknown » plutôt qu'à une réussite ou un échec supposés.
CREATE TRIGGER IF NOT EXISTS installations_close_steps AFTER UPDATE OF install_status ON installations
WHEN NEW.install_status IN ('success', 'failed', 'aborted') BEGIN
    UPDATE task_phases SET status = 'unknown'
     WHERE task_type = 'install' AND task_id = NEW.id AND status = 'running';
END;

CREATE TRIGGER IF NOT EXISTS ansible_close_steps AFTER UPDATE OF ansible_status ON installations
WHEN NEW.ansible_status IN ('success', 'failed', 'aborted', 'no_role') BEGIN
    UPDATE task_phases SET status = 'unknown'
     WHERE task_type = 'ansible' AND task_id = NEW.id AND status = 'running';
END;

CREATE TRIGGER IF NOT EXISTS wipes_close_steps AFTER UPDATE OF wipe_status ON wipes
WHEN NEW.wipe_status IN ('success', 'failed', 'aborted') BEGIN
    UPDATE task_phases SET status = 'unknown'
     WHERE task_type = 'wipe' AND task_id = NEW.id AND status = 'running';
END;

-- Les opérations finies avant ces déclencheurs.
UPDATE task_phases SET status = 'unknown'
 WHERE status = 'running' AND CASE task_type
       WHEN 'install' THEN task_id IN (SELECT id FROM installations WHERE install_status IN ('success', 'failed', 'aborted'))
       WHEN 'ansible' THEN task_id IN (SELECT id FROM installations WHERE ansible_status IN ('success', 'failed', 'aborted', 'no_role'))
       WHEN 'wipe' THEN task_id IN (SELECT id FROM wipes WHERE wipe_status IN ('success', 'failed', 'aborted'))
   END;

-- actions — action utilisateur parente (2026-05-16)
-- Regroupe 1 ou plusieurs sous-jobs (wipe, install, discovery, disk_test) sous
-- une entité unique. Le token (hex 64 chars) est injecté dans les templates
-- preseed/wipe.sh/postboot.sh et validé à chaque ping checkpoint.
-- IMPORTANT : PAS de UNIQUE sur (action_id, checkpoint) dans machine_events —
-- la dedup checkpoints est UI-side (spec § Idempotence).
CREATE TABLE IF NOT EXISTS actions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id  INTEGER NOT NULL,
    type        TEXT NOT NULL,
    status      TEXT NOT NULL DEFAULT 'pending',
    token       TEXT NOT NULL UNIQUE,
    created_by  TEXT NULL,
    created_at  TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
    ended_at    TIMESTAMP NULL,
    FOREIGN KEY (machine_id) REFERENCES machines(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_actions_machine ON actions(machine_id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_actions_token ON actions(token);

-- Chaque configuration GRUB servie crée un cycle de boot. selected_menu reste
-- NULL tant que l'entrée GRUB n'a pas signalé son exécution au serveur.
CREATE TABLE IF NOT EXISTS boot_sessions (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id    INTEGER NOT NULL REFERENCES machines(id) ON DELETE CASCADE,
    action_id     INTEGER NULL REFERENCES actions(id) ON DELETE SET NULL,
    mac           TEXT NOT NULL,
    default_menu  TEXT NOT NULL,
    selected_menu TEXT,
    token         TEXT NOT NULL UNIQUE,
    client_ip     TEXT,
    served_at     DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    selected_at   DATETIME
);
CREATE INDEX IF NOT EXISTS idx_boot_sessions_machine ON boot_sessions(machine_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_boot_sessions_action ON boot_sessions(action_id);
