#!/usr/bin/env python3
"""
TWT Deploy — worker daemon multi-job.

Deux types de jobs traités :

1. **Init jobs** (`init_jobs` table) — bootstrap initial du serveur PXE.
   Types : bootstrap:download_debian, bootstrap:generate_mok,
   bootstrap:build_grub, bootstrap:install_pxe_bins, bootstrap:render_templates.
   Créés automatiquement au premier démarrage si les volumes sont vides.

2. **Ansible jobs** (`installations` table) — exécution d'ansible-playbook
   pour les machines clientes provisionnées via PXE. Inchangé depuis la version
   originale.

Les init jobs ont **priorité absolue** sur les ansible jobs (pas de provisioning
client tant que le serveur PXE n'est pas bootstrappé).
"""

import base64
import hashlib
import grp
import json
import ipaddress
import logging
import os
import pwd
import re
import selectors
import shlex
import signal
import socket
import sqlite3
import stat
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from contextlib import contextmanager, nullcontext, suppress
from pathlib import Path
from typing import Callable
from database_selection import select_database
from image_delete import (cleanup_committed, components as image_delete_components,
                          open_image_dir, require_trusted_docker_http_root,
                          require_trusted_http_root, restore_staged, stage_files, validate_files)
from pxe_menu_lock import menu_lock
import remote_hosts

from ansible_vault import (
    VaultLocked,
    ansible_vault_password_fd,
    purge_unlock_dir,
    unlock_pending,
)

DB_PATH = (
    os.environ.get("PXE_DB_PATH")
    or os.environ.get("ORCHESTRATOR_DB")  # legacy 2026-05, gardé pour back-compat
    or "/var/lib/pxe-tools/pxe-tools.sqlite"
)
DB_FALLBACK_PATH = DB_PATH
DB_LEGACY_PATH = '/var/lib/pxe-tools/orchestrator.sqlite'
DB_CONFIG_PATH = '/etc/pxe-tools/db.conf'
WORKDIR = os.environ.get("ANSIBLE_WORKDIR", "/home/ansible/ansible")
POLL_INTERVAL = int(os.environ.get("WORKER_POLL_S", "5"))
SCRIPTS_DIR = os.environ.get("BOOTSTRAP_SCRIPTS_DIR", "/opt/pxe-tools/bootstrap")
TFTP_ROOT = os.environ.get("TFTP_ROOT", "/srv/tftp")
HTTP_ROOT = os.environ.get("HTTP_ROOT", "/srv/http")
MOK_DIR = os.environ.get("MOK_DIR", "/etc/pxe-tools/mok")
DEBIAN_VERSIONS = [v.strip() for v in os.environ.get("DEBIAN_VERSIONS", "bookworm,trixie").split(",") if v.strip()]

# URL locale du controller PHP. Le worker tourne dans le même container
# (appliance unifiée) — loopback HTTP fonctionne et passe le filtre IP du
# InternalApiController (`isLoopback`).
#
# SEC-07 : host hardcodé loopback (pas d'env override possible). Seul le
# path reste configurable via env pour permettre des mocks de test. Refus
# de démarrer si la valeur résultante n'est pas loopback.
CHECKPOINT_API_HOST = "127.0.0.1"
CHECKPOINT_API_PATH = os.environ.get(
    "CHECKPOINT_API_PATH", "/api/internal/checkpoint"
)
CHECKPOINT_API_URL = f"http://{CHECKPOINT_API_HOST}:80{CHECKPOINT_API_PATH}"

# Garde-fou : si quelqu'un override CHECKPOINT_API_HOST en monkey-patch ou
# fork malicieux, on refuse le démarrage. La constante est ré-évaluée ici
# pour capturer un éventuel override post-import.
if CHECKPOINT_API_HOST not in ("127.0.0.1", "::1", "localhost"):
    sys.exit(f"[worker] CHECKPOINT_API_HOST non-loopback refusé: {CHECKPOINT_API_HOST!r}")

# Templates Jinja2 pour le rendu postboot.sh par action.
POSTBOOT_TEMPLATES_DIR = os.environ.get(
    "BOOTSTRAP_TEMPLATES_DIR", "/opt/pxe-tools/templates"
)

# SEC-01 : output dir HORS document root nginx. Les fichiers postboot.sh
# contiennent un token clair — ils ne doivent jamais être servis en static
# par nginx (autoindex énumère, location / sert sans auth). Servis par la
# route PHP /postboot/{id}/postboot.sh après vérification REMOTE_ADDR vs
# dernière IP DHCP loggée pour la MAC de l'action.
POSTBOOT_OUTPUT_DIR = os.environ.get(
    "POSTBOOT_OUTPUT_DIR", "/var/lib/pxe-tools/postboot"
)

# Mapping job_type → (script, message UI, env override).
# env override : dict de variables passées au sous-process (au-dessus de l'env worker).
BOOTSTRAP_JOBS = [
    # Initial bootstrap (auto-enqueued au premier démarrage, idempotent)
    ("bootstrap:install_pxe_bins",   "bootstrap-install-pxe-bins.sh",   "Copie des binaires PXE (lpxelinux.0, shim, modules)", {}),
    ("bootstrap:generate_mok",       "bootstrap-generate-mok.sh",       "Initialisation des clés MOK (Secure Boot)",          {}),
    # Spec E : remplace bootstrap:download_debian — boucle sur os_images.enabled=1
    # depuis la DB sqlite (au lieu de l'env var DEBIAN_VERSIONS).
    ("bootstrap:download_images",    "bootstrap-download-images.sh",    "Téléchargement des images OS",                       {}),
    ("bootstrap:build_grub",         "bootstrap-build-grub.sh",         "Build du GRUB EFI custom signé MOK",                  {}),
    ("bootstrap:render_templates",   "bootstrap-render-templates.sh",   "Génération des menus PXE (BIOS + UEFI)",             {}),
    # Maintenance (déclenchés via UI /settings/regenerate-mok et /settings/rebuild-grub)
    ("bootstrap:regen_mok",          "bootstrap-generate-mok.sh",       "Régénération de la clé MOK",                          {"REGEN": "1"}),
    ("bootstrap:rebuild_grub",       "bootstrap-build-grub.sh",         "Reconstruction du GRUB EFI",                          {"REBUILD": "1"}),
    # Lot 3 Spec B : appliquer une nouvelle conf au runtime (utile après wizard
    # ou changement de paramètres réseau dans /settings).
    ("bootstrap:restart_dnsmasq",    "bootstrap-restart-dnsmasq.sh",    "Génère et applique la configuration réseau",         {}),
    # Native-only, explicit administrator request; never auto-enqueued.
    ("system:release_nginx_port", "bootstrap-release-nginx-port.sh", "Libération du port HTTP", {}),
    # Refresh catalogue Debian (v1) : parse Release files (minor_version), découvre
    # nouvelles releases majeures, valide les URLs. Déclenché par bouton UI
    # sur /settings/images, jamais auto-enqueued au démarrage.
    ("bootstrap:refresh_catalog",    "bootstrap-refresh-catalog.sh",    "Refresh du catalogue Debian",                         {}),
    # Refresh catalogue v2 : itère sur DistroCatalog::all() (Debian + 5 autres
    # distros), peuple catalog_entries. Remplace v1 dans la nouvelle UI.
    ("bootstrap:refresh_catalog_v2", "bootstrap-refresh-catalog-v2.sh", "Refresh du catalogue multi-distros",                  {}),
    ("bootstrap:auto_refresh_catalog_v2", "bootstrap-refresh-catalog-v2.sh", "Actualisation automatique du catalogue",          {}),
]

AUTO_REFRESH_JOB_TYPE = "bootstrap:auto_refresh_catalog_v2"
MANUAL_REFRESH_JOB_TYPES = ("bootstrap:refresh_catalog", "bootstrap:refresh_catalog_v2")


# ============================================================================
# DB helpers
# ============================================================================

@contextmanager
def db_connect():
    """Context manager qui ouvre une connexion SQLite, gère commit/rollback
    ET ferme la connexion à la sortie.

    Le pattern `with sqlite3.connect(...) as db:` natif ne ferme PAS la
    connexion à la fin du bloc — il commit/rollback la transaction. Sans
    fermeture explicite, le worker (process long-running) accumule des
    file descriptors sur la DB à chaque appel → fuite jusqu'à blocage
    SQLite (database locked) quand le journal traîne après un crash.

    Cette version explicite garantit que la connection est close() même
    en cas d'exception.

    AUTO-COMMIT ON CONTEXT EXIT : conn.commit() est appelé automatiquement
    à la sortie du bloc `with db_connect() as db:` (sauf exception → rollback).
    Ne pas appeler db.commit() explicitement dans le corps du bloc — redondant."""
    conn = sqlite3.connect(DB_PATH, timeout=30)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA foreign_keys = ON")
    # WAL : readers (FPM/PHP servant l'UI) ne sont plus bloqués par les
    # writers (worker en flot continu pendant un install ansible). Mode
    # persistant côté DB ; ce PRAGMA est noop une fois posé.
    conn.execute("PRAGMA journal_mode = WAL")
    conn.execute("PRAGMA busy_timeout = 5000")
    try:
        yield conn
        conn.commit()
    except Exception:
        conn.rollback()
        raise
    finally:
        conn.close()


def now() -> str:
    # UTC pour cohérence avec SQLite CURRENT_TIMESTAMP (utilisé par
    # InitGuard::listJobs pour calculer l'âge des heartbeat).
    return time.strftime("%Y-%m-%d %H:%M:%S", time.gmtime())


# ============================================================================
# Init jobs (bootstrap server PXE)
# ============================================================================

def needs_bootstrap() -> bool:
    """Heuristique : si grubx64.efi ou lpxelinux.0 manquent → bootstrap requis."""
    return not (
        os.path.isfile(os.path.join(TFTP_ROOT, "grubx64.efi"))
        and os.path.isfile(os.path.join(TFTP_ROOT, "lpxelinux.0"))
    )


INITIAL_JOB_TYPES = (
    "bootstrap:install_pxe_bins",
    "bootstrap:generate_mok",
    # bootstrap:download_images n'est plus enqueué automatiquement : les images
    # OS sont gérées indépendamment via /settings/images (catégorie image_downloads
    # ci-dessous). Conservé dans BOOTSTRAP_JOBS pour rétro-compat des rows legacy.
    "bootstrap:build_grub",
    "bootstrap:render_templates",
)


def enqueue_initial_bootstrap() -> None:
    """Enqueue uniquement les jobs INITIAL_JOB_TYPES (pas regen_mok/rebuild_grub
    qui sont déclenchés manuellement via UI). Skip si déjà présent en
    pending/running/success."""
    with db_connect() as db:
        existing = {row["job_type"] for row in db.execute(
            "SELECT job_type FROM init_jobs WHERE status IN ('pending', 'running', 'success')"
        )}
        for job_type, _, message, _ in BOOTSTRAP_JOBS:
            if job_type not in INITIAL_JOB_TYPES:
                continue
            if job_type not in existing:
                db.execute(
                    "INSERT INTO init_jobs (job_type, status, message) VALUES (?, 'pending', ?)",
                    (job_type, message),
                )
                print(f"[worker] enqueued {job_type}", flush=True)


def fetch_pending_init_job(vault_locked: bool = False) -> dict | None:
    # Un playbook sans déverrouillage reste pending : il ne doit pas bloquer
    # les autres init jobs (bootstrap, images) qui passent devant lui.
    vault_filter = ""
    if vault_locked:
        # Disabled Ansible requests must be claimed so the dispatcher can
        # report their refusal instead of leaving them pending forever.
        if is_ansible_enabled():
            vault_filter += ("AND job_type NOT GLOB 'machine:ansible_redeploy:*' "
                             "AND job_type NOT GLOB 'remote:provision:*' ")
    with db_connect() as db:
        # Dépendance build_grub → generate_mok : build_grub signe le binaire GRUB
        # avec /etc/pxe-tools/mok/MOK.key, produite par generate_mok. Au factory
        # reset, le wizard peut enqueuer build_grub AVANT que le job de reset
        # n'enqueue generate_mok (id plus bas) ; piochés en FIFO (ORDER BY id),
        # build_grub passait alors AVANT et échouait « MOK.key absent ». On ne le
        # pioche donc PAS tant qu'un generate_mok est pending/running → il attend
        # que la clé existe. Défensif : indépendant de l'ordre/source d'enqueue.
        row = db.execute(
            "SELECT * FROM init_jobs WHERE status = 'pending' "
            "AND NOT (job_type = 'bootstrap:build_grub' AND EXISTS ("
            "    SELECT 1 FROM init_jobs WHERE job_type = 'bootstrap:generate_mok' "
            "    AND status IN ('pending', 'running'))) "
            "AND NOT (job_type = ? AND ("
            "    EXISTS (SELECT 1 FROM machines WHERE status IN ('installing', 'wiping', 'testing')) "
            " OR EXISTS (SELECT 1 FROM actions WHERE status IN ('pending', 'running')) "
            " OR EXISTS (SELECT 1 FROM init_jobs WHERE job_type IN (?, ?) "
            "            AND status IN ('pending', 'running')))) "
            + vault_filter +
            "ORDER BY id LIMIT 1",
            (AUTO_REFRESH_JOB_TYPE, *MANUAL_REFRESH_JOB_TYPES),
        ).fetchone()
        return dict(row) if row else None


def update_init_job(job_id: int, **fields) -> None:
    if not fields:
        return
    cols = ", ".join(f"{k} = ?" for k in fields)
    values = list(fields.values()) + [job_id]
    with db_connect() as db:
        db.execute(f"UPDATE init_jobs SET {cols} WHERE id = ?", values)


def append_init_log(job_id: int, chunk: str) -> None:
    """Append déjà-bufferisé (chunk = batch de lignes). Une seule UPDATE SQLite."""
    if not chunk:
        return
    with db_connect() as db:
        db.execute(
            "UPDATE init_jobs SET log = COALESCE(log, '') || ?, updated_at = ? WHERE id = ?",
            (chunk, now(), job_id),
        )


def reap_running_zombies() -> int:
    """Au démarrage du worker, reclasse en 'failed' les jobs laissés 'running'
    par un précédent crash/restart. Sans ça, les zombies persistent
    indéfiniment et bloquent la file (fetch_pending ne les voit pas)."""
    with db_connect() as db:
        resumed = db.execute(
            "UPDATE init_jobs SET status='pending', updated_at=? "
            "WHERE status='running' AND job_type GLOB 'image:delete:[0-9]*'", (now(),)
        ).rowcount
        cur = db.execute(
            "UPDATE init_jobs "
            "SET status='failed', ended_at=?, updated_at=?, "
            "    message=COALESCE(message, '') || ' [reaper: worker redémarré]' "
            "WHERE status='running'",
            (now(), now()),
        )
        return cur.rowcount + resumed


# Batch log : flush en DB toutes les FLUSH_INTERVAL_S secondes OU
# toutes les FLUSH_MAX_LINES lignes (whichever first). Évite la lock
# contention SQLite face au PHP qui poll en parallèle (pas de WAL).
FLUSH_INTERVAL_S = 2.0
FLUSH_MAX_LINES = 50


def _read_image_delete_signal(process: subprocess.Popen, expected: bytes) -> None:
    if process.stdout is None:
        raise ValueError('missing deletion response')
    selector = selectors.DefaultSelector()
    try:
        selector.register(process.stdout, selectors.EVENT_READ)
        if not selector.select(timeout=15) or os.read(process.stdout.fileno(), 64) != expected:
            raise ValueError('deletion reservation failed')
    finally:
        selector.close()


def run_image_delete(job: dict) -> None:
    """Stage fixed files as root while an unprivileged child holds the lock."""
    job_id = job.get('id')
    match = re.fullmatch(r'image:delete:([1-9][0-9]{0,18})', str(job.get('job_type', '')))
    if type(job_id) is not int or job_id <= 0 or match is None:
        if isinstance(job_id, int) and job_id > 0:
            update_init_job(job_id, status='failed', message='Demande de suppression invalide.', ended_at=now(), updated_at=now())
        return
    image_id = int(match.group(1))
    with db_connect() as db:
        claimed = db.execute("UPDATE init_jobs SET status='running', started_at=?, updated_at=? "
                             "WHERE id=? AND job_type=? AND status='pending' AND log=?",
                             (now(), now(), job_id, job['job_type'], job.get('log'))).rowcount
    if claimed != 1:
        return
    fd = None
    process = None
    try:
        if os.geteuid() != 0:
            raise ValueError('root worker required for protected paths')
        if os.environ.get('PXE_SERVICE_MANAGER') == 'systemd':
            require_trusted_http_root(HTTP_ROOT)
        elif os.environ.get('PXE_SERVICE_MANAGER') == 's6':
            require_trusted_docker_http_root(HTTP_ROOT)
        else:
            raise ValueError('image deletion requires a verified service manager')
        parts = image_delete_components(job['log'], image_id)
        fd = open_image_dir(HTTP_ROOT, parts)
        validate_files(fd, job_id)
        with db_connect() as db:
            row = db.execute('SELECT id,distro,version,version_full,arch FROM os_images WHERE id=?', (image_id,)).fetchone()
        if row is not None:
            if dict(row) != json.loads(job['log']):
                raise ValueError('image changed after request')
            restore_staged(fd, job_id)
            # Give the unprivileged child only the parent's selected database.
            account = pwd.getpwnam('www-data')
            if account.pw_uid == 0 or account.pw_gid == 0:
                raise ValueError('invalid web account')
            if os.environ.get('PXE_RUST_GUIDED') == '1':
                command = ['/usr/lib/pxe-tools/pxe-tools-server', '--reserve-image-deletion']
            else:
                from worker_legacy import image_deletion_command

                command = image_deletion_command()
            env = {'PATH': '/usr/sbin:/usr/bin:/sbin:/bin', 'LANG': 'C.UTF-8',
                   'PXE_HTTP_ROOT': HTTP_ROOT, 'HTTP_ROOT': HTTP_ROOT}
            process = subprocess.Popen([*command, str(image_id), str(job_id), DB_PATH],
                                       env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                       stderr=subprocess.DEVNULL, user=account.pw_uid,
                                       group=account.pw_gid, extra_groups=())
            _read_image_delete_signal(process, b'READY\n')
            stage_files(fd, job_id)
            if process.stdin is None:
                raise ValueError('missing deletion control pipe')
            process.stdin.write(b'COMMIT\n'); process.stdin.flush(); process.stdin.close()
            _read_image_delete_signal(process, b'COMMITTED\n')
            if process.wait(timeout=10) != 0:
                raise ValueError('deletion child failed')
            with db_connect() as db:
                if db.execute('SELECT 1 FROM os_images WHERE id=?', (image_id,)).fetchone() is not None:
                    raise ValueError('image deletion was not committed')
        # Once the SQL row is gone, remove only this job's staged files.
        cleanup_committed(fd, job_id)
        update_init_job(job_id, status='success', message='Image et fichiers locaux supprimés.',
                        ended_at=now(), updated_at=now(), progress_percent=100)
    except (OSError, ValueError, TypeError, KeyError, json.JSONDecodeError, subprocess.SubprocessError):
        if process is not None:
            if process.stdin and not process.stdin.closed:
                process.stdin.close()
            if process.poll() is None:
                process.terminate()
                try: process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill(); process.wait()
        # Roll back staged names only when SQLite kept the image. If it
        # committed, retain the staged files for a safe idempotent retry.
        try:
            with db_connect() as db:
                still_exists = db.execute('SELECT id FROM os_images WHERE id=?', (image_id,)).fetchone() is not None
            if still_exists:
                restore_staged(fd, job_id)
        except (OSError, ValueError, sqlite3.Error):
            pass
        update_init_job(job_id, status='failed', message='Suppression refusée ou interrompue ; fichiers conservés pour vérification.',
                        ended_at=now(), updated_at=now())
    finally:
        if process is not None and process.stdout is not None:
            process.stdout.close()
        if fd is not None:
            os.close(fd)


def run_bootstrap_job(job: dict) -> None:
    """Exécute le script shell associé au job_type. Batch les writes log
    pour ne pas saturer SQLite. Heartbeat updated_at à chaque flush."""
    job_id = job["id"]
    job_type = job["job_type"]
    if (os.environ.get("PXE_RUST_GUIDED") == "1"
            and job_type in ("system:nginx_reload", "system:release_nginx_port")):
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(),
                        message="Tâche historique Nginx. Consultez l’état du serveur Rust.")
        return

    if job_type.startswith('image:delete:'):
        run_image_delete(job)
        return

    preset_job = job_type.startswith(("preset:push_github:", "preset:delete_github:", "preset:pull_github"))
    optional_ansible_job = (job_type == "ansible_repo:pull"
                            or job_type.startswith(("machine:ansible_redeploy:", "action:ansible_retry:",
                                                    "remote:")))
    if (preset_job and not preset_git_enabled()) or (optional_ansible_job and not is_ansible_enabled()):
        message = ("Synchronisation Git désactivée ou dépôt absent."
                   if preset_job else "Module Ansible désactivé ; aucune synchronisation ou exécution.")
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(), message=message)
        return

    # Handlers Python (jobs sans script shell associé).
    if job_type.startswith("preset:push_github:"):
        run_preset_push_github(job)
        return
    if job_type.startswith("preset:delete_github:"):
        run_preset_delete_github(job)
        return
    if job_type == "preset:pull_github" or job_type.startswith("preset:pull_github:"):
        run_preset_pull_github(job)
        return
    if job_type == "bootstrap:cleanup_per_mac_files":
        run_cleanup_per_mac_files(job)
        return
    if job_type == "system:factory_reset_wipe":
        run_factory_reset_wipe_job(job)
        return
    if job_type.startswith("action:render_postboot:"):
        run_render_postboot_job(job)
        return
    if (job_type.startswith(("action:reboot:", "machine:reboot:", "machine:shutdown:"))
            and os.environ.get("PXE_RUST_GUIDED") == "1"):
        subprocess.run(
            ["/usr/lib/pxe-tools/pxe-tools-server", "--run-power-job", DB_PATH, str(job_id)],
            check=True, timeout=20,
        )
        return
    if job_type.startswith("action:reboot:"):
        run_reboot_job(job)
        return
    if job_type.startswith("action:ansible_retry:"):
        if os.environ.get("PXE_RUST_GUIDED") == "1":
            subprocess.run(
                ["/usr/lib/pxe-tools/pxe-tools-server", "--run-ansible-retry", DB_PATH, str(job_id)],
                check=True, timeout=15,
            )
            return
        run_ansible_retry_job(job)
        return
    if job_type.startswith("machine:reboot:"):
        run_machine_power_job(job, verb="reboot")
        return
    if job_type.startswith("machine:shutdown:"):
        run_machine_power_job(job, verb="poweroff")
        return
    if job_type.startswith("machine:ansible_redeploy:"):
        run_ansible_redeploy_job(job)
        return
    if job_type.startswith("remote:verify:"):
        run_remote_verify_job(job)
        return
    if job_type.startswith("remote:provision:"):
        run_remote_provision_job(job)
        return
    if job_type == "ansible_repo:pull":
        run_ansible_repo_pull_job(job)
        return
    if job_type == "system:nginx_reload":
        from worker_legacy import run_nginx_reload_job

        run_nginx_reload_job(job, update_init_job, now)
        return

    entry = next(((s, e) for t, s, _, e in BOOTSTRAP_JOBS if t == job_type), None)
    if not entry:
        update_init_job(job_id, status="failed", message="Type de tâche inconnu ou non disponible.", ended_at=now(), updated_at=now())
        return
    script_name, env_override = entry
    if os.environ.get("PXE_RUST_GUIDED") == "1" and job_type.startswith("bootstrap:"):
        subprocess.run([
            "/usr/lib/pxe-tools/pxe-tools-server", "--run-bootstrap-job",
            DB_PATH, str(job_id), SCRIPTS_DIR,
        ], check=True)
        return

    script_path = os.path.join(SCRIPTS_DIR, script_name)
    if not os.path.isfile(script_path):
        update_init_job(job_id, status="failed", message=f"Script introuvable : {script_path}", ended_at=now(), updated_at=now())
        return

    if job_type == AUTO_REFRESH_JOB_TYPE:
        if not start_auto_catalog_refresh(job_id):
            return
    else:
        update_init_job(job_id, status="running", started_at=now(), updated_at=now(), progress_percent=10)
    env_summary = " ".join(f"{k}={v}" for k, v in env_override.items()) if env_override else ""
    header = f"[worker] $ {env_summary} {shlex.quote(script_path)}\n".strip() + "\n"

    # Job-aware env : permet aux scripts (bootstrap-download-images.sh)
    # d'écrire eux-mêmes dans init_jobs (progress_percent, message) via le
    # side-channel SQLite, sans repasser par stdout.
    proc_env = {**os.environ, **env_override, "WORKER_JOB_ID": str(job_id)}
    try:
        proc = subprocess.Popen(
            ["/bin/bash", script_path],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            bufsize=1,
            env=proc_env,
        )
    except Exception as e:
        append_init_log(job_id, header + f"[worker] Échec lancement : {e}\n")
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now())
        return

    assert proc.stdout is not None
    buffer = [header]
    last_flush = time.monotonic()

    def flush() -> None:
        nonlocal buffer, last_flush
        if buffer:
            append_init_log(job_id, "".join(buffer))
            buffer = []
        last_flush = time.monotonic()

    try:
        for line in proc.stdout:
            buffer.append(line)
            elapsed = time.monotonic() - last_flush
            if len(buffer) >= FLUSH_MAX_LINES or elapsed >= FLUSH_INTERVAL_S:
                flush()
        rc = proc.wait()
    finally:
        # Garantit qu'on n'oublie pas les dernières lignes même en cas
        # d'exception (e.g. KeyboardInterrupt remontant).
        try:
            flush()
        finally:
            proc.stdout.close()

    final = "success" if rc == 0 else "failed"
    append_init_log(job_id, f"\n[worker] exit code = {rc}\n")
    update_init_job(job_id, status=final, ended_at=now(), updated_at=now(), progress_percent=100 if rc == 0 else 0)
    if job_type == AUTO_REFRESH_JOB_TYPE and final == "success":
        db_set_setting("catalog_auto_refresh_last_at", str(int(time.time())))
    print(f"[worker] {job_type} → {final}", flush=True)


# ============================================================================
# Handlers Python (jobs sans script shell)
# ============================================================================

def _git_ssh_cmd() -> str:
    """Use verified SSH host keys and an optionally configured Git identity."""
    args = ["ssh", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes"]
    key = os.environ.get("PXE_GIT_SSH_KEY", "").strip()
    if key:
        args += ["-i", key, "-o", "IdentitiesOnly=yes"]
    return shlex.join(args)


def _wizard_git_env() -> dict:
    env = {**os.environ, "GIT_SSH_COMMAND": _git_ssh_cmd(), "GIT_TERMINAL_PROMPT": "0",
           "GIT_ALLOW_PROTOCOL": "https:ssh", "GIT_NO_REPLACE_OBJECTS": "1", "GIT_NO_LAZY_FETCH": "1"}
    for key in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR"):
        env.pop(key, None)
    return env


def _bounded_git_probe(command: list[str], env: dict, timeout: int) -> bytes:
    deadline = time.monotonic() + timeout
    output = bytearray()
    with subprocess.Popen(command, cwd="/", env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, start_new_session=True) as process:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                while True:
                    if not selector.select(max(0, deadline - time.monotonic())):
                        raise TimeoutError("Git discovery timed out")
                    chunk = os.read(process.stdout.fileno(), 8192)
                    if not chunk:
                        break
                    output.extend(chunk)
                    if len(output) > 256 * 1024:
                        raise ValueError("Git discovery output exceeds the limit")
            if process.wait(timeout=max(0, deadline - time.monotonic())) != 0:
                raise ValueError("Git discovery failed")
        except (OSError, ValueError, subprocess.SubprocessError):
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            raise
    return bytes(output)


def _wizard_git_result(repository: str, branch: str = "", profile: str = "", current=lambda: True) -> dict:
    ssh = repository.startswith(("ssh://", "git@"))
    if not (ssh or repository.startswith("https://")):
        return {"state": "failed"}
    key = os.environ.get("PXE_GIT_SSH_KEY", "").strip()
    if ssh and key and not os.path.isfile(key):
        return {"state": "ssh_unavailable"}
    try:
        env = _wizard_git_env()
        output = _bounded_git_probe(["git", "ls-remote", "--symref", "--", repository, "HEAD", "refs/heads/*"], env, 10)
    except FileNotFoundError:
        return {"state": "git_unavailable"}
    except (OSError, ValueError, subprocess.SubprocessError):
        return {"state": "failed"}
    branches = {}
    default_branch = None
    for line in output.splitlines():
        value, _, ref = line.partition(b"\t")
        prefix = b"refs/heads/"
        if ref == b"HEAD" and value.startswith(b"ref: " + prefix):
            default_branch = value.removeprefix(b"ref: " + prefix).decode("ascii", errors="replace")
        if ref.startswith(prefix) and re.fullmatch(rb"[0-9a-f]{40}|[0-9a-f]{64}", value):
            name = ref.removeprefix(prefix)
            if len(name) <= 255 and re.fullmatch(rb"[A-Za-z0-9][A-Za-z0-9_./-]*", name):
                branches[name.decode("ascii")] = value.decode("ascii")
    if len(branches) > 512:
        return {"state": "failed"}
    result = {"state": "ready", "branches": sorted(branches), "default_branch": default_branch}
    selected = branch or default_branch
    if selected not in branches or not current():
        return result
    try:
        with tempfile.TemporaryDirectory(prefix="pxe-git-discovery-") as temporary:
            scope = _repository_scope_module()
            scope._branch(selected, env)
            # Keep the shallow pack bounded even if the server advertises a very large tree.
            limit_file_size = """import os, resource, sys
limit = 64 * 1024 * 1024
resource.setrlimit(resource.RLIMIT_FSIZE, (limit, limit))
os.execvp(sys.argv[1], sys.argv[1:])
"""
            _bounded_git_probe([
                sys.executable, "-c", limit_file_size,
                "git", "-c", "fetch.unpackLimit=1", "clone", "--no-checkout", "--single-branch", "--no-tags",
                "--depth=1", "--filter=blob:limit=131073", "--branch", selected, "--", repository, temporary,
            ], env, 12)
            state, profiles = scope.discover_profiles(temporary, branches[selected], env, profile)
    except (OSError, ValueError, subprocess.SubprocessError):
        state, profiles = "unavailable", []
    return {**result, "inspected_branch": selected, "profile_state": state, "profiles": profiles}


def process_wizard_git_probe() -> None:
    key = "rust_wizard_git_probe"
    with db_connect() as db:
        row = db.execute("""
            SELECT value FROM settings WHERE key=? AND updated_at >= datetime('now', '-5 minutes')
            AND NOT EXISTS (SELECT 1 FROM settings WHERE key='wizard_completed' AND value='1')
        """, (key,)).fetchone()
        if row is None:
            return
        original = row["value"]
        probe = json.loads(original)
        if probe["state"] != "pending":
            return
        claimed = json.dumps({**probe, "state": "running"})
        if db.execute("UPDATE settings SET value=? WHERE key=? AND value=?", (claimed, key, original)).rowcount != 1:
            return
    def current():
        with db_connect() as check:
            return check.execute("""
                SELECT 1 FROM settings WHERE key=? AND value=? AND updated_at >= datetime('now', '-5 minutes')
            """, (key, claimed)).fetchone() is not None

    result = json.dumps({**probe, **_wizard_git_result(
        probe["repository"], probe.get("requested_branch", ""), probe.get("requested_profile", ""), current)})
    with db_connect() as db:
        db.execute("UPDATE settings SET value=? WHERE key=? AND value=?", (result, key, claimed))


def _open_workspace(*, create: bool = False) -> tuple[int, bool]:
    """Open WORKDIR one component at a time; also tell whether only root controls that path.

    A link is followed only where root alone can place one.
    """
    names = os.path.abspath(WORKDIR).split("/")[1:]
    directory = os.open("/", os.O_RDONLY | os.O_DIRECTORY)
    private, links = True, 0
    try:
        while True:
            info = os.fstat(directory)
            shared = info.st_mode & 0o022
            closed = info.st_uid == 0 and not shared
            # In a sticky directory such as /tmp, others cannot replace what root created.
            private = private and info.st_uid == 0 and (not shared or bool(names and info.st_mode & stat.S_ISVTX))
            if not names:
                return directory, private
            name = names.pop(0)
            try:
                found = os.lstat(name, dir_fd=directory)
            except FileNotFoundError:
                if not create:
                    raise
                os.mkdir(name, 0o755, dir_fd=directory)
                found = os.lstat(name, dir_fd=directory)
            if stat.S_ISLNK(found.st_mode):
                links += 1
                if not closed or links > 40:
                    raise ValueError("Lien symbolique refusé dans le chemin du dépôt Ansible")
                target = os.readlink(name, dir_fd=directory)
                names = [part for part in target.split("/") if part not in ("", ".")] + names
                if not target.startswith("/"):
                    continue
                following = os.open("/", os.O_RDONLY | os.O_DIRECTORY)
            else:
                following = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=directory)
            os.close(directory)
            directory = following
    except BaseException:
        os.close(directory)
        raise


def _mount_points() -> set[str]:
    with open("/proc/self/mountinfo") as mounts:
        return {re.sub(r"\\([0-7]{3})", lambda code: chr(int(code[1], 8)), line.split()[4]) for line in mounts}


def _require_owner(directory: int, uid: int, gid: int, name: str) -> None:
    owner = os.fstat(directory).st_uid
    if owner != uid:
        raise ValueError(f"Le dépôt Ansible appartient au compte {owner} et non à {name} : lancer "
                         f"« chown -R {uid}:{gid} {shlex.quote(WORKDIR)} » sur le serveur ou dans son conteneur")


def _hand_over_workspace(directory: int, uid: int, gid: int) -> None:
    """Give the account what an earlier version, running Git as root, left in its checkout.

    Git left everything readable by all. Whatever root keeps private, mounts there or names
    twice did not come from it and stays with root, like links.
    """
    top, mounted = os.path.realpath(f"/proc/self/fd/{directory}"), _mount_points()
    device = os.fstat(directory).st_dev
    if os.fstat(directory).st_uid == 0:
        os.fchown(directory, uid, gid)
    for place, folders, files, parent in os.fwalk(".", dir_fd=directory, follow_symlinks=False):
        folders[:] = [name for name in folders if os.path.normpath(os.path.join(top, place, name)) not in mounted]
        for name in folders + files:
            try:
                info = os.lstat(name, dir_fd=parent)
                if info.st_uid != 0 or not (stat.S_ISDIR(info.st_mode) or stat.S_ISREG(info.st_mode)):
                    continue
                item = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
            except OSError:
                continue
            try:
                info = os.fstat(item)
                if info.st_dev == device and info.st_uid == 0 and info.st_mode & 0o004 and (
                        stat.S_ISDIR(info.st_mode) or stat.S_ISREG(info.st_mode) and info.st_nlink == 1):
                    os.fchown(item, uid, gid)
            except OSError as error:
                logging.warning("Dépôt Ansible : propriétaire de %s inchangé : %s", name, error)
            finally:
                os.close(item)


_handed_over: set[tuple[str, int]] = set()


def _workspace_identity(*, create: bool = False, change: bool = False) -> tuple[dict, str | None]:
    """The account that owns the Ansible checkout, and its home."""
    # The console also reads the playbooks of this directory.
    if os.geteuid() != 0:
        return {"umask": 0o022}, None
    # A native package always sets PXE_ANSIBLE_HOME, even without its optional Ansible module.
    native = os.environ.get("PXE_ANSIBLE_MODE") == "system" or "PXE_ANSIBLE_HOME" in os.environ
    name = "pxe-tools-ansible" if native else "ansible"
    directory, private = _open_workspace(create=create)
    try:
        try:
            home = pwd.getpwnam(name).pw_dir
        except KeyError:
            if not private:
                raise ValueError("Compte Ansible local indisponible pour le dépôt Git") from None
            return {"umask": 0o022}, None
        uid, gid, options = ansible_execution_identity(name)
        if (WORKDIR, uid) not in _handed_over:
            _hand_over_workspace(directory, uid, gid)
            _handed_over.add((WORKDIR, uid))
        if change:
            _require_owner(directory, uid, gid, name)
        return {**options, "umask": 0o022}, home
    finally:
        os.close(directory)


def _ssh_endpoint(url: str) -> tuple[str, str | None, str] | None:
    """Destination, port and path that Git asks ssh for, or None for another protocol."""
    match = re.fullmatch(r"ssh://((?:[^@/]+@)?(?:\[[^\]/]+\]|[^:/]+))(?::([0-9]*))?(/.+)", url)
    if match:
        destination, port, path = match.groups()
        path = urllib.parse.unquote(path)
        return re.sub(r"[\[\]]", "", destination), port, path[1:] if path.startswith("/~") else path
    match = re.fullmatch(r"(git@[A-Za-z0-9._-]+):(.+)", url)
    return (match[1], None, match[2]) if match else None


@contextmanager
def _ssh_access(url: str, options: dict):
    """Let the checkout's account read `url` over SSH while the key stays with root.

    Yields the environment for Git. Only reading this repository is possible.
    """
    endpoint = _ssh_endpoint(url)
    if endpoint is None:
        yield {}
        return
    destination, port, path = endpoint
    quoted = "'" + path.replace("'", "'\\''").replace("!", "'\\!'") + "'"
    command = [*shlex.split(_git_ssh_cmd()), "-o", "SendEnv=GIT_PROTOCOL", *(["-p", port] if port else []),
               "--", destination, "git-upload-pack " + quoted]

    # The account may open connections and leave them silent, or keep a transport running.
    closed, places, transports = threading.Event(), threading.BoundedSemaphore(8), []

    def answer(connection: socket.socket) -> None:
        try:
            relay(connection)
        except OSError:
            pass
        finally:
            places.release()

    def relay(connection: socket.socket) -> None:
        with connection:
            connection.settimeout(5)
            message, descriptors, _, _ = socket.recv_fds(connection, 65536, 3)
            try:
                asked, service = json.loads(message)
                if len(descriptors) != 3 or asked != destination or shlex.split(service) != ["git-upload-pack", path]:
                    raise ValueError("unexpected repository")
                process = subprocess.Popen(command, stdin=descriptors[0], stdout=descriptors[1],
                                           stderr=descriptors[2], env={**os.environ, "GIT_PROTOCOL": "version=2"})
                transports.append(process)
                if closed.is_set():
                    process.kill()
            except (OSError, ValueError, TypeError):
                connection.sendall(b"128")
                return
            finally:
                for descriptor in descriptors:
                    os.close(descriptor)
            connection.sendall(str(process.wait() & 0xff).encode())

    def listen(listener: socket.socket) -> None:
        while True:
            places.acquire()
            try:
                connection, _ = listener.accept()
            except OSError:
                places.release()
                if closed.wait(0.1):
                    return
                continue
            threading.Thread(target=answer, args=(connection,), daemon=True).start()

    with tempfile.TemporaryDirectory(prefix="pxe-git-") as directory, socket.socket(socket.AF_UNIX) as listener:
        address = os.path.join(directory, "ssh")
        listener.bind(address)
        os.chmod(address, 0o600)
        if "user" in options:
            os.chmod(directory, 0o711)
            os.chown(address, options["user"], options["group"])
        listener.listen()
        threading.Thread(target=listen, args=(listener,), daemon=True).start()
        try:
            yield {"PXE_GIT_SSH_SOCKET": address, "GIT_SSH_VARIANT": "ssh",
                   "GIT_SSH_COMMAND": shlex.join([sys.executable, _WORKSPACE_HELPER, "--ssh"])}
        finally:
            closed.set()
            # Closing a socket does not wake a thread blocked in accept().
            with suppress(OSError):
                listener.shutdown(socket.SHUT_RDWR)
            for process in list(transports):
                process.kill()


_WORKSPACE_HELPER = os.path.join(os.path.dirname(os.path.abspath(__file__)), "repository_scope.py")
# Seconds left to the account, which could otherwise hold the worker: a transfer may be long.
_WORKSPACE_DELAY, _WORKSPACE_TRANSFER = 120, 1800


def _workspace(operation: str, *, log_lines: list[str] | None = None, **arguments):
    """Run one operation of repository_scope.py in the checkout, as the account that owns it."""
    try:
        options, home = _workspace_identity(
            create=operation == "clone", change=operation in ("clone", "pull", "commit"))
    except (OSError, RuntimeError) as error:
        raise ValueError(str(error)) from error
    env = {key: value for key, value in os.environ.items()
           if key in ("PATH", "LANG", "HOME", "SSL_CERT_FILE", "SSL_CERT_DIR")
           or key.startswith("GIT_") or key.lower().endswith("_proxy")}
    env.pop("GIT_SSH", None)
    env.pop("GIT_SSH_COMMAND", None)
    env.update(GIT_TERMINAL_PROMPT="0", PYTHONDONTWRITEBYTECODE="1", PYTHONNOUSERSITE="1")
    if home:
        env["HOME"] = home
    try:
        with _ssh_access(db_setting("ansible_repo_url", "").strip(), options) as access:
            result = subprocess.run(
                [sys.executable, _WORKSPACE_HELPER], cwd="/", env={**env, **access},
                input=json.dumps({"operation": operation, "workdir": WORKDIR, "arguments": arguments}),
                capture_output=True, text=True,
                timeout=_WORKSPACE_TRANSFER if operation in ("clone", "pull") else _WORKSPACE_DELAY, **options)
    except subprocess.TimeoutExpired:
        raise ValueError(f"Dépôt Ansible : aucune réponse à temps pour l’opération « {operation} »") from None
    try:
        answer = json.loads(result.stdout)
        if log_lines is not None:
            log_lines += answer["log"]
        if "error" in answer:
            raise ValueError(answer["error"])
        return answer["result"]
    except (KeyError, TypeError, json.JSONDecodeError) as error:
        raise ValueError(f"Opération impossible dans le dépôt Ansible (rc={result.returncode})") from error


def _repository_scope_module():
    """Keep the legacy worker importable without activating a repository profile."""
    app_dir = os.path.dirname(os.path.abspath(__file__))
    if app_dir not in sys.path:
        sys.path.insert(0, app_dir)
    import repository_scope
    return repository_scope


def _repository_profile(path: str | None = None) -> dict | None:
    path = db_setting("ansible_repo_profile", "").strip() if path is None else path
    if not path:
        return None
    return _workspace("profile", profile_path=path)


def _preset_relative_directory() -> str:
    profile = _repository_profile()
    return profile["presets_path"] if profile else "host_vars"


def _repository_playbook(role: str) -> str:
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", role):
        raise ValueError("Nom de playbook invalide")
    profile = _repository_profile()
    if profile:
        path = profile["playbooks"].get(role)
        if path is None:
            raise ValueError(f"Playbook {role!r} absent du profil PXE")
        return path
    _legacy_repository_guard()
    return f"playbooks/{role}.yml"


def _pull_preset_repository(log_lines: list[str]) -> None:
    ok, detail = git_pull_workdir(log_lines.append)
    if not ok:
        raise RuntimeError(detail.strip() or "Actualisation du dépôt des modèles refusée")


def _legacy_repository_guard() -> None:
    if os.path.lexists(os.path.join(WORKDIR, '.git', 'info', 'sparse-checkout')):
        raise ValueError("Clone filtré conservé ; préparer un clone complet contrôlé avant de retirer le profil PXE")


def _fetched_document(relative: str, names: set[str]) -> bytes | None:
    remote = _workspace("fetched", relative=relative, names=sorted(names))
    return None if remote is None else base64.b64decode(remote)


def _commit_document(relative: str, document: bytes | None, message: str, log_lines: list[str],
                     *, names: set[str] | None = None) -> None:
    _workspace("commit", log_lines=log_lines, relative=relative, message=message,
               document=None if document is None else base64.b64encode(document).decode(),
               scoped=bool(db_setting("ansible_repo_profile", "").strip()),
               names=None if names is None else sorted(names))


# Empreinte de chaque modèle au dernier échange réussi avec GitHub (push ou import).
# Le pull écrase la base avec GitHub : sans cette empreinte il ne peut pas distinguer
# « GitHub a changé » de « la base a été modifiée hors interface (SQL, CLI, autre
# code) » et perdait alors la modification (constaté sur le modèle monitor).
def _preset_sync_payload(row) -> dict:
    payload = dict(row)
    # Les identifiants et horodatages appartiennent à la base locale.
    # Les publier rendrait le JSON différent après chaque import distant.
    for local_column in ("id", "created_at", "updated_at"):
        payload.pop(local_column, None)
    return payload


def _preset_sync_hash(payload: dict) -> str:
    return hashlib.sha256(json.dumps(payload, sort_keys=True, default=str).encode()).hexdigest()


def _remember_preset_sync(db, preset_id: int, payload: dict, relative: str, document: bytes) -> None:
    for key, value in ((f"preset_sync_hash:{preset_id}", _preset_sync_hash(payload)),
                       (f"preset_sync_name:{preset_id}", payload["name"]),
                       (f"preset_git_parent:{preset_id}:{relative}", hashlib.sha256(document).hexdigest())):
        db.execute(
            "INSERT INTO settings (key, value) VALUES (?, ?) "
            "ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            (key, value),
        )
    db.execute("DELETE FROM settings WHERE key=?", (f"preset_git_conflict:{preset_id}",))


def _preset_git_document(relative: str, branch: str, remote: bytes | None) -> dict:
    return {
        "relative": relative,
        "branch": branch,
        "repository": db_setting("ansible_repo_url", "").strip(),
        "fingerprint": hashlib.sha256(remote).hexdigest() if remote is not None else None,
    }


def _preset_git_matches(db, preset_id: int, document: dict, remote: bytes | None) -> bool:
    if remote is None:
        return True
    parent = db.execute(
        "SELECT value FROM settings WHERE key=?",
        (f"preset_git_parent:{preset_id}:{document['relative']}",),
    ).fetchone()
    if parent is not None:
        return document["fingerprint"] == parent["value"]
    legacy = db.execute(
        "SELECT value FROM settings WHERE key=?", (f"preset_sync_hash:{preset_id}",)
    ).fetchone()
    if legacy is None:
        return True  # A first publication has no previous snapshot.
    return _preset_sync_hash(json.loads(remote)) == legacy["value"]


def _preset_has_unpublished_changes(db, row) -> bool:
    """Sans empreinte connue (1er pull après la mise à jour) : comportement historique."""
    saved = db.execute(
        "SELECT value FROM settings WHERE key = ?", (f"preset_sync_hash:{row['id']}",)
    ).fetchone()
    return saved is not None and saved["value"] != _preset_sync_hash(_preset_sync_payload(row))



def _push_preset_repository(log_lines: list[str]) -> None:
    """Publish the local commits from a private repository: the key and token never reach the checkout."""
    branch = _verify_repository_remote(push=True)
    url = db_setting("ansible_repo_url", "").strip()
    env = {**os.environ, "GIT_SSH_COMMAND": _git_ssh_cmd(), "GIT_TERMINAL_PROMPT": "0"}

    # Push : la clé de déploiement SSH est souvent en lecture seule.
    # On publie en HTTPS avec le jeton GitHub s'il est enregistré.
    destination, credentials = "origin", []
    gh_token_enc = db_setting("github_push_token", "")
    if gh_token_enc:
        try:
            sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
            from crypto import decrypt as crypto_decrypt
            gh_token = crypto_decrypt(gh_token_enc)
            gh_user = db_setting("github_push_user", "") or "x-access-token"
            log_lines.append("[worker] Authentification de publication Git préparée\n")
            # Conversion SSH → HTTPS. Couvre :
            #   - SCP : git@host:owner/repo.git
            #   - URL : ssh://git@host[:port]/owner/repo.git
            m = re.match(r"^(?:ssh://)?git@([^:/]+)(?::\d+)?[:/](.+?)(?:\.git)?$", url)
            if m:
                # ssh.github.com:443 est un alias SSH-over-HTTPS de github.com.
                if m[1] not in {"github.com", "ssh.github.com"}:
                    raise ValueError("Le jeton GitHub ne peut pas être envoyé à cet hôte")
                destination = f"https://github.com/{m[2]}.git"
                env.update(PXE_GIT_PUSH_USER=gh_user, PXE_GIT_PUSH_TOKEN=gh_token)
                credentials = [
                    "-c", "credential.helper=",
                    "-c", "credential.https://github.com.helper=!f() { test \"$1\" = get || exit 0; "
                          "printf 'username=%s\\npassword=%s\\n' \"$PXE_GIT_PUSH_USER\" \"$PXE_GIT_PUSH_TOKEN\"; }; f",
                ]
                log_lines.append(f"[worker] push via HTTPS+PAT (user={gh_user}, host=github.com)\n")
            else:
                log_lines.append("[worker] remote URL non parseable, fallback git push\n")
        except Exception as e:
            raise RuntimeError(f"Authentification GitHub impossible ({type(e).__name__})") from e

    with tempfile.TemporaryDirectory(prefix="pxe-git-push-") as temporary:
        def git(*args: str) -> str:
            result = subprocess.run(["git", "-C", temporary, *args], env=env, capture_output=True, text=True)
            if result.returncode != 0:
                name = "push" if "push" in args else "fetch" if "fetch" in args else args[0]
                if name == "push":
                    log_lines.append(result.stderr if result.stderr.endswith("\n") else result.stderr + "\n")
                raise RuntimeError(f"git {name} a échoué (rc={result.returncode})")
            return result.stdout

        git("init", "-q", "--bare")
        git("config", "remote.origin.url", url)
        git("fetch", "-q", "--no-tags", "--filter=blob:none", "origin", f"+refs/heads/{branch}:refs/heads/published")
        published = git("rev-parse", "refs/heads/published").strip()
        outgoing = _workspace("outgoing", base=published)
        if outgoing is None:
            log_lines.append("[worker] dépôt distant déjà à jour\n")
            return
        bundle = os.path.join(temporary, "outgoing.bundle")
        with open(bundle, "wb") as output:
            output.write(base64.b64decode(outgoing))
        git("-c", "fetch.fsckObjects=true", "fetch", "-q", "--no-tags", bundle, "HEAD:refs/heads/outgoing")
        if credentials:
            # The SSH-to-HTTPS conversion creates a second URL that Git could
            # rewrite independently of origin. Do not risk sending the GitHub
            # token to a host selected by url.*.insteadOf/pushInsteadOf.
            rewrites = subprocess.run(
                ["git", "-C", temporary, "config", "--get-regexp", r"^url\..*\.(insteadof|pushinsteadof)$"],
                env=env, capture_output=True, text=True, timeout=10,
            )
            if rewrites.returncode != 1:
                raise RuntimeError("Publication avec jeton refusée : réécritures Git présentes ou impossibles à vérifier")
        log_lines.append(f"[worker] $ git push {destination} HEAD:refs/heads/{branch}\n")
        git(*credentials, "push", destination, f"refs/heads/outgoing:refs/heads/{branch}")


def run_preset_push_github(job: dict) -> None:
    """Pousse un preset (JSON dump du row DB) dans le dossier déclaré par le
    profil, ou host_vars en mode historique, pour une restauration si l'outil
    TWT Deploy est reset. Le slug est dérivé de presets.name."""
    job_id = job["id"]
    job_type = job["job_type"]

    parts = job_type.split(":")
    if len(parts) != 3 or not parts[2].isdigit():
        update_init_job(job_id, status="failed",
                        message=f"job_type invalide : {job_type}",
                        ended_at=now(), updated_at=now())
        return
    preset_id = int(parts[2])

    update_init_job(job_id, status="running", started_at=now(), updated_at=now(),
                    progress_percent=10)
    log_lines = [f"[worker] preset:push_github preset_id={preset_id}\n"]

    def flush_log() -> None:
        if log_lines:
            append_init_log(job_id, "".join(log_lines))
            log_lines.clear()

    try:
        with db_connect() as db:
            row = db.execute("SELECT * FROM presets WHERE id=?", (preset_id,)).fetchone()
        if not row:
            raise RuntimeError(f"preset id={preset_id} introuvable")
        preset = _preset_sync_payload(row)
        name = preset.get("name") or f"preset-{preset_id}"
        slug = re.sub(r"[^a-z0-9-]+", "-", name.lower()).strip("-") or f"preset-{preset_id}"
        log_lines.append(f"[worker] preset name={name!r} → slug={slug!r}\n")

        if not os.path.isdir(os.path.join(WORKDIR, ".git")):
            raise RuntimeError(f"repo ansible non cloné dans {WORKDIR} — vérifier ansible_repo_url + bootstrap")

        _pull_preset_repository(log_lines)
        branch = _verify_repository_remote(push=True)
        update_init_job(job_id, progress_percent=30, updated_at=now())
        flush_log()

        preset_directory = _preset_relative_directory()
        rel_path = f"{preset_directory}/{slug}.json"
        # Le nom connu au dernier échange reste propriétaire du fichier : renommer
        # un même modèle sans changer de slug (casse, ponctuation) n'est pas une collision.
        with db_connect() as db:
            previous = db.execute(
                "SELECT value FROM settings WHERE key = ?", (f"preset_sync_name:{preset_id}",)
            ).fetchone()
        owner_names = {name, previous["value"]} if previous else {name}
        remote = _fetched_document(rel_path, owner_names)
        outgoing = json.dumps(preset, indent=2, sort_keys=True, default=str).encode()
        document = _preset_git_document(rel_path, branch, remote)
        with db_connect() as db:
            confirmation = db.execute(
                "DELETE FROM settings WHERE key=? RETURNING value", (f"preset_git_decision:{job_id}",)
            ).fetchone()
            if confirmation is not None:
                # A decision is valid for one attempt and one version of the file.
                confirmed = json.loads(confirmation["value"])
                confirmed.pop("job_id")
                matches = confirmed == document
            else:
                matches = outgoing == remote or _preset_git_matches(db, preset_id, document, remote)
            if not matches:
                db.execute(
                    "INSERT INTO settings(key,value) VALUES (?,?) "
                    "ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    (f"preset_git_conflict:{preset_id}", json.dumps({**document, "job_id": job_id})),
                )
                db.execute(
                    "UPDATE init_jobs SET status='needs_confirmation',message=?,ended_at=?,updated_at=? WHERE id=?",
                    ("Le modèle a été modifié dans Git depuis la dernière synchronisation", now(), now(), job_id),
                )
        if not matches:
            return
        update_init_job(job_id, progress_percent=50, updated_at=now())
        _commit_document(rel_path, outgoing, f"preset: backup {slug} from TWT Deploy", log_lines, names=owner_names)
        update_init_job(job_id, progress_percent=80, updated_at=now())
        flush_log()

        # Push systématique : couvre le cas d'un commit local créé lors d'un
        # run précédent dont le push avait échoué (rc=128 sur deploy key
        # read-only par exemple). `git push` est no-op si déjà à jour.
        # CODE-06 : `if True:` retiré (artefact dev).

        _push_preset_repository(log_lines)

        with db_connect() as db:
            _remember_preset_sync(db, preset_id, preset, rel_path, outgoing)
        log_lines.append(f"[worker] preset {slug!r} sauvegardé sur GitHub avec succès\n")
        flush_log()
        update_init_job(job_id, status="success", ended_at=now(), updated_at=now(),
                        progress_percent=100,
                        message=f"Preset {slug} sauvegardé sur GitHub")
        print(f"[worker] preset:push_github:{preset_id} → success", flush=True)

    except Exception as e:
        log_lines.append(f"[worker] ERREUR : {e}\n")
        flush_log()
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(),
                        message=f"Erreur push GitHub : {e}")
        print(f"[worker] preset:push_github:{preset_id} → failed: {e}", flush=True)


def run_preset_delete_github(job: dict) -> None:
    """Retire un modèle supprimé ou renommé du dépôt GitHub."""
    job_id = job["id"]
    slug = job["job_type"].removeprefix("preset:delete_github:")
    if not re.fullmatch(r"[a-z0-9-]+", slug):
        update_init_job(job_id, status="failed", message="Nom de modèle invalide",
                        ended_at=now(), updated_at=now())
        return
    update_init_job(job_id, status="running", started_at=now(), updated_at=now())
    log_lines = []
    try:
        if not os.path.isdir(os.path.join(WORKDIR, ".git")):
            raise RuntimeError("Dépôt Ansible absent")
        _pull_preset_repository(log_lines)
        _verify_repository_remote(push=True)
        rel_path = f"{_preset_relative_directory()}/{slug}.json"
        _commit_document(rel_path, None, f"preset: remove {slug} from TWT Deploy", log_lines)
        _push_preset_repository(log_lines)
        update_init_job(job_id, status="success", ended_at=now(), updated_at=now(),
                        progress_percent=100, message=f"Modèle {slug} supprimé de GitHub")
    except Exception as e:
        log_lines.append(f"[worker] ERREUR : {e}\n")
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(),
                        message=f"Erreur suppression GitHub : {e}")
    finally:
        if log_lines:
            append_init_log(job_id, "".join(log_lines))


def run_preset_pull_github(job: dict) -> None:
    """Synchronise les presets depuis le dépôt Ansible : git pull
    + lecture des modèles JSON du profil (host_vars en mode historique)
    + UPSERT en DB via le CLI PHP.

    Deux variantes via job_type :
      - 'preset:pull_github'           → pull manuel (déclenché par l'UI)
      - 'preset:pull_github:autoseed'  → seed initial DR (hook bootstrap)
        commence sur une table vide ; une reprise crée uniquement les modèles
        absents. Le marqueur passe de pending à 1 après un succès complet.
    """
    job_id = job["id"]
    job_type = job["job_type"]
    is_autoseed = job_type.endswith(":autoseed")
    target_id = None

    update_init_job(job_id, status="running", started_at=now(), updated_at=now(),
                    progress_percent=5)
    log_lines = [f"[worker] {job_type} starting\n"]

    def flush_log() -> None:
        if log_lines:
            append_init_log(job_id, "".join(log_lines))
            log_lines.clear()

    try:
        if job_type not in ("preset:pull_github", "preset:pull_github:autoseed"):
            target_id = int(job_type.removeprefix("preset:pull_github:"))
        # Une actualisation périodique peut arriver avant le prochain
        # amorçage. Tant que le marqueur est en attente, elle doit créer seule.
        with db_connect() as db:
            if target_id is not None:
                decision = db.execute(
                    "DELETE FROM settings WHERE key=? RETURNING value", (f"preset_git_decision:{job_id}",)
                ).fetchone()
                conflict = db.execute(
                    "SELECT value FROM settings WHERE key=?", (f"preset_git_conflict:{target_id}",)
                ).fetchone()
                local = db.execute("SELECT name FROM presets WHERE id=?", (target_id,)).fetchone()
                if not decision or not conflict or decision["value"] != conflict["value"] or not local:
                    raise RuntimeError("Le choix de la version Git doit être confirmé de nouveau sur la fiche du modèle")
                document = json.loads(decision["value"])
                target_name = local["name"]
                previous = db.execute(
                    "SELECT value FROM settings WHERE key=?", (f"preset_sync_name:{target_id}",)
                ).fetchone()
                target_names = {target_name, previous["value"]} if previous else {target_name}
            seeded = db.execute("SELECT value FROM settings WHERE key='presets_seeded'").fetchone()
            pending = seeded is not None and seeded["value"] == "pending"
            skip_seed = is_autoseed and not pending and (
                (seeded is not None and seeded["value"] == "1")
                or db.execute("SELECT 1 FROM presets LIMIT 1").fetchone() is not None
            )
        if skip_seed:
            log_lines.append("[worker] amorçage ignoré : base peuplée ou amorçage terminé\n")
            flush_log()
            update_init_job(job_id, status="success", ended_at=now(), updated_at=now(),
                            progress_percent=100, message="Amorçage ignoré : base peuplée ou amorçage terminé")
            return
        is_autoseed = is_autoseed or (pending and target_id is None)

        repo_url = db_setting("ansible_repo_url", "")
        if not repo_url:
            raise RuntimeError("ansible_repo_url non configuré (cf. /settings/ansible)")

        if not os.path.isdir(os.path.join(WORKDIR, ".git")):
            raise RuntimeError(
                f"repo ansible non cloné dans {WORKDIR} — vérifier bootstrap_ansible_workspace"
            )

        _pull_preset_repository(log_lines)
        update_init_job(job_id, progress_percent=25, updated_at=now())
        flush_log()

        profile_path = db_setting("ansible_repo_profile", "").strip()
        profile = _repository_profile(profile_path)
        preset_directory = profile["presets_path"] if profile else "host_vars"
        if target_id is not None:
            slug = re.sub(r"[^a-z0-9-]+", "-", target_name.lower()).strip("-") or f"preset-{target_id}"
            relative = f"{preset_directory}/{slug}.json"
            branch = _verify_repository_remote()
            remote = _fetched_document(relative, target_names)
            current = _preset_git_document(relative, branch, remote)
            if any(document[key] != current[key] for key in ("relative", "branch", "repository")):
                raise RuntimeError("Le chemin du modèle ou le dépôt Git a changé")
            if remote is None:
                raise RuntimeError("Le modèle est introuvable dans Git")
            files = [{"name": f"{slug}.json"}]
        else:
            files = _workspace("documents", directory=preset_directory, scoped=bool(profile_path))
        if files is None:
            if pending:
                raise RuntimeError("Amorçage incomplet : dossier des modèles absent")
            log_lines.append(f"[worker] aucun dossier {preset_directory}/ dans le repo, rien à importer\n")
            flush_log()
            update_init_job(job_id, status="success", ended_at=now(),
                            updated_at=now(), progress_percent=100,
                            message=f"Aucun {preset_directory}/ dans le repo")
            return

        if not files:
            if pending:
                raise RuntimeError("Amorçage incomplet : aucun modèle dans le dépôt")
            log_lines.append(f"[worker] {preset_directory}/ est vide, rien à importer\n")
            flush_log()
            update_init_job(job_id, status="success", ended_at=now(),
                            updated_at=now(), progress_percent=100,
                            message=f"{preset_directory}/ vide")
            return

        log_lines.append(f"[worker] {len(files)} fichier(s) à traiter\n")
        flush_log()

        rust_guided = os.environ.get("PXE_RUST_GUIDED") == "1"
        if not rust_guided:
            from worker_legacy import prepare_preset_import

            import_preset = prepare_preset_import()

        if is_autoseed:
            with db_connect() as db:
                db.execute("BEGIN IMMEDIATE")
                db.execute("""INSERT INTO settings(key,value)
                            SELECT 'presets_seeded','pending' WHERE NOT EXISTS(SELECT 1 FROM presets)
                            ON CONFLICT(key) DO UPDATE SET value='pending' WHERE settings.value <> '1'""")
                marker = db.execute("SELECT value FROM settings WHERE key='presets_seeded'").fetchone()
                if not marker or marker["value"] != "pending":
                    raise RuntimeError("Amorçage interrompu : la base a changé avant le premier import")
        preserved = 0
        deferred = 0
        created = 0
        updated = 0
        unchanged = 0
        failed = 0
        skipped = 0
        for idx, entry in enumerate(files, start=1):
            fname = entry["name"]
            slug = fname[:-5]
            with db_connect() as db:
                deleting = db.execute(
                    "SELECT 1 FROM init_jobs WHERE job_type = ? "
                    "AND status IN ('pending', 'running') LIMIT 1",
                    (f"preset:delete_github:{slug}",),
                ).fetchone()
            if deleting:
                if target_id is not None:
                    raise RuntimeError("Une suppression du modèle est en attente")
                deferred += 1
                log_lines.append(f"[worker]   {fname} → import différé (suppression locale à publier)\n")
                continue
            # Une modification locale sauvegardée pendant ce pull attend son
            # propre push. Ne pas l'écraser avec une version GitHub plus vieille.
            payload = None
            try:
                if target_id is not None:
                    source_bytes = remote
                else:
                    if entry["document"] is None:
                        skipped += 1
                        log_lines.append(f"[worker]   {fname} → absent du dépôt distant\n")
                        continue
                    source_bytes = base64.b64decode(entry["document"])
                payload = json.loads(source_bytes)
                if target_id is None and not is_autoseed and isinstance(payload, dict):
                    imported_name = payload.get("name")
                    if isinstance(imported_name, str):
                        # Match the PHP and Rust importers before looking for a local edit.
                        imported_name = imported_name.strip(" \t\n\r\0\v")
                    with db_connect() as db:
                        local = db.execute(
                            "SELECT * FROM presets WHERE name = ?", (imported_name,)
                        ).fetchone()
                        pending_push = local and db.execute(
                            "SELECT 1 FROM init_jobs WHERE job_type = ? "
                            "AND status IN ('pending', 'running') LIMIT 1",
                            (f"preset:push_github:{local['id']}",),
                        ).fetchone()
                        unpublished = local and _preset_has_unpublished_changes(db, local)
                        awaiting_confirmation = local and db.execute(
                            "SELECT 1 FROM settings WHERE key=?", (f"preset_git_conflict:{local['id']}",)
                        ).fetchone()
                    if pending_push:
                        log_lines.append(f"[worker]   {fname} → import différé (modification locale à publier)\n")
                        continue
                    if unpublished or awaiting_confirmation:
                        skipped += 1
                        log_lines.append(
                            f"[worker]   {fname} → import ignoré : le modèle a été modifié localement "
                            "sans être publié sur GitHub (l'enregistrer dans l'interface le publie)\n")
                        continue
            except (ValueError, AttributeError):
                pass  # Le CLI d'import remontera l'erreur du fichier invalide.
            if rust_guided:
                command = ["/usr/lib/pxe-tools/pxe-tools-server", "--import-preset", "/etc/pxe-tools/db.conf"]
                if isinstance(payload, dict):
                    request = {
                        "preset": payload,
                        "repository_profile": profile_path,
                        "allowed_roles": list(profile["playbooks"]) if profile else None,
                    }
                    if is_autoseed:
                        request["create_only"] = True
                    if target_id is not None:
                        request["restore_target"] = {"id": target_id, "name": target_name}
                    r = subprocess.run(command, input=json.dumps(request), capture_output=True, text=True, timeout=30)
                else:
                    r = subprocess.CompletedProcess(command, 2, stderr="Modèle JSON invalide.")
            elif target_id is None:
                # The legacy importer takes a file path; only import when the
                # local file still has the contents of the fetched document.
                if not entry["current"]:
                    skipped += 1
                    continue
                with tempfile.TemporaryDirectory(prefix="pxe-preset-") as temporary:
                    path = os.path.join(temporary, fname)
                    with open(path, "wb") as output:
                        output.write(source_bytes)
                    r = import_preset(path, create_only=True) if is_autoseed else import_preset(path)
            else:
                raise RuntimeError("Le choix de la version Git nécessite la console Rust")
            if r.returncode == 0:
                try:
                    out = json.loads(r.stdout.strip())
                    name = out.get("name", fname)
                    action = out.get("action", "?")
                    log_lines.append(f"[worker]   {fname} → {action} (name={name!r}, id={out.get('id')})\n")
                    if is_autoseed and action == "preserved":
                        preserved += 1
                        continue
                    if is_autoseed and action != "created":
                        raise ValueError("Résultat inattendu en création seule")
                    if action == "created":
                        created += 1
                    elif action == "updated":
                        updated += 1
                    elif action == "unchanged":
                        unchanged += 1
                    else:
                        raise ValueError("Résultat d’import inconnu")
                    with db_connect() as db:
                        synced = db.execute("SELECT * FROM presets WHERE name = ?", (name,)).fetchone()
                        if synced:
                            _remember_preset_sync(db, synced["id"], _preset_sync_payload(synced),
                                                  f"{preset_directory}/{fname}", source_bytes)
                except Exception as parse_err:
                    failed += 1
                    log_lines.append(f"[worker]   {fname} → success mais stdout illisible : {parse_err}\n")
            else:
                failed += 1
                err = (r.stderr or "").strip() or f"exit {r.returncode}"
                log_lines.append(f"[worker]   {fname} → FAILED : {err}\n")

            pct = 25 + int(70 * idx / len(files))
            update_init_job(job_id, progress_percent=pct, updated_at=now())
            flush_log()

        summary = f"{created} créé(s), {updated} mis à jour, {unchanged} inchangé(s), {failed} échec(s)"
        if preserved:
            summary += f", {preserved} déjà présent(s) conservé(s)"
        if deferred:
            summary += f", {deferred} différé(s)"
        if skipped:
            summary += f", {skipped} ignoré(s) (modifications locales non publiées)"
        log_lines.append(f"[worker] terminé : {summary}\n")

        incomplete = failed > 0 or (is_autoseed and deferred > 0)
        if is_autoseed and not incomplete:
            with db_connect() as db:
                db.execute(
                    "INSERT INTO settings (key, value) VALUES ('presets_seeded', '1') "
                    "ON CONFLICT(key) DO UPDATE SET value = excluded.value"
                )
            log_lines.append("[worker] flag settings.presets_seeded=1 posé\n")

        flush_log()
        final = "failed" if incomplete else "success"
        update_init_job(job_id, status=final, ended_at=now(), updated_at=now(),
                        progress_percent=100, message=summary)
        print(f"[worker] {job_type} → {final} ({summary})", flush=True)

    except Exception as e:
        log_lines.append(f"[worker] ERREUR : {e}\n")
        flush_log()
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(),
                        message=f"Erreur pull GitHub : {e}")
        print(f"[worker] {job_type} → failed: {e}", flush=True)


def enqueue_auto_preset_pull() -> None:
    """Relance les publications échouées, puis actualise depuis le dépôt."""
    if os.environ.get("PXE_RUST_GUIDED") == "1":
        schedule_rust_worker_jobs("presets")
        return
    if not is_ansible_enabled():
        return
    if not db_setting("ansible_repo_url", "") or not os.path.isdir(os.path.join(WORKDIR, ".git")):
        return
    with db_connect() as db:
        busy = db.execute(
            "SELECT 1 FROM init_jobs WHERE status IN ('pending', 'running') "
            "AND (job_type LIKE 'preset:push_github:%' "
            "OR job_type LIKE 'preset:delete_github:%' "
            "OR job_type LIKE 'preset:pull_github%') LIMIT 1"
        ).fetchone()
        if busy:
            return
        failed = db.execute(
            "SELECT id, job_type FROM init_jobs AS j WHERE status = 'failed' "
            "AND (job_type LIKE 'preset:push_github:%' OR job_type LIKE 'preset:delete_github:%') "
            "AND id = (SELECT MAX(id) FROM init_jobs WHERE job_type = j.job_type) "
            "AND ended_at <= datetime('now', '-5 minutes') ORDER BY id LIMIT 1"
        ).fetchone()
        if failed:
            job_type = failed["job_type"]
            if job_type.startswith("preset:push_github:"):
                preset_id = job_type.removeprefix("preset:push_github:")
                relevant = preset_id.isdigit() and db.execute(
                    "SELECT 1 FROM presets WHERE id=?", (int(preset_id),)
                ).fetchone()
            else:
                slug = job_type.removeprefix("preset:delete_github:")
                names = [row[0] for row in db.execute("SELECT name FROM presets")]
                relevant = not any(
                    re.sub(r"[^a-z0-9-]+", "-", name.lower()).strip("-") == slug
                    for name in names
                )
            if relevant:
                db.execute(
                    "INSERT INTO init_jobs (job_type, status, message) VALUES (?, 'pending', ?)",
                    (job_type, "Nouvelle tentative de synchronisation GitHub"),
                )
                return
        db.execute(
            "INSERT INTO init_jobs (job_type, status, message) "
            "VALUES ('preset:pull_github', 'pending', 'Actualisation automatique des modèles depuis GitHub')"
        )


def run_cleanup_per_mac_files(job: dict) -> None:
    with menu_lock(os.environ.get('TFTP_ROOT', '/srv/tftp')):
        _run_cleanup_per_mac_files_locked(job)


def _run_cleanup_per_mac_files_locked(job: dict) -> None:
    """Supprime les fichiers pxelinux.cfg/01-* du tftp root après un reset
    machines. Sans ça, le booting d'une nouvelle machine avec une MAC qui a
    déjà été enregistrée trouverait l'ancien menu localboot."""
    job_id = job["id"]
    tftp_root = os.environ.get("TFTP_ROOT", "/srv/tftp")
    cfg_dir = os.path.join(tftp_root, "pxelinux.cfg")

    update_init_job(job_id, status="running", started_at=now(), updated_at=now(),
                    progress_percent=10)
    log_lines = [f"[worker] cleanup_per_mac_files in {cfg_dir}\n"]
    removed = 0
    failures = 0
    try:
        if not os.path.isdir(cfg_dir):
            log_lines.append(f"[worker] {cfg_dir} introuvable, rien à nettoyer\n")
        else:
            for name in sorted(os.listdir(cfg_dir)):
                if not name.startswith("01-"):
                    continue
                path = os.path.join(cfg_dir, name)
                try:
                    os.unlink(path)
                    removed += 1
                    log_lines.append(f"[worker] rm {path}\n")
                except Exception as e:
                    failures += 1
                    log_lines.append(f"[worker] rm {path} échec : {e}\n")
            log_lines.append(f"[worker] {removed} fichier(s) per-MAC supprimé(s)\n")
        if failures:
            raise RuntimeError(f'{failures} menu(s) non supprimé(s)')
        append_init_log(job_id, "".join(log_lines))
        update_init_job(job_id, status="success", ended_at=now(), updated_at=now(),
                        progress_percent=100,
                        message=f"{removed} fichier(s) PXE per-MAC nettoyé(s)")
        print(f"[worker] cleanup_per_mac_files → success ({removed} files)", flush=True)
    except Exception as e:
        log_lines.append(f"[worker] ERREUR : {e}\n")
        append_init_log(job_id, "".join(log_lines))
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(),
                        message=f"Erreur cleanup per-MAC : {e}")
        print(f"[worker] cleanup_per_mac_files → failed: {e}", flush=True)


def run_factory_reset_wipe_job(job: dict) -> None:
    with menu_lock(TFTP_ROOT):
        _run_factory_reset_wipe_job_locked(job)


def _run_factory_reset_wipe_job_locked(job: dict) -> None:
    """Factory reset (artefacts root). La DB a déjà été vidée côté PHP
    (settings/users/machines/... → retour wizard /init). Ici on efface les
    artefacts disque que PHP (www-data) ne peut pas supprimer car root-owned :
    images netboot, bootloaders TFTP, MOK. Puis on relance le bootstrap (MOK +
    bootloaders régénérés) comme à un boot frais via enqueue_initial_bootstrap()."""
    job_id = job["id"]
    update_init_job(job_id, status="running", started_at=now(), updated_at=now(),
                    progress_percent=10)
    log_lines = ["[worker] factory_reset: wipe des artefacts PXE\n"]
    # Contenu des dossiers (on garde les points de montage des volumes).
    targets = [os.path.join(HTTP_ROOT, "netboot"), TFTP_ROOT, MOK_DIR]
    try:
        for base in targets:
            if not os.path.isdir(base):
                continue
            for name in os.listdir(base):
                if base == TFTP_ROOT and name == '.pxe-menu.lock':
                    continue
                path = os.path.join(base, name)
                subprocess.run(["rm", "-rf", path], check=False)
                log_lines.append(f"[worker] rm {path}\n")
        update_init_job(job_id, status="running", updated_at=now(), progress_percent=60)
        # Bootloaders + MOK effacés → needs_bootstrap() vrai → ré-enqueue le
        # bootstrap (install_pxe_bins, generate_mok, build_grub, render_templates).
        enqueue_initial_bootstrap()
        log_lines.append("[worker] bootstrap relancé (install_pxe_bins/generate_mok/build_grub/render_templates)\n")
        append_init_log(job_id, "".join(log_lines))
        update_init_job(job_id, status="success", ended_at=now(), updated_at=now(),
                        progress_percent=100,
                        message="Réinitialisation : artefacts effacés, bootstrap relancé")
        print("[worker] factory_reset_wipe → success", flush=True)
    except Exception as e:
        log_lines.append(f"[worker] ERREUR : {e}\n")
        append_init_log(job_id, "".join(log_lines))
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(),
                        message=f"Erreur factory reset : {e}")
        print(f"[worker] factory_reset_wipe → failed: {e}", flush=True)


# ============================================================================
# Image downloads (table os_images — gérée depuis /settings/images, pas init)
# ============================================================================

IMAGE_DOWNLOAD_SCRIPT = os.path.join(SCRIPTS_DIR, "bootstrap-download-image.sh")
IMAGE_DOWNLOAD_ISO_SCRIPT = os.path.join(SCRIPTS_DIR, "bootstrap-download-image-iso.sh")


def should_enqueue_auto_catalog_refresh(
    *,
    enabled: bool,
    interval_hours: int,
    last_at: int,
    now: int,
    refresh_running: bool,
    machine_active: bool,
    pxe_action_pending: bool,
) -> bool:
    """Décide si le refresh planifié peut démarrer sans perturber un boot PXE."""
    return (
        enabled
        and not refresh_running
        and not machine_active
        and not pxe_action_pending
        and (last_at <= 0 or now >= last_at + (interval_hours * 3600))
    )


def script_for_image(image: dict) -> str:
    """Choisit le script DL selon os_images.extract_method (v2).
    Défaut 'direct' = script v1 (URL kernel+initrd direct).
    'iso_extract' = nouveau script v2 (download ISO + extract via 7z)."""
    method = (image.get("extract_method") or "direct").lower()
    if method == "iso_extract":
        return IMAGE_DOWNLOAD_ISO_SCRIPT
    return IMAGE_DOWNLOAD_SCRIPT


def reap_image_zombies() -> int:
    """Reclasse en 'pending' les rows os_images.status='downloading' laissées
    orphelines par un crash worker. Sans ça, le fetch (status='pending') les
    exclut → invisible et bloqué."""
    with db_connect() as db:
        cur = db.execute(
            "UPDATE os_images "
            "SET status='pending', updated_at=?, "
            "    error_msg=COALESCE(error_msg,'') || ' [reaper: worker redémarré]' "
            "WHERE status='downloading'",
            (now(),),
        )
        return cur.rowcount


def fetch_pending_image_download() -> dict | None:
    """Prochaine image à télécharger : enabled=1 AND status='pending', par ordre
    d'id (priorité aux versions seedées en premier).

    'failed' est TERMINAL : on ne le re-pioche PAS automatiquement. Sinon un échec
    dur (URL 404 d'une version retirée du miroir, hôte injoignable) bouclait à
    l'infini — re-download → échec → re-pick → … — avec une barre de progression
    qui montait puis revenait à zéro sans jamais aboutir. wget gère déjà les
    aléas réseau transitoires via --tries. Une row 'failed' attend une relance
    EXPLICITE : bouton « Relancer le téléchargement » / toggle (resetToPending) ou
    bootstrap-download-images.sh (reset failed→pending à l'init), qui la
    repassent 'pending'."""
    with db_connect() as db:
        row = db.execute(
            "SELECT * FROM os_images "
            "WHERE enabled = 1 AND status = 'pending' "
            "ORDER BY id LIMIT 1"
        ).fetchone()
        return dict(row) if row else None


def update_os_image(image_id: int, **fields) -> None:
    if not fields:
        return
    cols = ", ".join(f"{k} = ?" for k in fields)
    values = list(fields.values()) + [image_id]
    with db_connect() as db:
        db.execute(f"UPDATE os_images SET {cols} WHERE id = ?", values)


def run_image_download(image: dict) -> None:
    """Délègue au script bootstrap-download-image.sh (single-image).
    Le script publie son own progress dans os_images.message + progress_percent
    + updated_at via side-channel SQLite."""
    image_id = image["id"]
    if os.environ.get("PXE_RUST_GUIDED") == "1":
        subprocess.run([
            "/usr/lib/pxe-tools/pxe-tools-server", "--run-image-download",
            DB_PATH, str(image_id), SCRIPTS_DIR,
        ], check=True)
        return
    label = f"{image['distro']} {image['version']} {image['arch']}"
    script = script_for_image(image)

    if not os.path.isfile(script):
        update_os_image(image_id, status="failed", error_msg=f"Script introuvable : {script}", updated_at=now())
        return

    update_os_image(
        image_id,
        status="downloading",
        message=f"{label} · initialisation…",
        progress_percent=0,
        error_msg=None,
        updated_at=now(),
    )

    proc_env = {**os.environ, "IMAGE_ID": str(image_id)}
    try:
        proc = subprocess.Popen(
            ["/bin/bash", script],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            bufsize=1,
            env=proc_env,
        )
    except Exception as e:
        update_os_image(image_id, status="failed", error_msg=f"Échec lancement : {e}", updated_at=now())
        return

    # Consomme stdout (utile pour les logs container) mais ne le persiste pas
    # dans os_images — le live progress est publié par le script via side-channel.
    assert proc.stdout is not None
    for line in proc.stdout:
        print(f"[worker:image:{image_id}] {line.rstrip()}", flush=True)
    rc = proc.wait()

    if rc == 0:
        # Le script a déjà set status='downloaded' + size_bytes + downloaded_at.
        # On bumpe updated_at pour cohérence.
        update_os_image(image_id, updated_at=now())
        print(f"[worker:image:{image_id}] {label} → downloaded", flush=True)
    else:
        # Le script a déjà set status='failed' + error_msg en cas d'échec.
        # Filet de sécurité : si non set (crash inattendu), on force failed.
        with db_connect() as db:
            row = db.execute("SELECT status FROM os_images WHERE id = ?", (image_id,)).fetchone()
        if row and row["status"] != "failed":
            update_os_image(image_id, status="failed", error_msg=f"Script exit code {rc}", updated_at=now())
        print(f"[worker:image:{image_id}] {label} → failed (rc={rc})", flush=True)


# ============================================================================
# Handler init_job 'action:ansible_retry:N' — relance isolée de la phase ansible
# ============================================================================

def run_ansible_retry_job(job: dict) -> None:
    """Handler init_job 'action:ansible_retry:N' — réinitialise ansible_status='pending'
    sur l'installation liée à l'action N pour que fetch_pending_ansible() la reprenne
    au prochain poll.

    POURQUOI reset vers 'pending' plutôt qu'invoquer run_playbook directement :
    fetch_pending_ansible() fait un JOIN machines/actions pour enrichir le job
    (ansible_role, extra_vars depuis install_config_json). Ce JOIN est nécessaire
    pour que run_playbook dispose de toutes les données. Plutôt que dupliquer la
    logique, on laisse la boucle principale piloter l'exécution.
    """
    job_id = job["id"]
    job_type = job["job_type"]
    try:
        action_id = int(job_type.rsplit(":", 1)[-1])
    except (IndexError, ValueError):
        update_init_job(job_id, status="failed",
                        message=f"action_id invalide dans {job_type}",
                        ended_at=now(), updated_at=now())
        return

    update_init_job(job_id, status="running", started_at=now(), updated_at=now())

    # Vérifie que l'action existe et est non-terminale (pas cancelled/success)
    with db_connect() as db:
        action_row = db.execute(
            "SELECT id, machine_id, status FROM actions WHERE id = ?",
            (action_id,),
        ).fetchone()

    if not action_row:
        update_init_job(job_id, status="failed",
                        message=f"action {action_id} introuvable",
                        ended_at=now(), updated_at=now())
        return

    action_status = str(action_row["status"])
    if action_status in ("success", "cancelled"):
        update_init_job(job_id, status="failed",
                        message=f"action {action_id} terminale (status={action_status}) — retry annulé",
                        ended_at=now(), updated_at=now())
        return

    machine_id = int(action_row["machine_id"])

    # Cherche l'installation liée à cette action avec ansible_status terminal
    # (failed ou aborted). On filtre dans la query SQL pour éviter la race
    # constatée 2026-05-19 : un GET /preseed.php?mac=... (ex: curl debug, ou
    # un client PXE qui re-fetch entre 2 essais) déclenche Installation::startForMachine
    # qui crée une nouvelle row in_progress avec ansible_status NULL. Sans filtre
    # SQL, ORDER BY id DESC LIMIT 1 retourne cette row fraîche au lieu de
    # l'install failed visée par le retry → "ansible_status='' — retry refusé"
    # alors que l'install à retry existe juste en-dessous.
    with db_connect() as db:
        inst_row = db.execute(
            "SELECT id, ansible_status FROM installations "
            "WHERE action_id = ? AND ansible_status IN ('failed', 'aborted') "
            "ORDER BY id DESC LIMIT 1",
            (action_id,),
        ).fetchone()

    if not inst_row:
        update_init_job(job_id, status="failed",
                        message=f"Aucune installation failed/aborted liée à action {action_id} — rien à retry",
                        ended_at=now(), updated_at=now())
        return

    install_id = int(inst_row["id"])

    # Remet l'action en 'running' si elle était 'failed' pour que le UI polling
    # redevienne actif et que les prochains checkpoints soient acceptés.
    with db_connect() as db:
        db.execute(
            "UPDATE actions SET status='running', ended_at=NULL WHERE id=? AND status='failed'",
            (action_id,),
        )
        # Reset ansible_status='pending' pour que fetch_pending_ansible() reprenne
        # cette installation au prochain poll.
        db.execute(
            "UPDATE installations SET ansible_status='pending', ended_at=NULL WHERE id=?",
            (install_id,),
        )
        # Remet la machine en 'installed', le statut du déroulement normal pendant Ansible (l'OS
        # est déjà installé). Surtout pas 'installing' : grub.php.j2 sert alors le menu Discovery,
        # donc tout redémarrage du playbook (ifupdown2 en exige un) bouclerait sur Discovery
        # au lieu de revenir sur le disque local.
        db.execute(
            "UPDATE machines SET status='installed' WHERE id=? AND status='failed'",
            (machine_id,),
        )

    _log_machine_event(machine_id, action_id, "action",
                       f"Réessai de la phase Ansible déclenché par admin (install_id={install_id})")

    update_init_job(job_id, status="success", ended_at=now(), updated_at=now(),
                    message=f"Ansible retry enqueued — installation {install_id} remise en pending")
    print(f"[worker] action:ansible_retry:{action_id} → success (install_id={install_id})", flush=True)


PLAYBOOK_TIMEOUT_S = 30 * 60  # for every playbook, whatever asked for it
PLAYBOOK_STOP_GRACE_S = 10
PLAYBOOK_TIMED_OUT = (f"le serveur TWT Deploy a arrêté le playbook après {PLAYBOOK_TIMEOUT_S // 60} minutes. "
                      "Une commande déjà lancée sur « {hostname} » peut encore être en cours. "
                      "Laissez toute mise à jour en cours se terminer. "
                      "Consultez le journal Ansible et vérifiez sur cette machine que la tâche est terminée avant de relancer.")


def run_ansible_redeploy_job(job: dict) -> None:
    """Handler init_job 'machine:ansible_redeploy:M' — redéploie la config
    Ansible sur la machine M sans dépendre d'une action en `failed`. Use case :
    bouton manuel "Redéployer la configuration Ansible" ou webhook GitHub.

    Pipeline : git pull dépôt Ansible → ansible-playbook playbooks/{role}.yml
    --limit {hostname}. Subprocess synchrone, stdout/stderr capturé et stocké
    dans init_jobs.log. Pas de mise à jour des tables installations/actions —
    c'est un job autonome.

    Quand l'approbation des sources est exigée, seuls les fichiers approuvés du
    rôle s'exécutent, et seulement s'ils sont toujours ceux du dépôt.

    Refus :
      - machine introuvable
      - hostname vide (machine non encore inventoriée)
      - ansible_role manquant dans install_config_json (machine pas encore
        configurée pour Ansible)
      - playbook fichier introuvable
      - approbation exigée et absente, altérée ou dépassée par le dépôt, ou
        sans inventaire explicite
    """
    job_id = job["id"]
    job_type = job["job_type"]
    try:
        machine_id = int(job_type.rsplit(":", 1)[-1])
    except (IndexError, ValueError):
        update_init_job(job_id, status="failed", message=f"machine_id invalide dans {job_type}",
                        ended_at=now(), updated_at=now())
        return

    update_init_job(job_id, status="running", started_at=now(), updated_at=now())

    with db_connect() as db:
        row = db.execute(
            "SELECT hostname, install_config_json FROM machines WHERE id = ?",
            (machine_id,),
        ).fetchone()
    if not row:
        update_init_job(job_id, status="failed",
                        message=f"Appareil {machine_id} introuvable",
                        ended_at=now(), updated_at=now())
        return

    hostname = (row["hostname"] or "").strip()
    if hostname == "":
        update_init_job(job_id, status="failed",
                        message=f"Nom d’hôte manquant pour l’appareil {machine_id}",
                        ended_at=now(), updated_at=now())
        return

    cfg = _json_dict(row["install_config_json"])
    role = (cfg.get("ansible_role") or "").strip()
    if role == "proxmox_ve" or cfg.get("variant") == "proxmox-ve":
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(),
                        message="Cette configuration n'est pas disponible dans cette édition.")
        return
    if role == "":
        update_init_job(job_id, status="failed",
                        message=f"Rôle Ansible manquant pour l’appareil {machine_id} ({hostname})",
                        ended_at=now(), updated_at=now())
        _log_machine_event(machine_id, None, "warning",
                           "Redéploiement Ansible refusé : aucun rôle configuré pour cette machine.")
        return

    try:
        session = nullcontext()
        if isinstance(cfg.get("linux_deployment"), dict):
            with db_connect() as db:
                action = db.execute(
                    "SELECT max(id) FROM actions WHERE machine_id=? "
                    "AND type IN ('install_only','reinstall') AND status<>'cancelled'",
                    (machine_id,)).fetchone()[0]
            session = machine_session(machine_id, action, hostname=hostname)
        with session as opened:
            run_standalone_playbook(
                job_id, hostname, role, cfg.get("ansible_extra_vars"), title="Redéploiement Ansible",
                record=lambda level, message: _log_machine_event(machine_id, None, level, message),
                remote=opened)
    except (RemoteRefused, remote_hosts.HostKeyChanged, remote_hosts.Unreachable, OSError, subprocess.SubprocessError) as error:
        update_init_job(job_id, status="failed", message=str(error), ended_at=now(), updated_at=now())


def remote_identity():
    uid, gid, options = ansible_execution_identity(remote_hosts.ACCOUNT)
    for name in ("ansible", "pxe-tools-ansible"):
        with suppress(KeyError):
            ordinary = pwd.getpwnam(name)
            if uid == ordinary.pw_uid or gid == ordinary.pw_gid:
                raise RemoteRefused("Le compte SSH des serveurs distants doit avoir son propre UID et son propre groupe.")
    return uid, gid, options


@contextmanager
def remote_session(host_id: int, fingerprint: str | None = None):
    """The server of a remote job, reached once its host key is the retained one.

    Another key blocks the server here, before any connection is opened."""
    with db_connect() as db:
        row = db.execute("SELECT * FROM remote_hosts WHERE id=?", (host_id,)).fetchone()
    if row is None:
        raise RemoteRefused("Ce serveur distant n’existe plus.")
    host = dict(row)
    if host["state"] == "blocked":
        raise RemoteRefused("Serveur bloqué : son empreinte a changé et attend la décision d’un administrateur.")
    if fingerprint is not None and (host["state"] != "ready" or fingerprint != host["fingerprint"]):
        raise RemoteRefused("Vérifiez l’identité du serveur qui a reçu cette demande.")
    uid, gid, options = remote_identity()
    try:
        accepted, host_key = remote_hosts.accepted_key(host, options)
    except remote_hosts.HostKeyChanged as error:
        with db_connect() as db:
            # A decision taken since the row was read is newer than this observation.
            changed = db.execute(
                "UPDATE remote_hosts SET state='blocked', presented_fingerprint=?, code_cipher=NULL, "
                "code_expires_at=NULL WHERE id=? AND fingerprint=?",
                (error.presented, host_id, host["fingerprint"])).rowcount
            if changed:
                db.execute("INSERT INTO access_events(actor,operation,target) VALUES(?,?,?)",
                           ("worker", "remote.identity_changed", f"{host['name']} · {error.presented}"))
        raise
    if host["fingerprint"] is None:
        with db_connect() as db:
            if not db.execute(
                    "UPDATE remote_hosts SET fingerprint=? WHERE id=? AND fingerprint IS NULL "
                    "AND identity_source='first_contact'", (accepted, host_id)).rowcount:
                raise RemoteRefused("L’identité du serveur vient d’être modifiée : relancez la vérification.")
            db.execute("INSERT INTO access_events(actor,operation,target) VALUES(?,?,?)",
                       (host["identity_by"], "remote.first_contact", f"{host['name']} · {accepted}"))
        host["fingerprint"] = accepted
    from crypto import decrypt
    with remote_hosts.session(host, host_key, decrypt(db_setting("remote_ssh_key")), uid, gid, options) as opened:
        yield opened


def run_remote_verify_job(job: dict) -> None:
    """Handler 'remote:verify:N' : identité, connexion, sudo, Python et système d'un serveur distant."""
    job_id = job["id"]
    update_init_job(job_id, status="running", started_at=now(), updated_at=now())
    try:
        with remote_session(int(job["job_type"].rsplit(":", 1)[-1])) as opened:
            host = opened.host
            checks = remote_hosts.probe(opened)
        problem = remote_hosts.missing(checks)
    except remote_hosts.Unreachable as error:
        host, checks, problem = None, {"detail": str(error)}, str(error)
    except (remote_hosts.HostKeyChanged, RemoteRefused) as error:
        update_init_job(job_id, status="failed", message=str(error), ended_at=now(), updated_at=now())
        return
    except (OSError, RuntimeError, ValueError, sqlite3.Error, subprocess.SubprocessError) as error:
        logging.exception("Remote verification failed")
        update_init_job(job_id, status="failed", message=f"Vérification interrompue : {type(error).__name__}",
                        ended_at=now(), updated_at=now())
        return
    with db_connect() as db:
        # Checks made under one identity say nothing of another one chosen meanwhile.
        db.execute("UPDATE remote_hosts SET state=?, checks_json=?, checked_at=? "
                   "WHERE id=? AND state<>'blocked' AND (? IS NULL OR fingerprint=?)",
                   ("failed" if problem else "ready", json.dumps(checks, ensure_ascii=False), now(),
                    int(job["job_type"].rsplit(":", 1)[-1]), *([host and host["fingerprint"]] * 2)))
    log = "".join(f"{name} : {value}\n" for name, value in checks.items())
    update_init_job(job_id, status="failed" if problem else "success", log=log, ended_at=now(), updated_at=now(),
                    message=f"Vérification en échec : {problem}" if problem else "Serveur prêt à être configuré")


def run_remote_provision_job(job: dict) -> None:
    """Handler 'remote:provision:N' : le playbook d'un serveur que TWT Deploy n'a pas installé.

    L'historique de ce serveur est la liste de ses tâches : `record` n'a rien à y ajouter."""
    job_id = job["id"]
    update_init_job(job_id, status="running", started_at=now(), updated_at=now())
    try:
        with remote_session(int(job["job_type"].rsplit(":", 1)[-1])) as opened:
            host = opened.host
            if host["state"] != "ready":
                raise RemoteRefused("Le serveur n’est pas vérifié : lancez d’abord sa vérification.")
            run_standalone_playbook(job_id, host["name"], host["playbook"], host["variables"],
                                    title="Provisionnement Ansible", record=lambda *_: None, remote=opened)
    except (remote_hosts.Unreachable, remote_hosts.HostKeyChanged, RemoteRefused) as error:
        update_init_job(job_id, status="failed", message=str(error), ended_at=now(), updated_at=now())
    except (OSError, RuntimeError, ValueError, sqlite3.Error, subprocess.SubprocessError) as error:
        logging.exception("Remote provisioning failed")
        update_init_job(job_id, status="failed", message=f"Provisionnement interrompu : {type(error).__name__}",
                        ended_at=now(), updated_at=now())


@contextmanager
def machine_session(machine, action, *, hostname=None, installing=False):
    with db_connect() as db:
        installation = db.execute(
            "SELECT i.install_status,i.ansible_status,a.status FROM actions a "
            "JOIN installations i ON i.action_id=a.id AND i.machine_id=a.machine_id "
            "WHERE a.id=? AND a.machine_id=? AND a.id=(SELECT max(id) FROM actions WHERE machine_id=? "
            "AND type IN ('install_only','reinstall') AND status<>'cancelled') "
            "ORDER BY i.id DESC LIMIT 1", (action, machine, machine)).fetchone()
        boot = db.execute(
            "SELECT message FROM machine_events WHERE action_id=? AND machine_id=? "
            "AND checkpoint='os_first_boot' ORDER BY id LIMIT 1", (action, machine)).fetchone()
        identity = db.execute(
            "SELECT message FROM machine_events WHERE action_id=? AND machine_id=? "
            "AND (checkpoint='install_ssh_identity' OR message GLOB 'Empreinte SSH déclarée par Debian Installer : *') "
            "ORDER BY id DESC LIMIT 1", (action, machine)).fetchone()
        config = db.execute("SELECT install_config_json FROM machines WHERE id=?", (machine,)).fetchone()
        contested = db.execute(
            "SELECT 1 FROM machine_events WHERE action_id=? AND machine_id=? "
            "AND checkpoint='install_identity_contested' LIMIT 1", (action, machine)).fetchone()
    if contested:
        raise RemoteRefused("Vérifiez la machine, puis relancez l’installation.")
    if installing:
        expected = (("success", "running", "running"),)
    else:
        expected = (("success", "success", "success"), ("success", "no_role", "success"))
        if hostname:
            expected += (("success", "failed", "failed"), ("success", "aborted", "failed"))
    if installation is None or tuple(installation) not in expected:
        raise RemoteRefused("Terminez l’installation du système et sa configuration Ansible avant l’application.")
    address = _json_dict(boot[0].removeprefix("checkpoint:os_first_boot ")) if boot else {}
    ip = ipaddress.ip_address(address.get("_observed_remote_ip", "0.0.0.0"))
    fingerprint = identity[0].rsplit(" : ", 1)[-1] if identity else ""
    plan = _json_dict(config[0]).get("linux_deployment") if config else None
    if isinstance(plan, dict):
        access = plan.get("ansible") or {}
        account = access.get("user")
    else:
        account = ansible_target_user()
    if not (account and re.fullmatch(r"SHA256:[A-Za-z0-9+/]{43}", fingerprint)
            and not (ip.is_loopback or ip.is_unspecified or ip.is_multicast)):
        raise RemoteRefused("L’adresse du premier démarrage ou l’empreinte SSH de la machine manque.")
    target = {"id": f"machine-{machine}", "name": hostname or f"machine-{machine}", "account": account,
              "address": str(ip), "port": 22, "fingerprint": fingerprint, "host_group": None}
    uid, gid, options = ansible_execution_identity()
    _, host_key = remote_hosts.accepted_key(target, options)
    key_path = os.path.join(ansible_home(), ".ssh", "ansible_automation")
    key = subprocess.run(["/usr/bin/head", "-c", "16385", key_path], stdout=subprocess.PIPE,
                         stderr=subprocess.DEVNULL, check=True, text=True, timeout=10, **options).stdout
    if not key or len(key) > 16384:
        raise RemoteRefused("La clé du compte Ansible de la machine est indisponible.")
    with remote_hosts.session(target, host_key, key, uid, gid, options) as opened:
        yield opened


def application_machine_session(job: dict):
    return machine_session(job["machine_id"], job["machine_action_id"])


APPLICATION_STEPS = {"machine", "base", "application", "certificat", "controle", "retour"}
APPLICATION_STEP_STATES = {"en_cours", "ok", "echec", "delegue", "demarree", "sauvegardee", "retiree"}
APPLICATION_STEP = re.compile(
    r'^\s*"msg": "PXE_APPLICATION_STEP ([a-z]+) ([a-z_]+)(?: ([0-9]{1,12}))?"\s*,?\s*$')
APPLICATION_VERSION = re.compile(r"[0-9]+(?:\.[0-9]+)+(?:-[A-Za-z0-9]+(?:\.[A-Za-z0-9]+)*)?")
APPLICATION_BACKUP = re.compile(r"/var/lib/pxe-tools-applications/backups/[a-z][a-z0-9-]{0,60}\.tar")
APPLICATION_JOURNAL = re.compile(
    r'^\s*"msg": "(/tmp/pxe-tools-applications-[a-zA-Z0-9_]+/progress\.jsonl)"\s*,?\s*$')
APPLICATION_FAILURE_JOURNAL = re.compile(
    r'^\s*"msg": ".*\\nJournal technique sur la cible : '
    r'(/var/lib/pxe-tools-applications/[a-z][a-z0-9-]{0,30}\.failure\.log)"\s*,?\s*$')


def application_events(journal: str) -> list:
    events = []
    for line in journal.splitlines():
        try:
            event = json.loads(line)
            step, state, at = event["etape"], event["etat"], event.get("at")
            if step in APPLICATION_STEPS and state in APPLICATION_STEP_STATES:
                events.append([step, state, at if type(at) is int else None])
        except (ValueError, KeyError, TypeError, AttributeError):
            continue
    return events


def application_failure(events: list) -> str:
    if not events or events[-1][0] != "retour":
        return "Vérifiez la machine avant de relancer."
    if events[-1][1] == "ok":
        return "L’application et ses données ont été remises dans leur état précédent."
    return "L’état précédent n’a pas pu être remis. Sa copie est conservée sur la machine."


def run_application(id: int, bundle: list) -> None:
    from crypto import decrypt, encrypt

    def record(events):
        step, state, _ = events[-1]
        failed = next((name for name, outcome, _ in events if outcome == "echec" and name != "retour"), None)
        steps = json.dumps(events)
        with db_connect() as db:
            db.execute("UPDATE application_installs SET step=?,step_status=?,failed_step=?,steps_json=?,"
                       "updated_at=CURRENT_TIMESTAMP "
                       "WHERE id=? AND operation_id IS ? AND status='running' AND steps_json IS NOT ?",
                       (step, state, failed, steps, id, job["operation_id"], steps))

    with db_connect() as db:
        job = db.execute("SELECT * FROM application_installs WHERE id=? AND status='running'", (id,)).fetchone()
    if job is None:
        return
    try:
        if not is_ansible_enabled() or os.environ.get("PXE_ANSIBLE_MODE") != "system":
            raise RemoteRefused("Activez le module Ansible système pour exécuter une opération sur une application.")
        uid, gid, _ = remote_identity()
        operation = job["operation"]
        request = {"action": operation, "application": job["application"]}
        address, version = job["address"], job["version"]
        if operation == "install":
            settings = json.loads(job["settings_json"])
            if job["settings_cipher"]:
                settings.update(json.loads(decrypt(job["settings_cipher"])))
            address = "https://" + settings["hostname"].lower()
            request.update(version=version, facade=json.loads(job["facade_json"]), settings=settings)
        elif operation in ("update", "rollback"):
            version = request["version"] = job["update_version"]
        elif operation == "backup":
            request["backup"] = f'/var/lib/pxe-tools-applications/backups/api-{id}-{job["operation_id"]}.tar'
        elif operation == "restore":
            request["backup"] = job["restore_from"] or job["last_backup"]
        session = (remote_session(job["remote_host_id"], job["remote_fingerprint"])
                   if job["remote_host_id"] is not None else application_machine_session(job))
        with session as opened:
            opened.prepare_ansible(gid)
            source = Path(opened.directory) / "bundle"
            work = Path(opened.directory) / "work"
            for name, contents in bundle:
                path = source / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(contents, encoding="utf-8")
                path.chmod(0o644)
            config = source / "ansible.cfg"
            config.write_text("[defaults]\n", encoding="utf-8")
            config.chmod(0o644)
            for directory in (source, *(path for path in source.rglob("*") if path.is_dir())):
                os.chown(directory, 0, gid)
                directory.chmod(0o750)
            work.mkdir(mode=0o700)
            os.chown(work, uid, gid)
            executable, _, _, options = resolve_ansible_runtime(remote_hosts.ACCOUNT, home=str(work))
            request_path, result_path = work / "request.json", work / "result.json"
            remote_hosts._write(request_path, json.dumps(request), gid, uid=uid, mode=0o600)
            command, _ = playbook_command(executable, str(source / "applications.yml"),
                                          opened.host["name"], opened.host["account"], None, remote=True)
            command += ["-e", json.dumps({**opened.ansible_ssh, "applications_request": str(request_path),
                                         "applications_result": str(result_path)})]
            env = {"HOME": str(work), "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8",
                   "PYTHONNOUSERSITE": "1", "ANSIBLE_CONFIG": str(config),
                   "ANSIBLE_HOST_KEY_CHECKING": "True", "ANSIBLE_INVENTORY": opened.inventory,
                   "ANSIBLE_NOCOLOR": "1", "ANSIBLE_STDOUT_CALLBACK": "default"}
            stop = threading.Event()
            observer = None
            final_events = []
            failure_journal = None

            def observe(path):
                ssh, *arguments = opened.ssh_command()
                command = [ssh, "-S", opened.control, *arguments, "sudo", "-n", "head", "-c", "65536", "--", path]
                while not stop.is_set():
                    try:
                        journal = subprocess.run(
                            command, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, timeout=5,
                            env=remote_hosts.SSH_ENV, **opened.process_options,
                        )
                        if journal.returncode == 0 and (events := application_events(journal.stdout)):
                            record(events)
                    except (OSError, sqlite3.Error, subprocess.TimeoutExpired):
                        pass
                    stop.wait(2)

            def output(line):
                nonlocal observer, failure_journal
                if observer is None and (match := APPLICATION_JOURNAL.fullmatch(line)):
                    observer = threading.Thread(target=observe, args=(match[1],), daemon=True)
                    observer.start()
                if match := APPLICATION_STEP.fullmatch(line):
                    step, state, at = match.groups()
                    if step in APPLICATION_STEPS and state in APPLICATION_STEP_STATES:
                        final_events.append([step, state, int(at) if at else None])
                        if observer is None:
                            record(final_events)
                if match := APPLICATION_FAILURE_JOURNAL.fullmatch(line):
                    failure_journal = match[1]

            try:
                with opened.transport(gid):
                    code = run_limited_playbook(command, output, cwd=source, env=env, **options)
            finally:
                stop.set()
                if observer is not None:
                    observer.join()
                if final_events:
                    record(final_events)
            if code is None:
                raise RemoteRefused(PLAYBOOK_TIMED_OUT.format(hostname=opened.host["name"]))
            if code:
                reason = application_failure(final_events)
                if failure_journal:
                    reason += f"\nJournal technique sur la machine : {failure_journal}"
                raise RemoteRefused(reason)
            fd = os.open(result_path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
            with os.fdopen(fd, "rb") as result_file:
                info = os.fstat(result_file.fileno())
                if (not stat.S_ISREG(info.st_mode) or stat.S_IMODE(info.st_mode) != 0o600
                        or info.st_uid != uid or info.st_size > 16384):
                    raise RemoteRefused("Résultat privé de l’application invalide.")
                result = json.loads(result_file.read(16385))
        if operation == "remove":
            address = None
            version = result["version"] or version
        elif operation == "restore":
            address = "https://" + json.loads(job["settings_json"])["hostname"].lower()
            version = result["version"]
            if (not isinstance(version, str) or not APPLICATION_VERSION.fullmatch(version)
                    or job["update_version"] not in (None, version)):
                raise RemoteRefused("La version restaurée est invalide.")
        elif operation == "recover":
            version = result["version"]
            if not isinstance(version, str) or not APPLICATION_VERSION.fullmatch(version):
                raise RemoteRefused("La version remise en service est invalide.")
        if (operation != "remove" and result["version"] != version) or result["address"] != address:
            raise RemoteRefused("L’adresse ou la version retournée diffère de la demande.")
        if operation == "backup" and result.get("backup") != request["backup"]:
            raise RemoteRefused("Le chemin de la sauvegarde retournée diffère de la demande.")
        replaced = result.get("replaced_backup")
        if replaced is not None and not (isinstance(replaced, str) and APPLICATION_BACKUP.fullmatch(replaced)):
            raise RemoteRefused("Le chemin de la sauvegarde retournée est invalide.")
        access = result.get("access")
        cipher = None
        if operation == "reset-access" or (operation == "install" and access is not None):
            if not isinstance(access, dict) or not all(
                    isinstance(access.get(key), str) and access[key] for key in ("login", "password")):
                raise RemoteRefused("Le résultat contient un accès invalide.")
            cipher = encrypt(json.dumps({key: access[key] for key in ("login", "password")}))
        final_step = "application" if operation in ("reset-access", "remove") else "controle"
        final_state = "retiree" if operation == "remove" else "ok"
        with db_connect() as db:
            release = job["target_release_id"] or job["release_id"]
            if job["target_release_id"] is None and version != job["version"]:
                release = db.execute("SELECT max(id) FROM application_releases WHERE application=? AND version=?",
                                     (job["application"], version)).fetchone()[0]
            if db.execute(
                "UPDATE application_installs SET status='success',address=:address,version=:version,"
                "release_id=:release,replaced_backup=:replaced,"
                "last_backup=COALESCE(:backup,last_backup),"
                "last_backup_at=CASE WHEN :backup IS NOT NULL THEN CURRENT_TIMESTAMP ELSE last_backup_at END,"
                "access_cipher=COALESCE(:cipher,access_cipher),"
                "access_expires_at=CASE WHEN :cipher IS NOT NULL THEN unixepoch()+86400 ELSE access_expires_at END,"
                "access_request_id=CASE WHEN :cipher IS NOT NULL THEN :access_request ELSE access_request_id END,"
                "ended_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=:id AND status='running' "
                "AND operation_id IS :operation_id AND step=:step AND step_status=:state",
                {"address": address, "version": version, "release": release, "replaced": replaced,
                 "backup": result.get("backup") if operation == "backup" else None, "cipher": cipher,
                 "access_request": job["operation_id"] if operation == "reset-access" else None,
                 "id": id, "operation_id": job["operation_id"], "step": final_step, "state": final_state},
            ).rowcount != 1:
                raise RemoteRefused("Le contrôle de l’application n’a pas été confirmé par le playbook.")
        return
    except (RemoteRefused, remote_hosts.HostKeyChanged, remote_hosts.Unreachable) as error:
        reason = str(error)
    except (OSError, RuntimeError, ValueError, KeyError, TypeError, AttributeError, subprocess.SubprocessError):
        reason = "Impossible de préparer l’exécution ou de lire le résultat privé de l’application."
    with db_connect() as db:
        db.execute("UPDATE application_installs SET status='failed',reason=?,ended_at=CURRENT_TIMESTAMP,"
                   "updated_at=CURRENT_TIMESTAMP WHERE id=? AND operation_id IS ? AND status='running'",
                   (reason, id, job["operation_id"]))


def run_standalone_playbook(job_id: int, hostname: str, role: str, extra_vars: str | None, *, title: str,
                            record: Callable[[str, str], None], remote: remote_hosts.Session | None = None) -> None:
    """Run a playbook on one machine for an init_job that belongs to no installation.

    Every such run goes through the same controls: approval of the sources and of the variables,
    exact target, duration limit, proof of work. `record` keeps the outcome where the target has
    its history. `remote` is the open session of a server TWT Deploy did not install."""
    try:
        ansible_executable, ansible_uid, ansible_gid, ansible_options = resolve_ansible_runtime()
    except RuntimeError as error:
        update_init_job(job_id, status='failed', message=str(error), ended_at=now(), updated_at=now())
        return

    log_buffer: list[str] = []

    def _log(msg: str) -> None:
        log_buffer.append(msg)

    _log(f"[worker] {title} : machine={hostname} role={role}\n")

    if not ensure_ansible_repository_current(_log):
        update_init_job(job_id, status="failed", message="Actualisation du dépôt Ansible impossible",
                        log="".join(log_buffer), ended_at=now(), updated_at=now())
        return
    from ansible_approved_sources import (UnapprovedVariables, approval_required, approved_environment,
                                          executed_variables, explicit_inventory, materialize,
                                          standing_workspace)

    def _refuse(message: str) -> None:
        _log(f"[worker] {message}\n")
        update_init_job(job_id, status="failed", message=message,
                        log="".join(log_buffer), ended_at=now(), updated_at=now())
        record("warning", f"{title} refusé : {message}")

    if names_other_hosts(hostname):
        _refuse(TARGET_REFUSED.format(hostname))
        return

    approved = None
    try:
        with db_connect() as db:
            required = approval_required(db)
        if required:
            current = _workspace("sources", profile_path=db_setting("ansible_repo_profile", "").strip())
            with db_connect() as db:
                approved = standing_workspace(db, role, current, extra_vars)
    except UnapprovedVariables:
        _refuse("Variables Ansible non approuvées. Approuvez-les dans les réglages Ansible, puis relancez.")
        return
    except (OSError, ValueError, RecursionError, subprocess.SubprocessError, sqlite3.Error):
        _refuse("Les sources ne sont pas approuvées, ou ont changé depuis leur approbation. "
                "Approuvez les fichiers dans les réglages Ansible, puis relancez.")
        return

    if approved is not None:
        if not explicit_inventory(WORKDIR):
            _refuse("Un inventaire Ansible explicite, hors du dépôt, est requis pour les sources approuvées.")
            return
        playbook_relpath = approved[0]
    else:
        try:
            playbook_relpath = _repository_playbook(role)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            update_init_job(job_id, status="failed", message=str(error),
                            log="".join(log_buffer), ended_at=now(), updated_at=now())
            return
        playbook_full = os.path.join(WORKDIR, playbook_relpath)
        if not os.path.isfile(playbook_full):
            update_init_job(job_id, status="failed", message=f"Playbook non trouvé : {playbook_full}",
                            log="".join(log_buffer), ended_at=now(), updated_at=now())
            return

    target_user = remote.host["account"] if remote else ansible_target_user()
    if target_user is None:
        update_init_job(job_id, status="failed", message="Nom du compte technique invalide dans les paramètres Ansible.",
                        log="".join(log_buffer), ended_at=now(), updated_at=now())
        return
    if approved is not None:
        extra_vars = executed_variables(extra_vars)
    if remote and (extra_vars or "").strip():
        extra_vars = "@" + remote.variables_file(extra_vars, ansible_gid)
    cmd, display_cmd = playbook_command(ansible_executable, playbook_relpath, hostname, target_user, extra_vars,
                                        remote=remote is not None)
    if remote:
        # Last, and as an extra variable: neither the repository nor the variables above replace it.
        host_key_control = ["-e", json.dumps(remote.ansible_ssh)]
        cmd, display_cmd = cmd + host_key_control, display_cmd + host_key_control

    # Flush incrémental du log en DB toutes les ~1s pour permettre le suivi
    # live côté UI (page /jobs/{id} qui poll toutes les 2s).
    flushed = time.monotonic()

    def _log_live(line: str) -> None:
        nonlocal flushed
        _log(line)
        if time.monotonic() - flushed >= 1:
            flushed = time.monotonic()
            # A busy database must not end a playbook at work: the next line tries again.
            with suppress(sqlite3.Error):
                update_init_job(job_id, log="".join(log_buffer), updated_at=now())

    try:
        workspace = (materialize(approved, ansible_uid, ansible_gid) if approved is not None
                     else nullcontext((WORKDIR, playbook_relpath)))
        with workspace as (execution_dir, _), \
                ansible_vault_password_fd(ansible_uid, ansible_gid) as (vault_path, vault_fd), \
                target_receipt() as receipt:
            execution_env = ansible_subprocess_env(vault_path)
            if approved is not None:
                execution_env = approved_environment(execution_env, execution_dir)
            if remote:
                remote.prepare_ansible(ansible_gid)
                execution_env["ANSIBLE_INVENTORY"] = ",".join([
                    *configured_inventories(ansible_executable, execution_dir, execution_env, ansible_options),
                    remote.inventory])
            hostvars = require_single_target(
                hostname, ansible_executable, execution_dir, execution_env, ansible_options, vault_fd,
                os.path.dirname(os.path.join(execution_dir, playbook_relpath)) if remote else None)
            if remote and (diverted := remote.diverted(hostvars)):
                raise TargetRefused(f"Le dépôt Ansible redéfinit {', '.join(diverted)} pour {hostname} : "
                                    "la connexion ne suivrait plus la fiche du serveur.")
            _log(f"[worker] $ {' '.join(display_cmd)}\n[worker] cwd={execution_dir}\n\n")
            execution_env = target_receipt_env(execution_env, hostname, receipt,
                                               ansible_executable, execution_dir, ansible_options)
            with remote.transport(ansible_gid) if remote else nullcontext():
                returncode = run_limited_playbook(cmd, _log_live, cwd=execution_dir, env=execution_env,
                                                  pass_fds=(vault_fd, receipt), **ansible_options)
            untouched = target_untouched(hostname, receipt) if returncode == 0 else None
    except VaultLocked:
        update_init_job(job_id, status="pending", updated_at=now())
        return
    except TargetRefused as e:
        _refuse(str(e))
        return
    except Exception as e:
        _log(f"[worker] Exception lancement ansible-playbook : {e}\n")
        update_init_job(job_id, status="failed",
                        message=f"{title} : exception {type(e).__name__}",
                        log="".join(log_buffer), ended_at=now(), updated_at=now())
        record("warning", f"{title} : exception {e}")
        return
    if returncode is None:
        problem = PLAYBOOK_TIMED_OUT.format(hostname=hostname)
        _log(f"\n[worker] Échec : {problem}\n")
        update_init_job(job_id, status="failed", message=f"{title} ({hostname}/{role}) : {problem}",
                        log="".join(log_buffer), ended_at=now(), updated_at=now())
        record("warning", f"{title} en échec (playbook {role}.yml) : {problem}")
        return
    _log(f"\n[worker] ansible-playbook exit code = {returncode}\n")

    if untouched:
        _log(f"[worker] Échec : ansible-playbook s’est terminé sans erreur, mais {untouched}.\n")
        update_init_job(job_id, status="failed",
                        message=f"{title} sans effet ({hostname}/{role}) : {untouched}",
                        log="".join(log_buffer), ended_at=now(), updated_at=now())
        record("warning", f"{title} en échec (playbook {role}.yml) : {untouched}")
    elif returncode == 0:
        update_init_job(job_id, status="success",
                        message=f"{title} OK ({hostname}/{role})",
                        log="".join(log_buffer), ended_at=now(), updated_at=now())
        record("action", f"{title} terminé avec succès ({hostname}, playbook {role}.yml)")
    else:
        update_init_job(job_id, status="failed",
                        message=f"{title} KO rc={returncode} ({hostname}/{role})",
                        log="".join(log_buffer), ended_at=now(), updated_at=now())
        record("warning", f"{title} en échec (rc={returncode}, playbook {role}.yml)")


def run_ansible_repo_pull_job(job: dict) -> None:
    """Handler init_job 'ansible_repo:pull' — git pull --ff-only du repo
    Ansible. Capture SHA before/after et résume "X commits récupérés"
    ou "À jour". Permet à l'admin de rafraîchir le code local depuis l'UI
    avant un redéploiement manuel.
    """
    job_id = job["id"]
    log_buffer: list[str] = []

    def _log(msg: str) -> None:
        log_buffer.append(msg)

    update_init_job(job_id, status="running", started_at=now(), updated_at=now())
    _log(f"[worker] Pull dépôt Ansible (cwd={WORKDIR})\n\n")

    def _head_sha() -> str:
        try:
            return _workspace("head")
        except (ValueError, OSError):
            return ""

    sha_before = _head_sha()
    if sha_before:
        _log(f"[worker] HEAD avant pull : {sha_before[:7]}\n")

    ok, _ = git_pull_workdir(_log)

    sha_after = _head_sha()
    if sha_after:
        _log(f"[worker] HEAD après pull : {sha_after[:7]}\n")

    if not ok:
        update_init_job(job_id, status="failed",
                        message="Pull dépôt Ansible : échec (voir log)",
                        log="".join(log_buffer), ended_at=now(), updated_at=now())
        return

    if sha_before and sha_after and sha_before == sha_after:
        summary = f"À jour (commit {sha_after[:7]})"
    elif sha_before and sha_after:
        # Compte les commits récupérés via git log --oneline
        try:
            commits = _workspace("history", since=sha_before)
        except (ValueError, OSError):
            commits = ""
        n_commits = len([line for line in commits.splitlines() if line.strip()])
        if n_commits > 0:
            summary = f"{n_commits} commit(s) récupéré(s) ({sha_before[:7]} → {sha_after[:7]})"
            _log(f"\n[worker] {summary}\n{commits}")
        else:
            summary = f"Mise à jour : {sha_before[:7]} → {sha_after[:7]}"
    else:
        summary = "Pull terminé (SHA indisponible)"

    update_init_job(job_id, status="success",
                    message=summary,
                    log="".join(log_buffer), ended_at=now(), updated_at=now())


# ============================================================================
# Ansible jobs (provisioning machines clientes)
# ============================================================================

def is_ansible_enabled() -> bool:
    """Spec F : si la setting ansible_enabled = off, le worker skip tous les
    jobs Ansible (laisse les machines en status='installed' direct)."""
    try:
        with db_connect() as db:
            row = db.execute("SELECT value FROM settings WHERE key='ansible_enabled'").fetchone()
            return row is not None and row[0] == 'on'
    except Exception:
        return False  # DB neuve / setting absente → pas d'ansible


def preset_git_enabled() -> bool:
    if os.environ.get("PXE_RUST_GUIDED") != "1":
        return is_ansible_enabled()
    option = db_setting("preset_git_enabled", "")
    return bool(db_setting("ansible_repo_url", "").strip()) and (
        option == "on" or (not option and is_ansible_enabled())
    )


def fetch_pending_ansible(installation_id: int | None = None) -> dict | None:
    # Même si Ansible est désactivé, les installations terminées doivent être
    # consommées pour sortir de ansible_status='pending' et clôturer l'action.
    # run_playbook les marque alors 'no_role' sans lancer de playbook.
    # LEFT JOIN actions pour ramener token + type de l'action parente. Le LEFT
    # vs INNER : les installs legacy (créées avant le refactor actions) ont
    # i.action_id NULL → action_token/action_type seront NULL côté Python et
    # run_playbook skip les checkpoints (cf. log warning).
    # POURQUOI lire ansible_role/extra_vars depuis le snapshot
    # machines.install_config_json (et plus depuis presets) :
    # - L'install via wizard per-machine (/admin/inventaire/{id}/install) laisse
    #   m.preset_id = NULL → p.ansible_role retournait NULL → 'no_role'
    #   → playbook skip alors que le snapshot contient bien le role.
    # - bulkInstall depuis preset copie aussi le role dans le snapshot via
    #   Preset::toInstallConfig, donc cette source est cohérente dans les 2 cas.
    # Le snapshot reste la source de vérité par machine (peut diverger du
    # preset après modifications ultérieures).
    sql = """
        SELECT i.id AS install_id, i.machine_id, i.action_id,
               m.hostname, m.mac, m.install_config_json,
               a.token AS action_token, a.type AS action_type
        FROM installations i
        JOIN machines m ON i.machine_id = m.id
        LEFT JOIN actions a ON i.action_id = a.id
        WHERE i.ansible_status = 'pending' AND (:install_id IS NULL OR i.id = :install_id)
          AND NOT EXISTS (
              SELECT 1 FROM machine_events e
              WHERE e.action_id = i.action_id AND e.checkpoint = 'os_first_boot_expected'
                AND NOT EXISTS (
                    SELECT 1 FROM machine_events b
                    WHERE b.action_id = e.action_id AND b.checkpoint = 'os_first_boot'
                )
          )
          AND (
            :wait_for_boot = 0
            OR a.id IS NULL
            OR a.status NOT IN ('pending', 'running')
            OR a.type NOT IN ('install_only', 'reinstall')
            OR COALESCE(i.install_status, '') <> 'success'
            OR COALESCE(unixepoch(i.ended_at), 0) + :boot_timeout <= unixepoch()
            OR EXISTS (
                SELECT 1 FROM machine_events
                WHERE action_id = a.id AND checkpoint = 'os_first_boot'
            )
            OR (
                EXISTS (SELECT 1 FROM settings WHERE key = 'ansible_enabled' AND value = 'on')
                AND CASE WHEN json_valid(m.install_config_json) THEN
                    json_type(m.install_config_json, '$.ansible_role') = 'text'
                    AND trim(json_extract(m.install_config_json, '$.ansible_role')) <> ''
                ELSE 0 END
            )
          )
        ORDER BY i.created_at, i.id LIMIT 1
    """
    # In guided Rust mode, the no-role path must keep the action token
    # valid through first boot. Real playbooks already wait for that
    # checkpoint and must reach their existing timeout/fallback handling.
    arguments = {
        "wait_for_boot": os.environ.get("PXE_RUST_GUIDED") == "1",
        "boot_timeout": _OS_FIRST_BOOT_TIMEOUT_S,
        "install_id": installation_id,
    }
    with db_connect() as db:
        row = db.execute(sql, arguments).fetchone()
        if not row:
            return None
        job = dict(row)
        # Extrait role + extra_vars du snapshot. JSON malformé / clé absente
        # → None (process_ansible_job traitera comme 'no_role' propre).
        cfg = {}
        try:
            cfg = json.loads(job.get("install_config_json") or "") or {}
        except (json.JSONDecodeError, TypeError):
            pass
        job["ansible_role"] = cfg.get("ansible_role") if isinstance(cfg, dict) else None
        job["ansible_extra_vars"] = cfg.get("ansible_extra_vars") if isinstance(cfg, dict) else None
        return job


# ============================================================================
# Helpers ansible-playbook partagés entre run_playbook et run_ansible_redeploy_job
# ============================================================================

def _verify_repository_remote(*, push: bool = False) -> str:
    """Require the effective origin and current branch selected by the operator."""
    expected = db_setting('ansible_repo_url', '').strip()
    branch = db_setting('ansible_repo_branch', 'main').strip() or 'main'
    if not expected:
        raise ValueError('Aucun dépôt Git configuré pour cette opération')
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._/-]{0,254}', branch):
        raise ValueError('Branche Git configurée invalide')
    _workspace("verify", url=expected, branch=branch, push=push)
    return branch


def git_pull_workdir(log_callback) -> tuple[bool, str]:
    """Update the configured checkout; callers refuse execution after failure."""
    try:
        branch = _verify_repository_remote()
    except (OSError, ValueError) as error:
        message = f"[worker] Synchronisation du dépôt refusée : {error}\n"
        log_callback(message)
        return False, message
    profile_path = db_setting("ansible_repo_profile", "").strip()
    if profile_path:
        try:
            profile = _workspace("pull", branch=branch, profile_path=profile_path)
            message = (f"[worker] Profil {profile['name']} actualisé : "
                       f"{len(profile['paths'])} chemins, modèles dans {profile['presets_path']}\n")
            log_callback(message)
            return True, message
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            message = f"[worker] Actualisation du profil PXE refusée : {error}\n"
            log_callback(message)
            return False, message
    try:
        _legacy_repository_guard()
    except ValueError as error:
        message = f"[worker] Actualisation du dépôt refusée : {error}\n"
        log_callback(message)
        return False, message
    try:
        report = _workspace("pull", branch=branch, profile_path="")
    except (OSError, ValueError):
        message = "[worker] Échec de synchronisation Git ; le clone est conservé.\n"
        log_callback(message)
        return False, message
    log_callback(f"[worker] git pull OK\n{report}\n")
    return True, report


def playbook_command(executable: str, playbook: str, hostname: str, target_user: str,
                     extra_vars: str | None, *, remote: bool = False) -> tuple[list[str], list[str]]:
    """The command of an installation and of its redeploy, with the copy fit for the logs."""
    # -u ne sert que de défaut : un ansible_user de l'inventaire reste prioritaire.
    cmd = [executable, playbook, "--limit", hostname, "-u", target_user]
    # --private-key : surcharge ansible_ssh_private_key_file (~/.ssh/ansible_automation
    # qui s'expanse en /root/.ssh/... car le worker tourne en root, alors que la clé
    # est dans /home/ansible/.ssh/...). La CLI ansible-playbook a priorité sur les
    # group_vars/host_vars, contrairement à la var d'env ANSIBLE_PRIVATE_KEY_FILE.
    ansible_key = os.path.join(ansible_home(), ".ssh", "ansible_automation")
    if not remote and os.path.exists(ansible_key):
        cmd += ["--private-key", ansible_key]
    extra = (extra_vars or "").strip()
    if not extra:
        return cmd, list(cmd)
    return cmd + ["-e", extra], cmd + ["-e", "[valeurs masquées]"]


# `--limit` takes a pattern, not a name: these select other machines, or this server.
# server/src/ansible_hosts.rs holds the same rule for what the console accepts.
_ANSIBLE_NAMES = frozenset({"all", "ungrouped", "localhost", "127.0.0.1"})
# Letters of any alphabet: none of them means anything in a pattern.
_LITERAL_NAME = re.compile(r"[\w.-]+")
TARGET_REFUSED = ("Ansible lirait le nom « {} » comme un groupe, un motif ou le serveur lui-même : le playbook "
                  "n’est pas lancé. Reprogrammez l’installation sous un autre nom, ou renommez le groupe "
                  "de l’inventaire.")
TARGET_UNKNOWN = ("Aucune machine nommée « {} » dans l’inventaire Ansible : le playbook n’est pas lancé. "
                  "Ajoutez-la à l’inventaire sous ce nom, puis relancez.")


class RemoteRefused(RuntimeError):
    """A remote job that must not open a connection; the message says why."""


class TargetRefused(RuntimeError):
    """`--limit` would not select the one machine that bears this name."""


def names_other_hosts(hostname: str) -> bool:
    return hostname in _ANSIBLE_NAMES or not _LITERAL_NAME.fullmatch(hostname)


def require_single_target(hostname: str, executable: str, cwd: str, env: dict, options: dict,
                          vault_fd: int, playbook_dir: str | None = None) -> dict:
    """Refuse a name that the inventory of this run does not give to a machine, before anything runs.

    Ansible would read it as a group, or find nothing. A machine wins over a group of the same name.
    Returns the variables of that machine, with those next to the playbook when `playbook_dir` is given."""
    try:
        listing = subprocess.run(
            [os.path.join(os.path.dirname(executable), "ansible-inventory"), "--list",
             *(["--playbook-dir", playbook_dir] if playbook_dir else [])],
            # Ansible writes its verbose and debug messages on stdout, before the listing.
            cwd=cwd, env={**env, "ANSIBLE_VERBOSITY": "0", "ANSIBLE_DEBUG": "0"}, stdin=subprocess.DEVNULL,
            capture_output=True, text=True, check=True, timeout=300, pass_fds=(vault_fd,), **options,
        )
        document = json.loads(listing.stdout)
        hostvars = document.pop("_meta", {}).get("hostvars", {}).get(hostname, {})
        # An empty group has no entry of its own: its parent still names it.
        groups = set(document).union(*(group.get("children", []) for group in document.values()))
        hosts = set().union(*(group.get("hosts", []) for group in document.values()))
    except (OSError, ValueError, TypeError, AttributeError, subprocess.SubprocessError) as error:
        detail = getattr(error, "stderr", None) or ""
        if isinstance(detail, bytes):  # A timeout keeps the output undecoded.
            detail = detail.decode("utf-8", "replace")
        detail = detail.strip()[-2000:]
        raise TargetRefused("Inventaire Ansible illisible : le nom de la cible ne peut pas être vérifié, "
                            f"le playbook n’est pas lancé.{chr(10) + detail if detail else ''}") from error
    # The console cannot read the inventory: it refuses these names from what was last seen here.
    db_set_setting("ansible_inventory_groups", json.dumps(sorted(groups - hosts)))
    if hostname not in hosts:
        raise TargetRefused((TARGET_REFUSED if hostname in groups else TARGET_UNKNOWN).format(hostname))
    return hostvars


def ensure_ansible_repository_current(log_callback) -> bool:
    """Actualise le dépôt configuré ; accepte un workspace local sans dépôt."""
    if not db_setting("ansible_repo_url", ""):
        return True
    return git_pull_workdir(log_callback)[0]


def ansible_home() -> str:
    return '/var/lib/pxe-tools-ansible/home' if os.environ.get('PXE_ANSIBLE_MODE') == 'system' else '/home/ansible'


def ansible_execution_identity(name: str | None = None) -> tuple[int, int, dict]:
    """The optional runtime and playbooks run as the non-root appliance account."""
    name = name or ('pxe-tools-ansible' if os.environ.get('PXE_ANSIBLE_MODE') == 'system' else 'ansible')
    try:
        account = pwd.getpwnam(name)
        dedicated_group = grp.getgrnam(name).gr_gid
        groups = set(os.getgrouplist(name, account.pw_gid))
    except (KeyError, OSError) as error:
        raise RuntimeError('Compte Ansible local indisponible') from error
    if (account.pw_uid == 0 or account.pw_gid == 0 or account.pw_gid != dedicated_group
            or groups != {account.pw_gid}):
        raise RuntimeError('Le compte Ansible possède des groupes inattendus ou privilégiés')
    if os.geteuid() == 0:
        options = {'user': account.pw_uid, 'group': account.pw_gid, 'extra_groups': [], 'umask': 0o077}
    elif os.geteuid() == account.pw_uid and os.getegid() == account.pw_gid:
        options = {'umask': 0o077}
    else:
        raise RuntimeError('Impossible de prendre l’identité Ansible non privilégiée')
    return account.pw_uid, account.pw_gid, options


def resolve_ansible_runtime(account: str | None = None, *, home: str | None = None) -> tuple[str, int, int, dict]:
    """Validate the selected optional environment as its owner, never as root."""
    mode = os.environ.get('PXE_ANSIBLE_MODE', 'volume')
    if mode == 'system':
        if os.environ.get('PXE_ANSIBLE_RUNTIME', ''):
            raise RuntimeError('Configuration Ansible ambiguë : choisir un seul runtime')
        uid, gid, options = ansible_execution_identity(account)
        executable = '/usr/bin/ansible-playbook'
        try:
            for path in ('/usr', '/usr/bin', executable):
                item = os.lstat(path)
                if item.st_uid != 0 or item.st_mode & 0o022:
                    raise ValueError('unsafe runtime ownership')
                if path == executable and (not stat.S_ISREG(item.st_mode) or not os.access(path, os.X_OK)):
                    raise ValueError('unsafe runtime executable')
                if path != executable and not stat.S_ISDIR(item.st_mode):
                    raise ValueError('unsafe runtime directory')
            package = subprocess.run(['/usr/bin/dpkg-query', '-W', '-f=${Status}', 'ansible-core'],
                                     check=True, capture_output=True, text=True, timeout=10)
            owner = subprocess.run(['/usr/bin/dpkg-query', '-S', executable],
                                   check=True, capture_output=True, text=True, timeout=10)
            if package.stdout.strip() != 'install ok installed' or owner.stdout.strip() != 'ansible-core: ' + executable:
                raise ValueError('runtime package not installed or not owning executable')
            key_path = os.environ.get('PXE_MASTER_KEY_PATH') or '/etc/pxe-tools/master.key'
            # A previously installed SQLite database may predate the private
            # creation umask. Test the actual effective account permissions,
            # including ACLs and searchable directories, rather than chmod data.
            guard = (
                'import os,sys; files=sys.argv[1:]; '
                'bad=any(os.access(p,os.R_OK) or os.access(p,os.W_OK) for p in files); '
                'bad=bad or any(os.access(os.path.dirname(p),os.W_OK) for p in files); '
                'sys.exit(1 if bad else 0)'
            )
            subprocess.run(['/usr/bin/python3', '-c', guard, DB_PATH, DB_PATH+'-wal', DB_PATH+'-shm', key_path],
                           cwd='/', env={'PATH':'/usr/bin:/bin', 'LANG':'C.UTF-8', 'PYTHONNOUSERSITE':'1'},
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, check=True, timeout=10, **options)
            subprocess.run([executable, '--version'], cwd='/',
                           env={'HOME':home or ansible_home(),
                                'PATH':'/usr/bin:/bin', 'LANG':'C.UTF-8',
                                'PYTHONNOUSERSITE':'1'},
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, check=True, timeout=15, **options)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            raise RuntimeError('Ansible système absent, incompatible ou non vérifiable') from error
        return executable, uid, gid, options
    if mode != 'volume':
        raise RuntimeError('Mode Ansible non pris en charge')
    runtime = os.environ.get('PXE_ANSIBLE_RUNTIME', '')
    if runtime != '/var/lib/pxe-ansible':
        raise RuntimeError('Runtime Ansible non installé ou volume non configuré')
    uid, gid, options = ansible_execution_identity()
    helper = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'ansible_runtime.py')
    try:
        result = subprocess.run([sys.executable, helper, '--runtime', runtime, 'status'],
                                env={'HOME':'/home/ansible','PATH':'/usr/bin:/bin',
                                     'LANG':'C.UTF-8','PYTHONDONTWRITEBYTECODE':'1'},
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, text=True, timeout=15,
                                check=True, **options)
        status = json.loads(result.stdout)
        if not isinstance(status, dict):
            raise ValueError('invalid runtime status')
        identifier = status.get('runtime')
        if status.get('state') != 'ready' or not isinstance(identifier, str) or not re.fullmatch(r'env-[a-z0-9_]{8}', identifier):
            raise ValueError('runtime not ready')
    except (OSError, ValueError, TypeError, subprocess.SubprocessError) as error:
        raise RuntimeError('Runtime Ansible absent, incompatible ou non vérifiable') from error
    return os.path.join(runtime, 'runtimes', identifier, 'bin', 'ansible-playbook'), uid, gid, options


def ansible_subprocess_env(vault_password_file: str) -> dict:
    # Do not pass the worker's unrelated environment and credentials to the
    # playbook; explicit Ansible options are still available to the operator.
    env = {key: value for key, value in os.environ.items() if key.startswith('ANSIBLE_')}
    env.update({'HOME':ansible_home(), 'PATH':'/usr/local/bin:/usr/bin:/bin', 'LANG':'C.UTF-8',
                'PYTHONNOUSERSITE':'1',
                'ANSIBLE_HOST_KEY_CHECKING':'True', 'ANSIBLE_VAULT_PASSWORD_FILE':vault_password_file})
    return env


TARGET_RECEIPT_PLUGINS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "callback_plugins")


@contextmanager
def target_receipt():
    """Anonymous memory where the pxe_provision_receipt callback reports its run."""
    descriptor = os.memfd_create("pxe-ansible-receipt", flags=os.MFD_CLOEXEC)
    try:
        yield descriptor
    finally:
        os.close(descriptor)


def ansible_setting(name: str, executable: str, cwd: str, env: dict, options: dict):
    """A setting of this run, from an ansible.cfg, the environment or Ansible's defaults."""
    dump = subprocess.run(
        [os.path.join(os.path.dirname(executable), "ansible-config"), "dump", "--format", "json"],
        cwd=cwd, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True,
        check=True, timeout=60, **options,
    )
    return next(item["value"] for item in json.loads(dump.stdout) if item["name"] == name)


def configured_inventories(executable: str, cwd: str, env: dict, options: dict) -> list[str]:
    """ANSIBLE_INVENTORY replaces the configured inventories: a remote server is added to them,
    so that it receives the variables of its group."""
    try:
        paths = ansible_setting("DEFAULT_HOST_LIST", executable, cwd, env, options)
        if isinstance(paths, list) and all(isinstance(path, str) and "," not in path for path in paths):
            return [path for path in paths if os.path.exists(os.path.join(cwd, path))]
    except (OSError, ValueError, TypeError, KeyError, StopIteration, subprocess.SubprocessError) as error:
        raise TargetRefused("Configuration Ansible illisible : l’inventaire du dépôt ne peut pas être "
                            "complété, le playbook n’est pas lancé.") from error
    raise TargetRefused("Un chemin d’inventaire Ansible contient une virgule : le serveur ne peut pas y être ajouté.")


def configured_callback_plugins(executable: str, cwd: str, env: dict, options: dict) -> list[str]:
    """Callback paths of this run."""
    try:
        paths = ansible_setting("DEFAULT_CALLBACK_PLUGIN_PATH", executable, cwd, env, options)
        if isinstance(paths, list) and all(isinstance(path, str) for path in paths):
            return paths
    except (OSError, ValueError, TypeError, KeyError, StopIteration, subprocess.SubprocessError) as error:
        logging.warning("ansible-config dump unavailable, keeping only ANSIBLE_CALLBACK_PLUGINS: %s", error)
    return [path for path in env.get("ANSIBLE_CALLBACK_PLUGINS", "").split(os.pathsep) if path]


def target_receipt_env(env: dict, hostname: str, receipt: int, executable: str, cwd: str, options: dict) -> dict:
    """Load the receipt callback for `hostname`; `receipt` must be in pass_fds.

    ANSIBLE_CALLBACK_PLUGINS replaces the configured paths: they are kept
    after ours, so an operator's callbacks still load.
    """
    plugins = [TARGET_RECEIPT_PLUGINS, *configured_callback_plugins(executable, cwd, env, options)]
    return {**env, "ANSIBLE_CALLBACK_PLUGINS": os.pathsep.join(plugins),
            "PXE_PROVISION_TARGET": hostname, "PXE_PROVISION_RECEIPT_FD": str(receipt)}


def target_untouched(hostname: str, receipt: int) -> str | None:
    """Why an ansible-playbook exit code 0 does not prove work on `hostname`."""
    try:
        report = json.loads(os.pread(receipt, 4096, 0))
        reached, effective = report["target_reached"], report["effective_tasks"]
    except (ValueError, KeyError, TypeError):
        return "le contrôle d’exécution pxe_provision_receipt n’a rendu aucun compte"
    if reached is not True:
        return (f"aucune tâche ne visait {hostname} : vérifier la ligne hosts: du playbook "
                "et le nom de la machine dans l’inventaire")
    if not isinstance(effective, int) or effective < 1:
        return (f"aucune tâche n’a agi sur {hostname} : seules des tâches ignorées, locales "
                "(debug, assert, set_fact…), de collecte de faits ou déléguées ont été exécutées")
    return None


def publish_ansible_runtime_status() -> None:
    """Publish a time-limited observation; execution always revalidates it."""
    if os.environ.get('PXE_ANSIBLE_MODE', 'volume') == 'volume' and not os.environ.get('PXE_ANSIBLE_RUNTIME', ''):
        state = 'not_configured'
    else:
        try:
            resolve_ansible_runtime()
            state = 'ready'
        except RuntimeError:
            state = 'unavailable'
    status = {'state': state, 'checked_at': int(time.time())}
    scope = [db_setting(key, '') for key in (
        'ansible_repo_url', 'ansible_repo_branch', 'ansible_repo_profile', 'ansible_playbooks_dir'
    )]
    if scope[2].strip():
        status['profile_fingerprint'] = hashlib.sha256('\0'.join(scope).encode()).hexdigest()
        try:
            _verify_repository_remote()
            profile = _repository_profile(scope[2].strip())
            status['playbooks'] = sorted(profile['playbooks'])
        except (ValueError, OSError, subprocess.SubprocessError):
            pass
    db_set_setting('ansible_runtime_status', json.dumps(status))
    candidate = {}
    if (scope[2].strip() and db_setting("ansible_approved_sources") == "on"
            and "playbooks" in status):
        try:
            candidate = _workspace("sources", profile_path=scope[2].strip())
            from ansible_approved_sources import MAX_RECEIPT_BYTES
            if len(json.dumps(candidate, ensure_ascii=False).encode()) > MAX_RECEIPT_BYTES:
                candidate = {}
        except (ValueError, OSError, subprocess.SubprocessError):
            pass
    if candidate:
        candidate.update(profile_fingerprint=status["profile_fingerprint"], checked_at=status["checked_at"])
    if candidate or db_setting("ansible_approved_candidate"):
        db_set_setting("ansible_approved_candidate", json.dumps(candidate, ensure_ascii=False) if candidate else "")


def ansible_needs_vault(job: dict) -> bool:
    """Même garde que run_playbook : sans Ansible, rôle ou hôte, aucun playbook ne part."""
    return (
        is_ansible_enabled()
        and bool((job.get("ansible_role") or "").strip())
        and bool((job.get("hostname") or "").strip())
    )


# Le système installé signale sa disponibilité même si son UEFI démarre
# directement sur le disque et que le serveur ne voit aucun DHCP PXE.
_OS_FIRST_BOOT_CP = "os_first_boot"
_OS_FIRST_BOOT_ASSUMED_CP = "os_first_boot_assumed"
_OS_FIRST_BOOT_TIMEOUT_S = 600


def _wait_for_checkpoint(
    action_id: int,
    checkpoint_code: str,
    timeout_s: int,
    interval_s: float = 5.0,
) -> bool:
    """Poll machine_events jusqu'à réception du checkpoint pour cette action.

    Retourne True si le checkpoint est reçu dans le délai imparti, False sinon
    (timeout). Le poll est local à la DB SQLite (loopback, pas de HTTP).
    """
    if not action_id or action_id <= 0:
        return False
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        try:
            with db_connect() as db:
                row = db.execute(
                    "SELECT 1 FROM machine_events "
                    "WHERE action_id = ? AND checkpoint = ? LIMIT 1",
                    (action_id, checkpoint_code),
                ).fetchone()
            if row:
                return True
        except Exception as e:
            logging.warning("_wait_for_checkpoint(%s) DB poll failed: %s", checkpoint_code, e)
        time.sleep(interval_s)
    return False


def wait_for_os_first_boot(
    action_id: int,
    timeout_s: int = _OS_FIRST_BOOT_TIMEOUT_S,
    interval_s: float = 5.0,
) -> bool:
    """Cf. _wait_for_checkpoint(os_first_boot)."""
    return _wait_for_checkpoint(action_id, _OS_FIRST_BOOT_CP, timeout_s, interval_s)


def update_install(install_id: int, **fields) -> None:
    if not fields:
        return
    cols = ", ".join(f"{k} = ?" for k in fields)
    values = list(fields.values()) + [install_id]
    with db_connect() as db:
        db.execute(f"UPDATE installations SET {cols} WHERE id = ?", values)

    # Hook : si on touche un état terminal d'install ou ansible, déclencher
    # Action::recomputeEndState côté PHP. update_install court-circuite
    # Installation::setAnsibleStatus (qui invoquerait normalement le hook),
    # donc on rejoue l'effet manuellement via l'endpoint internal pour que
    # l'action parente passe à success/failed.
    terminal = (
        fields.get("ansible_status") in ("success", "failed", "no_role")
        or fields.get("install_status") in ("success", "failed")
    )
    if terminal:
        with db_connect() as db:
            row = db.execute(
                "SELECT action_id FROM installations WHERE id = ?",
                (install_id,),
            ).fetchone()
        if row and row[0]:
            trigger_recompute_action(int(row[0]))


def append_install_log(install_id: int, line: str) -> None:
    with db_connect() as db:
        db.execute(
            "UPDATE installations SET ansible_log = COALESCE(ansible_log, '') || ? WHERE id = ?",
            (line, install_id),
        )


def update_machine_status(machine_id: int, status: str) -> None:
    with db_connect() as db:
        db.execute("UPDATE machines SET status = ? WHERE id = ?", (status, machine_id))


def trigger_recompute_action(action_id: int) -> bool:
    """POST /api/internal/action/{id}/recompute pour forcer un Action::recomputeEndState.

    POURQUOI : le worker met à jour installations.ansible_status directement en SQL
    (via update_install) pour les états terminaux ('success', 'failed', 'no_role'),
    court-circuitant les hooks PHP (Installation::setAnsibleStatus) qui appellent
    normalement recomputeEndState. Sans cet appel HTTP, l'action parente reste
    'running' indéfiniment alors que tous les sous-jobs sont terminaux.

    Best-effort : si l'appel échoue, l'action reste running et sera recomputée
    plus tard manuellement ou via un autre hook.
    """
    if not action_id or action_id <= 0:
        return False
    url = f"http://{CHECKPOINT_API_HOST}:80/api/internal/action/{action_id}/recompute"
    req = urllib.request.Request(url, data=b"", method="POST")
    try:
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status == 200
    except Exception as e:
        logging.warning("trigger_recompute_action failed (action_id=%s): %s", action_id, e)
        return False


CHECKPOINT_RETRY_DELAY_S = 2.0


def send_checkpoint(token: str, mac: str, code: str, payload: dict | None = None, level: str | None = None,
                    *, confirmed: bool = False) -> bool:
    """Émet un ping checkpoint vers /api/internal/checkpoint (best-effort).

    POURQUOI urllib (stdlib) plutôt que requests : la lib `requests` n'est pas
    garantie présente dans le container worker (image debian:trixie-slim
    + python3 + python3-jinja2 + python3-nacl uniquement). urllib couvre le
    POST simple sans dépendance supplémentaire.

    `level` optionnel ('error') pour marquer un checkpoint en erreur côté UI.
    Transmis en query string (pxe_subnet filter côté controller accepte).

    Sans `confirmed`, retourne True si HTTP 200 reçu. Avec `confirmed`, la
    console doit répondre `accepted` : sinon le même envoi part une seconde
    fois, sous la même clé X-PXE-Checkpoint-Id pour qu'elle ne l'enregistre
    qu'une fois. `closed` (action déjà terminée) est définitif. Pas
    d'exception remontée : le checkpoint ne doit jamais bloquer le flow appelant.
    """
    if not token or not mac or not code:
        return False
    # SEC-02 : token passé via header Authorization (plus en query string)
    # pour éviter la journalisation par nginx access log / php-fpm log.
    qs_params: dict = {"mac": mac, "code": code}
    if level:
        qs_params["level"] = level
    qs = urllib.parse.urlencode(qs_params)
    url = f"{CHECKPOINT_API_URL}?{qs}"
    body_bytes: bytes | None = None
    headers = {"Authorization": f"Bearer {token}"}
    if payload is not None:
        body_bytes = json.dumps(payload).encode("utf-8")
        headers["Content-Type"] = "application/json"
    if confirmed:
        headers["X-PXE-Checkpoint-Id"] = os.urandom(16).hex()
    req = urllib.request.Request(url, data=body_bytes or b"", method="POST", headers=headers)
    for attempt in range(2 if confirmed else 1):
        if attempt:
            time.sleep(CHECKPOINT_RETRY_DELAY_S)
        try:
            with urllib.request.urlopen(req, timeout=5) as resp:
                if not confirmed:
                    return resp.status == 200
                reply = resp.read(64)
            if reply == b"accepted\n":
                return True
            logging.warning("send_checkpoint not accepted (code=%s, attempt=%d): %r", code, attempt + 1, reply)
            if reply == b"closed\n":
                return False
        except Exception as e:
            logging.warning("send_checkpoint failed (code=%s, attempt=%d): %s", code, attempt + 1, e)
    return False


def send_install_checkpoint(job: dict, code: str, payload: dict | None = None, level: str | None = None) -> None:
    """Jalon confirmé d'une installation ; sa perte définitive est écrite dans son journal Ansible."""
    token, mac = job.get("action_token"), job.get("mac")
    if not (job.get("action_id") and token and mac):
        return
    if not send_checkpoint(str(token), str(mac), code, payload, level, confirmed=True):
        append_install_log(
            job["install_id"],
            f"[worker] La console n’a pas enregistré le jalon {code} (action déjà close, "
            "ou aucune confirmation après deux envois) : la liste des étapes peut rester incomplète.\n",
        )


def run_render_postboot_job(job: dict) -> None:
    """Handler init_job 'action:render_postboot:N' — rend postboot.sh + service
    pour l'action N. Enqueueé par PHP au moment de la création de l'action
    (installSubmit / bulkInstall), bien AVANT que la machine boote en install
    et tente le wget /pxe/postboot/{N}/postboot.sh depuis son late_command.

    POURQUOI éager (init_job) au lieu de lazy (process_ansible_job) : le rendu
    lazy se faisait après la phase ansible, donc le late_command du preseed
    obtenait 404 sur le wget postboot.sh → service systemd jamais installé →
    pas de ping os_first_boot côté API → checkpoint manquant dans la checklist.
    """
    job_id = job["id"]
    job_type = job["job_type"]
    if os.environ.get("PXE_RUST_GUIDED") == "1":
        subprocess.run(
            ["/usr/lib/pxe-tools/pxe-tools-server", "--run-postboot-job", DB_PATH, str(job_id),
             os.path.abspath(POSTBOOT_TEMPLATES_DIR), os.path.abspath(POSTBOOT_OUTPUT_DIR)],
            check=True, timeout=15,
        )
        return
    try:
        action_id = int(job_type.rsplit(":", 1)[-1])
    except (IndexError, ValueError):
        update_init_job(job_id, status="failed", message=f"action_id invalide dans {job_type}", ended_at=now(), updated_at=now())
        return

    update_init_job(job_id, status="running", started_at=now(), updated_at=now())

    with db_connect() as db:
        row = db.execute(
            "SELECT a.token, m.mac FROM actions a JOIN machines m ON a.machine_id = m.id WHERE a.id = ?",
            (action_id,),
        ).fetchone()
    if not row:
        update_init_job(job_id, status="failed", message=f"action {action_id} introuvable", ended_at=now(), updated_at=now())
        return

    pxe_ip = db_setting("pxe_ip", "")
    if not pxe_ip:
        update_init_job(job_id, status="failed", message="setting pxe_ip non configuré", ended_at=now(), updated_at=now())
        return

    out_dir = render_postboot_for_action(action_id, str(row["token"]), str(row["mac"]), pxe_ip)
    if out_dir:
        update_init_job(job_id, status="success", ended_at=now(), updated_at=now(), message=f"Postboot rendu dans {out_dir}")
    else:
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(), message="render_postboot_for_action a échoué (cf. stderr worker)")


# ============================================================================
# Helpers reboot SSH+WoL (init_jobs 'action:reboot:N', 'machine:reboot:M',
# 'machine:shutdown:M')
# ============================================================================
#
# Toutes les opérations SSH sur les machines installées passent par worker.py
# (et non par PHP-FPM) par design : la clé `ansible_automation` est en 0600
# owner `ansible`, et www-data n'y a délibérément PAS accès. Le bit `x` sur le
# répertoire 0701 permet seulement `file_exists()` côté PHP (status display
# /settings/ansible), pas la lecture du contenu. Le secret reste cantonné aux
# process root/ansible. Cf. compose/.env.example § WORKER_SSH_DIR.

_ANSIBLE_SSH_KEY = os.path.join(ansible_home(), ".ssh", "ansible_automation")
# Même règle que AnsibleConfiguration::TARGET_USER_PATTERN côté PHP.
_TARGET_USER_RE = re.compile(r"[a-z_][a-z0-9_-]{0,31}")


def ansible_target_user() -> str | None:
    """Compte technique créé par le preseed ; None si le réglage est invalide."""
    user = (db_setting("ansible_target_user", "ansible") or "ansible").strip()
    return user if _TARGET_USER_RE.fullmatch(user) and user != "root" else None


_IPV4_RE = re.compile(r"^\d{1,3}(\.\d{1,3}){3}$")
_MAC_RE = re.compile(r"^([0-9a-f]{2}:){5}[0-9a-f]{2}$")
_DHCP_IP_RE = re.compile(r'"dhcp_ip"\s*:\s*"([0-9.]+)"')
_DHCP_CHECKPOINTS = ("dhcp_request_install", "dhcp_request_wipe", "dhcp_request_disktest")


def _json_dict(raw) -> dict:
    try:
        value = json.loads(raw or "")
    except (json.JSONDecodeError, TypeError):
        return {}
    return value if isinstance(value, dict) else {}


def _snapshot_static_ip(install_config: dict) -> str | None:
    """IP statique de l'interface primaire du snapshot d'install (plan
    `network`, sinon colonnes legacy `network_mode`/`static_ip`)."""
    network = install_config.get("network")
    interfaces = network.get("interfaces") if isinstance(network, dict) else None
    if isinstance(interfaces, list) and interfaces:
        try:
            primary = interfaces[int(network.get("primary") or 0)]
        except (IndexError, TypeError, ValueError):
            return None
        if isinstance(primary, dict) and isinstance(primary.get("bond"), dict):
            name = primary["bond"].get("name")
            master = next((iface for iface in interfaces if isinstance(iface, dict)
                           and isinstance(iface.get("bond"), dict)
                           and iface["bond"].get("name") == name
                           and iface["bond"].get("role") == "master"), None)
            if master is not None:
                primary = master
        if not isinstance(primary, dict) or primary.get("mode") != "static":
            return None
        static = primary.get("static")
        return str(static.get("ip") or "").strip() if isinstance(static, dict) else None
    if install_config.get("network_mode") == "static":
        return str(install_config.get("static_ip") or "").strip()
    return None


def _last_known_ip(machine_id: int) -> str | None:
    """IP à cibler en SSH avant repli WoL (best-effort), par ordre de
    priorité : dernier event DHCP ; IP statique du snapshot d'install (une
    machine installée en statique n'émet plus d'event DHCP). Chaque candidate
    doit être une IPv4 valide, sinon on passe à la suivante. None si aucune.
    inventory_json.discovery_ip est exclue volontairement : cette IP peut avoir
    été réattribuée à une autre machine, et le reboot SSH y enverrait la clé
    Ansible."""
    with db_connect() as db:
        placeholders = ",".join("?" * len(_DHCP_CHECKPOINTS))
        event = db.execute(
            f"SELECT message FROM machine_events "
            f"WHERE machine_id = ? AND checkpoint IN ({placeholders}) "
            f"ORDER BY id DESC LIMIT 1",
            (machine_id, *_DHCP_CHECKPOINTS),
        ).fetchone()
        machine = db.execute(
            "SELECT install_config_json FROM machines WHERE id = ?",
            (machine_id,),
        ).fetchone()

    dhcp_match = _DHCP_IP_RE.search(str(event["message"])) if event and event["message"] else None
    candidates = [
        dhcp_match.group(1) if dhcp_match else None,
        _snapshot_static_ip(_json_dict(machine["install_config_json"])) if machine else None,
    ]
    return next((ip for ip in candidates if ip and _IPV4_RE.match(ip)), None)


def _ssh_remote_disconnect(output: str) -> bool:
    """Recognize an SSH session cut by the remote host during a power action.

    Exit code 255 alone also covers connection timeouts and routing errors.
    Those must reach the WoL fallback instead of being reported as a reboot.
    """
    lowered = output.lower()
    return any(signature in lowered for signature in (
        "closed by remote host",
        "connection reset by peer",
        "broken pipe",
    ))


def _ssh_reboot(ip: str) -> tuple[bool, str | None]:
    """Tente `sudo systemctl reboot` via SSH sur la machine cible.

    Une déconnexion avant réception du statut est signalée comme non
    confirmée ; elle ne démontre pas que la commande a été exécutée.

    Retourne (True, None) si succès, (False, reason) sinon.
    """
    if not _IPV4_RE.match(ip):
        return False, f"ip invalide: {ip}"
    user = ansible_target_user()
    if user is None:
        return False, "nom du compte technique invalide"
    cmd = [
        "ssh",
        "-i", _ANSIBLE_SSH_KEY,
        "-o", "StrictHostKeyChecking=yes",
        "-o", "ConnectTimeout=3",
        "-o", "BatchMode=yes",
        "-o", "LogLevel=ERROR",
        f"{user}@{ip}",
        "sudo systemctl reboot",
    ]
    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            timeout=10,
        )
    except subprocess.TimeoutExpired:
        return False, "ssh timeout"
    except Exception as e:
        return False, f"ssh exception: {e}"

    rc = proc.returncode
    stderr_raw = (proc.stdout or "") + "\n" + (proc.stderr or "")
    # Strip debug lines (qui peuvent leaker IPs/users/versions).
    stderr_clean = re.sub(r"^debug\d:.*$", "", stderr_raw, flags=re.MULTILINE)
    stderr_clean = re.sub(r"\n+", "\n", stderr_clean).strip()
    # Sanitize path clé SSH (cf. SEC-01).
    stderr_clean = stderr_clean.replace(_ANSIBLE_SSH_KEY, "<key>")

    if rc == 0:
        return True, None
    if rc == 255 and _ssh_remote_disconnect(stderr_clean):
        return False, "session SSH interrompue : résultat non confirmé"
    reason = stderr_clean if stderr_clean else f"ssh rc={rc}"
    return False, reason


def _wol_send_single(mac: str, broadcast: str, port: int = 9) -> bool:
    """Envoie un magic packet WoL sur un broadcast. Retourne True si sendto OK."""
    hex_mac = re.sub(r"[^0-9a-f]", "", mac.lower())
    if len(hex_mac) != 12:
        return False
    try:
        mac_bytes = bytes.fromhex(hex_mac)
    except ValueError:
        return False
    packet = b"\xff" * 6 + mac_bytes * 16
    sock = None
    try:
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM, socket.IPPROTO_UDP)
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
        sock.sendto(packet, (broadcast, port))
        return True
    except OSError:
        return False
    finally:
        if sock is not None:
            sock.close()


def _wol_send(mac: str) -> bool:
    """Send a magic packet only to the explicitly configured subnet broadcast."""
    mac_norm = mac.lower()
    if not _MAC_RE.match(mac_norm):
        return False
    cidr = db_setting("pxe_subnet", "").strip()
    parts = cidr.split("/")
    if len(parts) != 2 or not re.fullmatch(r"(?:0|[1-9]|[12][0-9]|3[0-2])", parts[1]):
        return False
    try:
        network = ipaddress.IPv4Network(cidr, strict=False)
    except ValueError:
        return False
    if network.prefixlen >= 31:
        return False
    return _wol_send_single(mac_norm, str(network.broadcast_address))


def _log_machine_event(machine_id: int, action_id: int | None, level: str, message: str) -> None:
    """Équivalent MachineEvent::log() PHP — INSERT direct dans machine_events.
    Best-effort : on log une warning Python si l'INSERT échoue mais on ne
    propage pas (le worker continue son job)."""
    try:
        with db_connect() as db:
            db.execute(
                "INSERT INTO machine_events (machine_id, level, message, checkpoint, action_id) "
                "VALUES (?, ?, ?, NULL, ?)",
                (machine_id, level, message, action_id),
            )
    except Exception as e:
        logging.warning("_log_machine_event failed (machine=%s): %s", machine_id, e)


def run_reboot_job(job: dict) -> None:
    """Handler init_job 'action:reboot:N' — reboote la machine associée à
    l'action N via SSH (si UP) avec fallback WoL (si SSH KO). Pour les reboots
    machine non liés à une action, voir `run_machine_power_job`.
    """
    job_id = job["id"]
    job_type = job["job_type"]
    try:
        action_id = int(job_type.rsplit(":", 1)[-1])
    except (IndexError, ValueError):
        update_init_job(job_id, status="failed", message=f"action_id invalide dans {job_type}", ended_at=now(), updated_at=now())
        return

    update_init_job(job_id, status="running", started_at=now(), updated_at=now())

    # Récupère mac + machine_id via JOIN (action → machine).
    with db_connect() as db:
        row = db.execute(
            "SELECT a.machine_id, m.mac FROM actions a "
            "JOIN machines m ON a.machine_id = m.id WHERE a.id = ?",
            (action_id,),
        ).fetchone()
    if not row:
        update_init_job(job_id, status="failed", message=f"action {action_id} introuvable", ended_at=now(), updated_at=now())
        return

    machine_id = int(row["machine_id"])
    mac = str(row["mac"])
    ip = _last_known_ip(machine_id)

    # Tentative SSH si IP connue.
    ssh_ok = False
    ssh_error: str | None = None
    if ip:
        ssh_ok, ssh_error = _ssh_reboot(ip)

    if ssh_ok:
        update_init_job(
            job_id,
            status="success",
            ended_at=now(),
            updated_at=now(),
            message=f"Reboot SSH déclenché vers {ip}",
        )
        _log_machine_event(
            machine_id, action_id, "action",
            f"Reboot SSH déclenché vers {ip} via worker — l’appareil va redémarrer",
        )
        return

    # Fallback WoL (broadcast subnet + global).
    wol_ok = _wol_send(mac)
    if wol_ok:
        suffix = f" (SSH KO: {ssh_error})" if ssh_error else " (IP inconnue)"
        update_init_job(
            job_id,
            status="success",
            ended_at=now(),
            updated_at=now(),
            message=f"WoL envoyé à {mac}" + suffix,
        )
        _log_machine_event(
            machine_id, action_id, "action",
            "Magic packet WoL envoyé via worker",
        )
    else:
        update_init_job(
            job_id,
            status="failed",
            ended_at=now(),
            updated_at=now(),
            message=f"SSH KO ({ssh_error}) et WoL échec",
        )
        _log_machine_event(
            machine_id, action_id, "warning",
            "Échec reboot SSH + WoL via worker",
        )


def _ssh_systemctl(ip: str, verb: str) -> tuple[bool, str | None]:
    """Variante de `_ssh_reboot` paramétrée — exécute `sudo systemctl <verb>`
    via SSH. Une déconnexion ne permet pas de confirmer le résultat de
    `reboot` ou `poweroff` sans accusé authentifié.
    """
    if not _IPV4_RE.match(ip):
        return False, f"ip invalide: {ip}"
    user = ansible_target_user()
    if user is None:
        return False, "nom du compte technique invalide"
    cmd = [
        "ssh",
        "-i", _ANSIBLE_SSH_KEY,
        "-o", "StrictHostKeyChecking=yes",
        "-o", "ConnectTimeout=3",
        "-o", "BatchMode=yes",
        "-o", "LogLevel=ERROR",
        f"{user}@{ip}",
        f"sudo systemctl {verb}",
    ]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=10)
    except subprocess.TimeoutExpired:
        return False, "ssh timeout"
    except Exception as e:
        return False, f"ssh exception: {e}"

    rc = proc.returncode
    stderr_raw = (proc.stdout or "") + "\n" + (proc.stderr or "")
    stderr_clean = re.sub(r"^debug\d:.*$", "", stderr_raw, flags=re.MULTILINE)
    stderr_clean = re.sub(r"\n+", "\n", stderr_clean).strip()
    stderr_clean = stderr_clean.replace(_ANSIBLE_SSH_KEY, "<key>")

    if rc == 0:
        return True, None
    if rc == 255 and _ssh_remote_disconnect(stderr_clean):
        return False, "session SSH interrompue : résultat non confirmé"
    reason = stderr_clean if stderr_clean else f"ssh rc={rc}"
    return False, reason


def run_machine_power_job(job: dict, verb: str) -> None:
    """Handler init_job 'machine:reboot:M' / 'machine:shutdown:M' — pilote
    l'alimentation de la machine M via SSH (worker tourne root → clé ansible
    lisible). Reboot : fallback WoL si SSH KO. Shutdown : pas de fallback
    (WoL allume, ne peut pas éteindre — déjà éteinte = succès implicite).
    """
    job_id = job["id"]
    job_type = job["job_type"]
    try:
        machine_id = int(job_type.rsplit(":", 1)[-1])
    except (IndexError, ValueError):
        update_init_job(job_id, status="failed", message=f"machine_id invalide dans {job_type}", ended_at=now(), updated_at=now())
        return

    update_init_job(job_id, status="running", started_at=now(), updated_at=now())

    with db_connect() as db:
        row = db.execute("SELECT mac FROM machines WHERE id = ?", (machine_id,)).fetchone()
    if not row:
        update_init_job(job_id, status="failed", message=f"Appareil {machine_id} introuvable", ended_at=now(), updated_at=now())
        return

    mac = str(row["mac"])
    ip = _last_known_ip(machine_id)

    ssh_ok = False
    ssh_error: str | None = None
    if ip:
        ssh_ok, ssh_error = _ssh_systemctl(ip, verb)

    if ssh_ok:
        action_fr = "Redémarrage" if verb == "reboot" else "Arrêt"
        update_init_job(job_id, status="success", ended_at=now(), updated_at=now(), message=f"{action_fr} SSH déclenché vers {ip}")
        _log_machine_event(machine_id, None, "action", f"{action_fr} SSH déclenché vers {ip} via worker")
        return

    # Reboot : fallback WoL (réveille machine éteinte). Shutdown : pas de fallback.
    if verb == "reboot":
        wol_ok = _wol_send(mac)
        if wol_ok:
            suffix = f" (SSH KO: {ssh_error})" if ssh_error else " (IP inconnue)"
            update_init_job(job_id, status="success", ended_at=now(), updated_at=now(), message=f"WoL envoyé à {mac}" + suffix)
            _log_machine_event(machine_id, None, "action", "Magic packet WoL envoyé via worker")
            return
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(), message=f"SSH KO ({ssh_error}) et WoL échec")
        _log_machine_event(machine_id, None, "warning", "Échec redémarrage SSH + WoL via worker")
    else:
        update_init_job(job_id, status="failed", ended_at=now(), updated_at=now(), message=f"SSH KO ({ssh_error or 'IP inconnue'})")
        _log_machine_event(machine_id, None, "warning", f"Échec arrêt SSH via worker ({ssh_error or 'IP inconnue'})")


def _postboot_directory(name: str, parent: int | None, gid: int) -> int:
    """Ouvre le dossier sans suivre de lien, en le créant au besoin."""
    created = False
    try:
        os.mkdir(name, 0o750, dir_fd=parent)
        created = True
    except FileExistsError:
        pass
    directory = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
    try:
        if created:
            if os.fstat(directory).st_uid != os.geteuid() or os.listdir(directory):
                raise ValueError("unexpected postboot directory")
            os.fchown(directory, -1, gid)
            os.fchmod(directory, 0o750)
        if os.fstat(directory).st_mode & 0o022:
            raise ValueError("unsafe postboot directory")
    except BaseException:
        os.close(directory)
        raise
    return directory


def _publish_postboot(action: str, files: dict[str, str]) -> None:
    # Toutes les opérations portent sur le dossier ouvert une seule fois.
    gid = grp.getgrnam("www-data").gr_gid if os.geteuid() == 0 else -1
    root = _postboot_directory(os.path.normpath(POSTBOOT_OUTPUT_DIR), None, gid)
    try:
        folder = _postboot_directory(action, root, gid)
    finally:
        os.close(root)
    try:
        for name, contents in files.items():
            staging = f".{name}.{os.urandom(16).hex()}"
            fd = os.open(staging, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=folder)
            try:
                with os.fdopen(fd, "w", encoding="utf-8") as output:
                    os.fchown(output.fileno(), -1, gid)
                    output.write(contents)
                    output.flush()
                    os.fchmod(output.fileno(), 0o640)
                os.rename(staging, name, src_dir_fd=folder, dst_dir_fd=folder)
            except BaseException:
                with suppress(FileNotFoundError):
                    os.unlink(staging, dir_fd=folder)
                raise
    finally:
        os.close(folder)


def render_postboot_for_action(action_id: int, token: str, mac: str, pxe_ip: str) -> str | None:
    """Rend postboot.sh + pxe-postboot.service pour une action donnée.

    SEC-01 : dépose les fichiers dans POSTBOOT_OUTPUT_DIR/{action_id}/
    (par défaut /var/lib/pxe-tools/postboot, HORS document root nginx).
    Servis par la route PHP /postboot/{id}/postboot.sh qui authentifie
    REMOTE_ADDR vs dernière IP DHCP loggée pour la MAC de l'action.

    Perms 0640 root:www-data : le service web doit pouvoir lire ; personne
    d'autre n'a besoin.

    Retourne le chemin du dossier rendu ou None en cas d'échec.
    """
    if not action_id or not token or not mac or not pxe_ip:
        logging.warning(
            "render_postboot_for_action skip: missing args "
            "(action_id=%s token=%s mac=%s pxe_ip=%s)",
            action_id, bool(token), bool(mac), bool(pxe_ip),
        )
        return None
    out_dir = os.path.join(POSTBOOT_OUTPUT_DIR, str(action_id))
    try:
        ctx = {"pxe_ip": pxe_ip, "token": token, "mac": mac}
        if os.environ.get("PXE_RUST_GUIDED") == "1":
            result = subprocess.run(
                ["/usr/lib/pxe-tools/pxe-tools-server", "--render-postboot", POSTBOOT_TEMPLATES_DIR],
                input=json.dumps(ctx), text=True, capture_output=True, timeout=15,
            )
            if result.returncode:
                # The rendered files and input both contain the action token.
                # Keep their contents out of worker logs on every path.
                raise RuntimeError("Rust rejected the postboot rendering request")
            rendered = json.loads(result.stdout)
            script, service = rendered["script"], rendered["service"]
        else:
            from jinja2 import Environment, FileSystemLoader, StrictUndefined
            env = Environment(
                loader=FileSystemLoader(POSTBOOT_TEMPLATES_DIR),
                undefined=StrictUndefined,
                keep_trailing_newline=True,
            )
            script = env.get_template("postboot.sh.j2").render(**ctx)
            service = env.get_template("pxe-postboot.service.j2").render(**ctx)
        _publish_postboot(str(action_id), {"postboot.sh": script, "pxe-postboot.service": service})

        logging.info("postboot rendered for action_id=%s → %s", action_id, out_dir)
        return out_dir
    except Exception as e:
        logging.error("render_postboot_for_action failed for action_id=%s: %s", action_id, e)
        return None


_WINDOWS_HOST_KEY = re.compile(r"ssh-ed25519 [A-Za-z0-9+/]{68}")


def windows_host_key(action_id: int) -> tuple[str, str] | None:
    """Host key and address Windows reported over pinned HTTPS once SSH was open."""
    with db_connect() as db:
        row = db.execute(
            "SELECT message FROM machine_events WHERE action_id = ? AND checkpoint = ? ORDER BY id LIMIT 1",
            (action_id, _OS_FIRST_BOOT_CP),
        ).fetchone()
    prefix = f"checkpoint:{_OS_FIRST_BOOT_CP} "
    if not row or not str(row[0]).startswith(prefix):
        return None
    try:
        payload = json.loads(str(row[0])[len(prefix):])
        key, address = payload["ssh_host_key"], payload["_observed_remote_ip"]
        address = str(ipaddress.ip_address(address)) if isinstance(address, str) else None
    except (ValueError, KeyError, TypeError):
        return None
    if not (address and isinstance(key, str) and _WINDOWS_HOST_KEY.fullmatch(key)):
        return None
    return key, address


def trust_windows_host_key(hostname: str, address: str, host_key: str, options: dict) -> None:
    """Replace what the Ansible account knew of this machine with the key Windows reported."""
    known_hosts = os.path.join(ansible_home(), ".ssh", "known_hosts")
    # As the Ansible account: root must not write through paths that account controls.
    subprocess.run(
        ["/bin/sh", "-euc",
         'umask 077; mkdir -p "${1%/*}"; touch "$1"; '
         'for name in "$2" "$3"; do ssh-keygen -q -R "$name" -f "$1" >/dev/null 2>&1; done; '
         'rm -f "$1.old"; printf "%s,%s %s\\n" "$2" "$3" "$4" >> "$1"',
         "known-hosts", known_hosts, hostname.lower(), address, host_key],
        cwd="/", env={"PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "HOME": ansible_home()},
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        check=True, timeout=15, **options,
    )


# Runs the playbook as a child subreaper: whatever it starts stays below this process, in
# any session, even once its parent is gone. Told to stop, it outlives all of it.
PLAYBOOK_SUPERVISOR = """
import ctypes, os, signal, subprocess, sys
if sys.platform == "linux" and ctypes.CDLL(None).prctl(36, 1, 0, 0, 0):  # PR_SET_CHILD_SUBREAPER
    sys.exit("PR_SET_CHILD_SUBREAPER refused")
stopping = []
signal.signal(signal.SIGTERM, lambda *_: stopping.append(True))
code = subprocess.call(sys.argv[1:], close_fds=False)
while stopping:
    try:
        os.wait()
    except ChildProcessError:
        break
sys.exit(code if code >= 0 else 128 - code)
"""


def process_stat(pid: int) -> tuple[int, bytes, bytes] | None:
    """Parent, state and start time of `pid`, or None once it is gone."""
    try:
        with open(f"/proc/{pid}/stat", "rb") as stat_file:
            fields = stat_file.read().rpartition(b")")[2].split()
    except OSError:
        return None
    return int(fields[1]), fields[0], fields[19]


def playbook_descendants(root: int) -> dict[int, bytes]:
    """Living processes below `root`, each with its start time; none without /proc."""
    children: dict[int, list] = {}
    for name in os.listdir("/proc") if os.path.isdir("/proc") else ():
        if name.isdigit() and (entry := process_stat(int(name))):
            children.setdefault(entry[0], []).append((int(name), *entry[1:]))
    found, parents = {}, [root]
    while parents:
        for pid, state, started in children.pop(parents.pop(), ()):
            parents.append(pid)
            if state != b"Z":
                found[pid] = started
    return found


def signal_descendants(root: int, number: int) -> bool:
    """Signal every process below `root`, whatever its session; False when none is left."""
    found = playbook_descendants(root)
    for pid, started in found.items():
        try:
            handle = os.pidfd_open(pid)
            try:
                # The handle pins one process: a number reused since the walk is left alone.
                if (entry := process_stat(pid)) and entry[2] == started:
                    signal.pidfd_send_signal(handle, number)
            finally:
                os.close(handle)
        except (ProcessLookupError, PermissionError):
            pass
    return bool(found)


def run_limited_playbook(cmd: list[str], on_line: Callable[[str], None], **popen_options) -> int | None:
    """Exit code of ansible-playbook, or None when it was stopped at PLAYBOOK_TIMEOUT_S.

    The output is polled, not read line by line: neither a silent playbook nor a process
    that outlives it with the output open can postpone the limit."""
    process = subprocess.Popen([sys.executable, "-I", "-c", PLAYBOOK_SUPERVISOR, *cmd],
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               start_new_session=True, **popen_options)
    pending = b""

    def signal_group(number: int) -> None:
        try:
            os.killpg(process.pid, number)
        except (ProcessLookupError, PermissionError):  # macOS refuses a group of ended processes.
            pass

    def follow(selector: selectors.BaseSelector, seconds: float) -> bool:
        """Copy the output until the process ends; False when `seconds` ran out first."""
        nonlocal pending
        deadline = time.monotonic() + seconds
        while (remaining := deadline - time.monotonic()) > 0:
            # Asked before the output is: what an ended process wrote is then already readable.
            ended = process.poll() is not None
            if not selector.select(0 if ended else min(remaining, 1)):
                if ended:
                    return True
                continue
            chunk = os.read(process.stdout.fileno(), 65536)
            if not chunk:
                try:
                    process.wait(timeout=max(0, deadline - time.monotonic()))
                except subprocess.TimeoutExpired:
                    return False
                return True
            *lines, pending = (pending + chunk).split(b"\n")
            for line in lines:
                on_line(line.decode("utf-8", "replace") + "\n")
        return False

    finished = False
    try:
        with selectors.DefaultSelector() as selector:
            selector.register(process.stdout, selectors.EVENT_READ)
            finished = follow(selector, PLAYBOOK_TIMEOUT_S)
            if not finished:
                signal_group(signal.SIGTERM)
                signal_descendants(process.pid, signal.SIGTERM)
                follow(selector, PLAYBOOK_STOP_GRACE_S)
    finally:
        if not finished:
            if process.poll() is None:
                # Frozen, the supervisor cannot exit and let what is left escape its tree.
                os.kill(process.pid, signal.SIGSTOP)
                deadline = time.monotonic() + PLAYBOOK_STOP_GRACE_S
                while signal_descendants(process.pid, signal.SIGKILL) and time.monotonic() < deadline:
                    time.sleep(0.05)
            signal_group(signal.SIGKILL)
        process.stdout.close()
        process.wait()
    if pending:
        on_line(pending.decode("utf-8", "replace"))
    return process.returncode if finished else None


def run_playbook(job: dict) -> None:
    install_id = job["install_id"]
    role = (job.get("ansible_role") or "").strip()
    hostname = (job.get("hostname") or "").strip()
    action_id = job.get("action_id")
    action_token = job.get("action_token")
    mac = job.get("mac")

    config = _json_dict(job.get("install_config_json"))
    windows = config.get("target_os") == "windows"
    linux = isinstance(config.get("linux_deployment"), dict)
    if role == "proxmox_ve" or config.get("variant") == "proxmox-ve":
        append_install_log(install_id, "[worker] Cette configuration n'est pas disponible dans cette édition.\n")
        update_install(install_id, ansible_status="failed")
        update_machine_status(job["machine_id"], "failed")
        return

    ansible_enabled = is_ansible_enabled()
    if not ansible_enabled or not role:
        # ansible_status='no_role' (au lieu de 'success' trompeur) pour
        # distinguer dans l'UI une install sans configuration vs une install
        # configurée avec succès. L'OS est installé, mais la machine n'est pas
        # provisionnée. Le log est écrit avant la transition terminale.
        reason = "Ansible désactivé" if not ansible_enabled else "Aucun rôle Ansible défini"
        append_install_log(install_id, f"[worker] {reason} — configuration ignorée. Système installé. Configuration Ansible non appliquée.\n")
        update_machine_status(job["machine_id"], "installed")
        update_install(install_id, ansible_status="no_role")
        return

    if not hostname:
        update_install(install_id, ansible_status="failed")
        update_machine_status(job["machine_id"], "failed")
        append_install_log(install_id, "[worker] Hostname manquant, abort.\n")
        return

    if names_other_hosts(hostname):
        update_install(install_id, ansible_status="failed")
        update_machine_status(job["machine_id"], "failed")
        append_install_log(install_id, f"[worker] {TARGET_REFUSED.format(hostname)}\n")
        return

    from ansible_approved_sources import (UnapprovedVariables, approved_environment, approved_workspace,
                                          executed_variables, explicit_inventory, materialize)
    try:
        with db_connect() as db:
            approved = approved_workspace(db, job, config, role)
    except UnapprovedVariables:
        append_install_log(install_id, "[worker] Variables Ansible non approuvées : approuvez-les "
                                       "dans les réglages Ansible, puis relancez Ansible.\n")
        update_install(install_id, ansible_status="failed")
        return
    except (OSError, ValueError, RecursionError, sqlite3.Error):
        append_install_log(install_id, "[worker] Reçu des sources Ansible refusé ou indisponible.\n")
        update_install(install_id, ansible_status="failed")
        return

    if approved is not None and not explicit_inventory(WORKDIR):
        append_install_log(install_id, "[worker] Un inventaire Ansible explicite, hors du dépôt, est requis pour les sources approuvées.\n")
        update_install(install_id, ansible_status="failed")
        return

    try:
        ansible_executable, ansible_uid, ansible_gid, ansible_options = resolve_ansible_runtime()
    except RuntimeError as error:
        append_install_log(install_id, f"[worker] {error}.\n")
        update_install(install_id, ansible_status='failed')
        update_machine_status(job['machine_id'], 'failed')
        return

    update_install(install_id, ansible_status="running", started_at=now())

    if approved is None:
        # Le rôle peut avoir été ajouté au dépôt depuis la dernière installation.
        # On synchronise avant de vérifier la présence du playbook.
        if not ensure_ansible_repository_current(lambda msg: append_install_log(install_id, msg)):
            append_install_log(install_id, "[worker] Actualisation du dépôt Ansible impossible.\n")
            update_install(install_id, ansible_status="failed")
            update_machine_status(job["machine_id"], "failed")
            return

        try:
            playbook = _repository_playbook(role)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            append_install_log(install_id, f"[worker] Profil de provisionnement refusé : {error}\n")
            update_install(install_id, ansible_status="failed")
            update_machine_status(job["machine_id"], "failed")
            return
        full_path = os.path.join(WORKDIR, playbook)
        if not os.path.isfile(full_path):
            msg = f"[worker] Playbook non trouvé : {full_path}\n"
            append_install_log(install_id, msg)
            update_install(install_id, ansible_status="failed")
            update_machine_status(job["machine_id"], "failed")
            return

    else:
        playbook = approved[0]

    if windows:
        # The console dispatches this job only once Windows has reported SSH open.
        reported = windows_host_key(int(action_id)) if action_id else None
        if reported is None:
            append_install_log(install_id, "[worker] Clé d’hôte SSH de Windows absente : playbook non lancé.\n")
            update_install(install_id, ansible_status="failed")
            update_machine_status(job["machine_id"], "failed")
            return
        host_key, address = reported
        try:
            trust_windows_host_key(hostname, address, host_key, ansible_options)
        except (OSError, subprocess.SubprocessError):
            append_install_log(install_id, "[worker] Clé d’hôte SSH de Windows non enregistrée pour le compte Ansible.\n")
            update_install(install_id, ansible_status="failed")
            update_machine_status(job["machine_id"], "failed")
            return
        append_install_log(install_id, f"[worker] Clé d’hôte SSH reçue de Windows enregistrée pour {hostname} ({address}).\n")
        # An extra var would also reach localhost tasks; only the inventory scopes it to this host.
        append_install_log(install_id, "[worker] PowerShell est le shell SSH de Windows : l’inventaire doit déclarer "
                                       f"ansible_shell_type: powershell pour {hostname}.\n")
    elif not linux and action_id and action_token and mac:
        append_install_log(
            install_id,
            f"[worker] Attente signal os_first_boot (postboot.sh) — timeout {_OS_FIRST_BOOT_TIMEOUT_S}s...\n",
        )
        if wait_for_os_first_boot(int(action_id), timeout_s=_OS_FIRST_BOOT_TIMEOUT_S):
            append_install_log(
                install_id,
                "[worker] Signal os_first_boot reçu — OS bootée et postboot.sh a contacté l'orchestrateur, lancement ansible-playbook.\n",
            )
        else:
            # Fallback : postboot.sh peut être cassé/désactivé/network ko.
            # On tente ansible quand même — il aura son propre verdict SSH.
            logging.warning(
                "[worker] Signal os_first_boot non reçu après %ds (action_id=%s) "
                "— fallback os_first_boot_assumed, lancement ansible direct.",
                _OS_FIRST_BOOT_TIMEOUT_S, action_id,
            )
            append_install_log(
                install_id,
                f"[worker] ⚠ Signal os_first_boot non reçu après {_OS_FIRST_BOOT_TIMEOUT_S}s "
                "(postboot.sh cassé/désactivé, network ko ou DNS interne KO). "
                "Checkpoint synthétique os_first_boot_assumed posé — lancement ansible (verdict SSH côté ansible).\n",
            )
            send_checkpoint(str(action_token), str(mac), _OS_FIRST_BOOT_ASSUMED_CP)
    elif not linux:
        # Action sans token : Ansible valide la disponibilité via SSH.
        append_install_log(
            install_id,
            "[worker] Skip attente checkpoints post-install (action legacy sans token) — ansible direct.\n",
        )

    target_user = ((config["linux_deployment"].get("ansible") or {}).get("user")
                   if linux else ansible_target_user())
    if target_user is None:
        append_install_log(install_id, "[worker] Nom du compte technique invalide dans les paramètres Ansible.\n")
        update_install(install_id, ansible_status="failed")
        update_machine_status(job["machine_id"], "failed")
        return
    extra_vars = job.get("ansible_extra_vars")
    if approved is not None:
        extra_vars = executed_variables(extra_vars)
    # La préparation des variables fait partie de la configuration. Émettre
    # ce jalon avant les contrôles Proxmox permet de rattacher leur erreur à
    # une tentative démarrée, sans cocher une étape jamais lancée.
    if action_id and action_token and mac:
        send_install_checkpoint(job, "ansible_started")
    else:
        logging.warning(
            "Skip checkpoint ansible_started (legacy install_id=%s, action_id=%s)",
            install_id, action_id,
        )

    # Rendu postboot.sh + service pour cette action (idempotent).
    # POURQUOI ici aussi : le rendu primaire est fait par Worker_CTRL à la
    # création de l'action (preseed/late_command wget /postboot/{action_id}/).
    # On re-render en best-effort pour couvrir le cas où l'install a été créée
    # avant le déploiement de Worker_CTRL ou si le rendu initial a échoué.
    if action_id and action_token and mac and not (windows or linux):
        pxe_ip_setting = db_setting("pxe_ip", "")
        if pxe_ip_setting:
            render_postboot_for_action(int(action_id), str(action_token), str(mac), pxe_ip_setting)

    # Asked again in every case: approval may have been required since the run started,
    # during the wait for the first boot.
    try:
        with db_connect() as db:
            current = approved_workspace(db, job, config, role, install_status="running")
        if current != approved:
            raise ValueError("Approved source changed")
    except (OSError, ValueError, RecursionError, sqlite3.Error):
        append_install_log(install_id, "[worker] Reçu des sources Ansible refusé avant lancement.\n")
        # The phase was announced as started: close it, before the action turns terminal.
        send_install_checkpoint(job, "ansible_finished", {"returncode": -1, "error": "approval"}, level="error")
        update_install(install_id, ansible_status="failed")
        return

    try:
        workspace = (materialize(approved, ansible_uid, ansible_gid) if approved is not None
                     else nullcontext((WORKDIR, playbook)))
        session = machine_session(job["machine_id"], action_id, hostname=hostname, installing=True) if linux else nullcontext()
        with workspace as (execution_dir, selected_playbook), session as opened, \
                ansible_vault_password_fd(ansible_uid, ansible_gid) as (vault_path, vault_fd), \
                target_receipt() as receipt:
            execution_env = ansible_subprocess_env(vault_path)
            if approved is not None:
                execution_env = approved_environment(execution_env, execution_dir)
            if opened:
                opened.prepare_ansible(ansible_gid)
                execution_env["ANSIBLE_INVENTORY"] = ",".join([
                    *configured_inventories(ansible_executable, execution_dir, execution_env, ansible_options),
                    opened.inventory])
                if (extra_vars or "").strip():
                    extra_vars = "@" + opened.variables_file(extra_vars, ansible_gid)
            hostvars = require_single_target(
                hostname, ansible_executable, execution_dir, execution_env, ansible_options, vault_fd,
                os.path.dirname(os.path.join(execution_dir, selected_playbook)) if opened else None)
            if opened and (diverted := opened.diverted(hostvars)):
                raise TargetRefused(f"L’inventaire redéfinit {', '.join(diverted)} pour {hostname}.")
            cmd, display_cmd = playbook_command(ansible_executable, selected_playbook, hostname,
                                                target_user, extra_vars, remote=bool(opened))
            if opened:
                cmd += ["-e", json.dumps({**opened.connection, **opened.ansible_ssh})]
            append_install_log(install_id, f"[worker] $ {' '.join(display_cmd)}\n[worker] cwd={execution_dir}\n\n")
            with opened.transport(ansible_gid) if opened else nullcontext():
                rc = run_limited_playbook(
                    cmd,
                    lambda line: append_install_log(install_id, line),
                    cwd=execution_dir,
                    env=target_receipt_env(execution_env, hostname, receipt,
                                           ansible_executable, execution_dir, ansible_options),
                    pass_fds=(vault_fd, receipt),
                    **ansible_options,
                )
            untouched = target_untouched(hostname, receipt) if rc == 0 else None
    except VaultLocked:
        append_install_log(install_id, "[worker] Mot de passe Vault absent : exécution reportée.\n")
        return
    except Exception as e:
        append_install_log(install_id, f"[worker] Échec lancement : {e}\n")
        # Émettre AVANT update_install (qui déclenche trigger_recompute_action →
        # action.status='failed' → rejet action_terminal côté InternalApiController:128).
        # Cf. Decision_ANSRETRY01 Option A : self-block déterministe sinon, badge phase
        # Post-installation reste pending gris au lieu de failed rouge.
        send_install_checkpoint(job, "ansible_finished", {"returncode": -1, "error": str(e)}, level="error")
        update_install(install_id, ansible_status="failed")
        update_machine_status(job["machine_id"], "failed")
        return
    succeeded = rc == 0 and untouched is None
    final = "success" if succeeded else "failed"
    machine_final = "provisioned" if succeeded else "failed"
    problem = PLAYBOOK_TIMED_OUT.format(hostname=hostname) if rc is None else untouched
    if rc is None:
        append_install_log(install_id, f"\n[worker] Échec : {problem}\n")
        _log_machine_event(job["machine_id"], action_id, "warning",
                           f"Configuration Ansible en échec : {problem}")
    else:
        append_install_log(install_id, f"\n[worker] ansible-playbook exit code = {rc}\n")
    if untouched:
        append_install_log(install_id, f"[worker] Échec : ansible-playbook s’est terminé sans erreur, mais {untouched}.\n")

    # Checkpoint ansible_finished émis AVANT update_install (qui déclenche
    # trigger_recompute_action → action.status='failed' sur rc!=0 → rejet
    # action_terminal côté InternalApiController:128). Cf. Decision_ANSRETRY01
    # Option A : self-block déterministe sinon, badge phase Post-installation
    # reste pending gris au lieu de failed rouge. Payload returncode distingue
    # succès/échec, level=error en cas d'échec.
    finished = {"returncode": -1 if rc is None else rc}
    if problem:
        finished["error"] = problem
    send_install_checkpoint(job, "ansible_finished", finished, level=None if succeeded else "error")

    update_install(install_id, ansible_status=final)
    update_machine_status(job["machine_id"], machine_final)


# ============================================================================
# Ansible workspace bootstrap (git clone + vault password)
# ============================================================================

def db_setting(key: str, default: str = "") -> str:
    """Helper minimaliste pour lire un setting (worker-side, sans import circulaire)."""
    try:
        with db_connect() as db:
            row = db.execute("SELECT value FROM settings WHERE key=?", (key,)).fetchone()
            return row["value"] if row and row["value"] else default
    except Exception:
        return default


def db_set_setting(key: str, value: str) -> None:
    """Écrit un setting côté worker (upsert). Pour remonter des données structurées
    à l'UI (JSON) — même table que Setting::set côté PHP."""
    try:
        with db_connect() as db:
            db.execute(
                "INSERT INTO settings (key, value) VALUES (?, ?) "
                "ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
                (key, str(value)),
            )
    except Exception as e:
        print(f"[worker] db_set_setting({key}) échec : {e}", flush=True)


def start_auto_catalog_refresh(job_id: int) -> bool:
    """Passe le job auto à running seulement si aucune action PXE ne peut démarrer."""
    with db_connect() as db:
        job = db.execute(
            "UPDATE init_jobs SET status='running', started_at=?, updated_at=?, progress_percent=10 "
            "WHERE id=? AND status='pending' "
            "AND NOT EXISTS (SELECT 1 FROM machines WHERE status IN ('installing', 'wiping', 'testing')) "
            "AND NOT EXISTS (SELECT 1 FROM actions WHERE status IN ('pending', 'running'))",
            (now(), now(), job_id),
        )
        return job.rowcount == 1


def enqueue_auto_catalog_refresh() -> None:
    """Enfile un refresh périodique uniquement quand aucune machine ne boote."""
    if os.environ.get("PXE_RUST_GUIDED") == "1":
        schedule_rust_worker_jobs("catalog")
        return
    now_epoch = int(time.time())
    try:
        with db_connect() as db:
            values = {
                row["key"]: row["value"]
                for row in db.execute(
                    "SELECT key, value FROM settings WHERE key IN (?, ?, ?)",
                    (
                        "catalog_auto_refresh_enabled",
                        "catalog_auto_refresh_interval_hours",
                        "catalog_auto_refresh_last_at",
                    ),
                )
            }
            try:
                interval_hours = int(values.get("catalog_auto_refresh_interval_hours", "168"))
            except (TypeError, ValueError):
                interval_hours = 168
            if interval_hours not in (24, 168, 720):
                interval_hours = 168
            try:
                last_at = int(values.get("catalog_auto_refresh_last_at", "0"))
            except (TypeError, ValueError):
                last_at = 0

            refresh_running = db.execute(
                "SELECT 1 FROM init_jobs WHERE job_type IN (?, ?, ?) "
                "AND status IN ('pending', 'running') LIMIT 1",
                (*MANUAL_REFRESH_JOB_TYPES, AUTO_REFRESH_JOB_TYPE),
            ).fetchone() is not None
            machine_active = db.execute(
                "SELECT 1 FROM machines WHERE status IN ('installing', 'wiping', 'testing') LIMIT 1"
            ).fetchone() is not None
            action_pending = db.execute(
                "SELECT 1 FROM actions WHERE status IN ('pending', 'running') LIMIT 1"
            ).fetchone() is not None
            if not should_enqueue_auto_catalog_refresh(
                enabled=values.get("catalog_auto_refresh_enabled", "off") == "on",
                interval_hours=interval_hours,
                last_at=last_at,
                now=now_epoch,
                refresh_running=refresh_running,
                machine_active=machine_active,
                pxe_action_pending=action_pending,
            ):
                return

            job = db.execute(
                "INSERT INTO init_jobs (job_type, status, message) "
                "SELECT ?, 'pending', ? WHERE NOT EXISTS ("
                "SELECT 1 FROM init_jobs WHERE job_type IN (?, ?, ?) "
                "AND status IN ('pending', 'running'))",
                (
                    AUTO_REFRESH_JOB_TYPE,
                    "Actualisation automatique du catalogue",
                    *MANUAL_REFRESH_JOB_TYPES,
                    AUTO_REFRESH_JOB_TYPE,
                ),
            )
            if job.rowcount:
                print("[worker] auto refresh catalogue enqueued", flush=True)
    except Exception as e:
        print(f"[worker] auto refresh catalogue failed: {e}", file=sys.stderr, flush=True)


def schedule_rust_worker_jobs(family: str) -> None:
    try:
        subprocess.run(
            ["/usr/lib/pxe-tools/pxe-tools-server", "--schedule-worker-jobs",
             DB_PATH, family, os.path.abspath(WORKDIR)],
            check=True, timeout=15,
        )
    except (OSError, subprocess.SubprocessError) as error:
        logging.error("Rust worker could not schedule %s: %s", family, error)


def bootstrap_ansible_workspace() -> None:
    """
    Au démarrage du worker :
      1. Si WORKDIR ne contient pas .git, clone le repo (setting ansible_repo_url)
         avec la configuration SSH explicite et les clés d’hôte vérifiées.

    Idempotent et fail-soft : log les erreurs sans crash le worker.
    """
    sync_presets = preset_git_enabled()
    if not (sync_presets or is_ansible_enabled()):
        return
    deploy_key = os.environ.get("PXE_GIT_SSH_KEY", "").strip()

    # 1. Clone initial si nécessaire
    if not os.path.isdir(os.path.join(WORKDIR, ".git")):
        repo_url = db_setting("ansible_repo_url", "")
        if not repo_url:
            print(f"[worker] ansible_repo_url absent et {WORKDIR} pas de .git → skip clone initial", flush=True)
        elif deploy_key and not os.path.isfile(deploy_key):
            print("[worker] Clé Git configurée absente : clonage initial refusé.", flush=True)
        else:
            print(f"[worker] Clonage du dépôt Ansible → {WORKDIR}", flush=True)
            profile_path = db_setting("ansible_repo_profile", "").strip()
            try:
                _workspace("clone", url=repo_url, branch=db_setting("ansible_repo_branch", "").strip()
                           or ("main" if profile_path else ""), profile_path=profile_path)
                print("[worker] git clone OK", flush=True)
            except ValueError as error:
                print(f"[worker] git clone failed ({error})", flush=True)

    if not sync_presets:
        return

    # 2. Un amorçage commence sur une base vide ou reprend après un échec.
    # Le handler refait la vérification avant le premier import.
    if not os.path.isdir(os.path.join(WORKDIR, ".git")):
        return
    try:
        with db_connect() as db:
            queued = db.execute("""
                INSERT INTO init_jobs (job_type, status, message)
                SELECT 'preset:pull_github:autoseed', 'pending', ?
                WHERE EXISTS(SELECT 1 FROM settings WHERE key='ansible_repo_url' AND value <> '')
                  AND NOT EXISTS(SELECT 1 FROM settings WHERE key='presets_seeded' AND value='1')
                  AND (NOT EXISTS(SELECT 1 FROM presets)
                       OR EXISTS(SELECT 1 FROM settings WHERE key='presets_seeded' AND value='pending'))
                  AND NOT EXISTS(SELECT 1 FROM init_jobs WHERE job_type LIKE 'preset:pull_github%'
                                 AND status IN ('pending', 'running'))
            """, ("Seed initial des modèles depuis GitHub (disaster-recovery)",))
            if queued.rowcount:
                print("[worker] autoseed enqueued (preset:pull_github:autoseed)", flush=True)
    except Exception as e:
        print(f"[worker] autoseed enqueue failed: {e}", flush=True)


# ============================================================================
# Boucle principale
# ============================================================================

def configured_worker_database() -> tuple[str, str]:
    """Match PHP's database source; never consume a leftover SQLite by accident."""
    return select_database(DB_CONFIG_PATH, DB_FALLBACK_PATH, DB_LEGACY_PATH)


def schema_ready() -> bool:
    """True si la DB existe, est non-vide ET le schéma est appliqué (table
    init_jobs présente). Connexion en lecture seule, et seulement une fois le
    fichier non-vide : une connexion en écriture créerait sinon un fichier/-wal
    en root, bloquant l'apply schema par www-data.

    Sans ce check sur le schéma, le worker sortait de l'attente dès que le
    fichier DB existait (créé par /init/db) mais AVANT que les tables soient
    posées → l'enqueue one-shot du bootstrap tombait sur `no such table:
    init_jobs` et n'était jamais rejoué (TFTP/MOK jamais initialisés)."""
    if not (os.path.exists(DB_PATH) and os.path.getsize(DB_PATH) > 0):
        return False
    try:
        conn = sqlite3.connect(f"file:{urllib.parse.quote(DB_PATH, safe='/')}?mode=ro", uri=True, timeout=5)
        try:
            row = conn.execute(
                "SELECT 1 FROM sqlite_master "
                "WHERE type='table' AND name='init_jobs'"
            ).fetchone()
            return row is not None
        finally:
            conn.close()
    except Exception:
        return False


def main() -> None:
    global DB_PATH
    print(f"[worker] start — SQLite par défaut={DB_PATH}, WORKDIR={WORKDIR}, poll={POLL_INTERVAL}s", flush=True)
    purge_unlock_dir()
    # Les anciens fichiers Vault sont conservés ; leur traitement demande une
    # action distincte de l'administrateur.

    # Le worker tourne en root et sqlite3.connect() CRÉE le fichier vide si
    # absent. Sur un fresh install (pas encore passé par /init/db), créer la DB
    # en root bloquerait ensuite l'apply schema par www-data via PDO (readonly).
    # On attend donc que le wizard ait créé la DB ET appliqué le schéma (table
    # init_jobs présente) — sinon l'enqueue bootstrap échoue à vide sans rejeu.
    waited = 0
    last_reason = None
    while True:
        try:
            candidate, database_source = configured_worker_database()
            DB_PATH = candidate
            # Native setup can preserve a deliberately unconfigured empty
            # database. Even a read-only SQLite connection may create WAL/SHM
            # files, so wait for an explicit configuration before opening it.
            configured = database_source != 'default' or os.environ.get('PXE_SERVICE_MANAGER') != 'systemd'
            if configured and schema_ready():
                active_database = (candidate, database_source)
                break
            reason = 'En attente de la base SQLite et de son schéma (assistant initial).'
        except RuntimeError as error:
            reason = str(error)
        if reason != last_reason or (waited >= 60 and waited % 60 == 0):
            print(f"[worker] {reason}", flush=True)
            last_reason = reason
        time.sleep(POLL_INTERVAL)
        waited += POLL_INTERVAL

    if os.environ.get("PXE_RUST_GUIDED") == "1":
        try:
            recovered = subprocess.run(
                ["/usr/lib/pxe-tools/pxe-tools-server", "--recover-interrupted-jobs", DB_PATH],
                text=True, capture_output=True, check=True, timeout=15,
            )
            counts = json.loads(recovered.stdout)
            if any(counts.values()):
                print(f"[worker] restored interrupted jobs: {counts}", flush=True)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            print(f"[worker] interrupted job recovery failed: {error}", file=sys.stderr, flush=True)
    else:
        # Reaper en premier : un précédent crash/restart laisse des rows status='running'
        # (init_jobs) ou 'downloading' (os_images). Sans reset elles bloquent la file
        # de façon invisible (fetch ne les voit pas).
        try:
            reaped = reap_running_zombies()
            if reaped > 0:
                print(f"[worker] reaped {reaped} init_jobs zombie(s) status=running → failed", flush=True)
        except Exception as e:
            print(f"[worker] reaper init_jobs failed: {e}", file=sys.stderr, flush=True)

        try:
            reaped_img = reap_image_zombies()
            if reaped_img > 0:
                print(f"[worker] reaped {reaped_img} os_images zombie(s) status=downloading → pending", flush=True)
        except Exception as e:
            print(f"[worker] reaper os_images failed: {e}", file=sys.stderr, flush=True)

    try:
        bootstrap_ansible_workspace()
    except Exception as e:
        print(f"[worker] bootstrap_ansible_workspace failed: {e}", file=sys.stderr, flush=True)

    # Enqueue les jobs bootstrap si nécessaire (au premier démarrage du container)
    try:
        if needs_bootstrap():
            print("[worker] volumes incomplets → enqueue jobs bootstrap", flush=True)
            enqueue_initial_bootstrap()
        else:
            print("[worker] artefacts PXE déjà présents, skip enqueue bootstrap", flush=True)
    except Exception as e:
        print(f"[worker] error enqueue bootstrap: {e}", file=sys.stderr, flush=True)

    last_ansible_runtime_check = -60
    last_auto_refresh_check = 0
    last_preset_sync_check = 0
    database_wait_reason = None
    database_wait_logged = 0.0
    while True:
        try:
            try:
                current_database = configured_worker_database()
                if current_database != active_database:
                    raise RuntimeError('Configuration de base modifiée ; redémarrez le worker après vérification.')
            except RuntimeError as error:
                reason = str(error)
                if reason != database_wait_reason or time.monotonic() - database_wait_logged >= 60:
                    print(f"[worker] {reason}", file=sys.stderr, flush=True)
                    database_wait_reason = reason
                    database_wait_logged = time.monotonic()
                time.sleep(POLL_INTERVAL)
                continue
            database_wait_reason = None
            if os.environ.get("PXE_RUST_GUIDED") == "1":
                process_wizard_git_probe()
            if time.monotonic() - last_ansible_runtime_check >= 60:
                last_ansible_runtime_check = time.monotonic()
                publish_ansible_runtime_status()
            if time.monotonic() - last_preset_sync_check >= 300:
                last_preset_sync_check = time.monotonic()
                enqueue_auto_preset_pull()
            if time.monotonic() - last_auto_refresh_check >= 60:
                last_auto_refresh_check = time.monotonic()
                enqueue_auto_catalog_refresh()

            # Priorité absolue aux init jobs (bootstrap)
            init_job = fetch_pending_init_job(vault_locked=not unlock_pending())
            if init_job:
                print(f"[worker] picked init {init_job['id']} ({init_job['job_type']})", flush=True)
                try:
                    run_bootstrap_job(init_job)
                except Exception as e:
                    # Marque le job en failed si run_bootstrap_job a explosé,
                    # sinon il restera 'running' éternellement (zombie).
                    print(f"[worker] bootstrap job {init_job['id']} crashed: {e}", file=sys.stderr, flush=True)
                    try:
                        update_init_job(
                            init_job["id"],
                            status="failed",
                            ended_at=now(),
                            updated_at=now(),
                        )
                        append_init_log(init_job["id"], f"\n[worker] CRASH: {e}\n")
                    except Exception as ee:
                        print(f"[worker] failed to mark job failed: {ee}", file=sys.stderr, flush=True)
                continue

            # Puis les image_downloads (table os_images — gérés depuis /settings/images)
            img = fetch_pending_image_download()
            if img:
                label = f"{img['distro']}/{img['version']}/{img['arch']}"
                print(f"[worker] picked image download id={img['id']} ({label})", flush=True)
                try:
                    run_image_download(img)
                except Exception as e:
                    print(f"[worker] image download id={img['id']} crashed: {e}", file=sys.stderr, flush=True)
                    try:
                        update_os_image(img["id"], status="failed", error_msg=f"CRASH: {e}", updated_at=now())
                    except Exception as ee:
                        print(f"[worker] failed to mark image failed: {ee}", file=sys.stderr, flush=True)
                continue

            # Sinon traiter les ansible jobs
            ans_job = fetch_pending_ansible()
            if ans_job and ansible_needs_vault(ans_job) and not unlock_pending():
                time.sleep(POLL_INTERVAL)
                continue
            if ans_job:
                print(f"[worker] picked install {ans_job['install_id']} ({ans_job['hostname']})", flush=True)
                run_playbook(ans_job)
                continue

            time.sleep(POLL_INTERVAL)
        except KeyboardInterrupt:
            print("[worker] stop", flush=True)
            sys.exit(0)
        except Exception as e:
            print(f"[worker] error: {e}", file=sys.stderr, flush=True)
            time.sleep(POLL_INTERVAL)


def rust_worker_step(step: str, config: str, database: str = "", identifier: str = "") -> None:
    """Execute one operation delegated by the Rust worker."""
    global DB_PATH
    if os.environ.get("PXE_RUST_GUIDED") != "1":
        raise RuntimeError("Sous-commande réservée au worker Rust")
    if step == "clean-vault" and not database and not identifier:
        purge_unlock_dir()
        return
    selected, source = select_database(config, DB_FALLBACK_PATH, DB_LEGACY_PATH)
    if source != "config" or selected != database:
        raise RuntimeError("Configuration SQLite modifiée ; tâche suspendue")
    DB_PATH = selected
    if step == "startup" and not identifier:
        remote_hosts.purge_sessions()
        bootstrap_ansible_workspace()
    elif step == "onboarding-git" and not identifier:
        process_wizard_git_probe()
    elif step == "runtime" and not identifier:
        publish_ansible_runtime_status()
    elif step == "job":
        with db_connect() as db:
            job = db.execute("SELECT * FROM init_jobs WHERE id=? AND status='pending'", (int(identifier),)).fetchone()
        if job is not None:
            run_bootstrap_job(dict(job))
    elif step == "playbook":
        job = fetch_pending_ansible(int(identifier))
        if job is not None and unlock_pending():
            run_playbook(job)
    elif step == "application":
        run_application(int(identifier), json.load(sys.stdin))
    else:
        raise RuntimeError("Sous-commande du worker inconnue")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--rust-worker-step"]:
        rust_worker_step(*sys.argv[2:])
    else:
        main()
