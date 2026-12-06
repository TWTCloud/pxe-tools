"""Read-only selection qualification on file-only fixture origins."""
from contextlib import contextmanager
from datetime import datetime, timezone
from hashlib import sha256
from html import escape
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
from time import monotonic
from uuid import uuid4

from candidate import CLOSURE, FIELDS, PATH, PLAY, PROFILE, Refused, encode

BRANCH = "refs/heads/main"
MAX_OBJECT = 64 * 1024
DEADLINE = 2.0
GIT_ENV = {
    "PATH": os.defpath, "GIT_ALLOW_PROTOCOL": "file", "GIT_TERMINAL_PROMPT": "0",
    "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_SYSTEM": os.devnull,
    "GIT_NO_LAZY_FETCH": "1", "GIT_NO_REPLACE_OBJECTS": "1", "GIT_ATTR_NOSYSTEM": "1",
}
DEPS = (*CLOSURE[1:], "collections/requirements.yml")


class Unavailable(Refused):
    pass


class Changed(Refused):
    pass


class Budget:
    def __init__(self):
        self.until = monotonic() + DEADLINE

    def git(self, origin, *args):
        remaining = self.until - monotonic()
        if remaining <= 0:
            raise Unavailable("Délai de lecture Git dépassé")
        try:
            return subprocess.run(
                ["git", "--no-replace-objects", "--literal-pathspecs", "--git-dir", str(origin),
                 "-c", "core.hooksPath=" + os.devnull, *args],
                env=GIT_ENV, timeout=remaining, capture_output=True, check=True,
            ).stdout
        except (OSError, subprocess.SubprocessError) as error:
            raise Unavailable("Dépôt Git indisponible") from error

    def head(self, origin):
        # rev-parse reads the configured local bare origin itself, not a local clone cache.
        revision = self.git(origin, "rev-parse", "--verify", BRANCH + "^{commit}").decode().strip()
        if not re.fullmatch(r"[a-f0-9]{40}|[a-f0-9]{64}", revision):
            raise Refused("Révision de fixture invalide")
        return revision

    def file(self, origin, revision, path):
        entries = self.git(origin, "ls-tree", "-z", revision, "--", path).split(b"\0")
        if len(entries) != 2 or not entries[0] or entries[1]:
            raise Refused("Fichier requis absent")
        meta, actual = entries[0].split(b"\t", 1)
        mode, kind, oid = meta.decode().split()
        if actual.decode() != path or mode != "100644" or kind != "blob":
            raise Refused("Fichier de fixture non ordinaire")
        length = int(self.git(origin, "cat-file", "-s", oid))
        if length > MAX_OBJECT:
            raise Refused("Fichier de fixture trop volumineux")
        content = self.git(origin, "cat-file", "blob", oid)
        if len(content) != length:
            raise Refused("Objet Git modifié pendant la lecture")
        return {"oid": oid, "sha256": sha256(content).hexdigest(),
                "content": content.decode("utf-8")}


class Selection:
    def __init__(self, path, fixture_root, config=None, infra=None):
        self.db_path = path
        self.config = self._fixture_origin(fixture_root, config)
        self.infra = self._fixture_origin(fixture_root, infra)
        self.scope = encode([str(source) if source else None for source in (self.config, self.infra)])
        if self.config is None and self.infra is not None:
            raise ValueError("Infra sans Config")
        with self.db() as db:
            db.execute("CREATE TABLE IF NOT EXISTS previews(id TEXT PRIMARY KEY, opened TEXT NOT NULL, "
                       "snapshot BLOB NOT NULL, digest TEXT NOT NULL, scope BLOB NOT NULL, "
                       "invalid INTEGER NOT NULL DEFAULT 0)")
            db.execute("CREATE TABLE IF NOT EXISTS jobs(id INTEGER PRIMARY KEY, preview TEXT UNIQUE NOT NULL, "
                       "snapshot BLOB NOT NULL, digest TEXT NOT NULL, effect TEXT)")

    @contextmanager
    def db(self):
        db = sqlite3.connect(self.db_path, timeout=5)
        try:
            db.execute("BEGIN IMMEDIATE")
            with db:
                yield db
        finally:
            db.close()

    @staticmethod
    def _fixture_origin(root, origin):
        if origin is None:
            return None
        origin = Path(origin)
        if (not origin.is_absolute() or origin.resolve() != origin
                or origin.parent != root or origin.name not in {"config.git", "infra.git"}):
            raise ValueError("Seuls les dépôts fictifs voisins de la base sont admis")
        return origin

    def capture(self):
        if self.config is None:
            return {"mode": "local", "model": {"name": "Modèle local fictif"}, "revisions": {}, "files": {}}
        budget = Budget()
        repositories = {"Config": self.config}
        if self.infra is not None:
            repositories["Infra"] = self.infra
        revisions = {name: budget.head(origin) for name, origin in repositories.items()}
        # Origin identity is part of the receipt, along with branch and immutable object id.
        refs = {name: {"branch": BRANCH, "commit": revisions[name], "origin": str(origin)}
                for name, origin in repositories.items()}
        files = {}

        def read(name, path):
            entry = budget.file(repositories[name], revisions[name], path)
            files[f"{name}/{path}"] = entry
            return entry["content"]

        model = json.loads(read("Config", PATH))
        manifest = json.loads(read("Config", PROFILE))
        active = "Infra" if self.infra else "Config"
        if (not isinstance(model, dict) or set(model) != set(FIELDS) or model["name"] != "Recette fictive"
                or model["ansible_role"] != "base" or model["distro"] != "debian"
                or manifest != {"playbooks": {"base": PLAY}, "source": active}):
            raise Refused("Modèle ou source du playbook non autorisé")
        play, base_meta, base, smart, collections = (json.loads(read(active, p)) for p in DEPS)
        if (play != {"roles": ["base"]} or base_meta != {"dependencies": ["smartd"]}
                or collections != {"ansible.posix": "2.2.0"}
                or base not in ({"marker": "base-A"}, {"marker": "base-B"})
                or smart != {"marker": "smartd-A"}):
            raise Refused("Fermeture de dépendances de fixture invalide")
        if any(budget.head(origin) != revisions[name] for name, origin in repositories.items()):
            raise Changed("Révision modifiée pendant la lecture")
        return {"mode": "git", "model": model, "revisions": refs, "files": files, "playbook_source": active}

    def open(self):
        with self.db() as db:
            try:
                current = self.capture()
            except Unavailable:
                saved = db.execute(
                    "SELECT id,opened,snapshot FROM previews WHERE scope=? ORDER BY rowid DESC LIMIT 1",
                    (self.scope,),
                ).fetchone()
                if saved is None:
                    return {"state": "indisponible", "id": None, "seen": None, "snapshot": None}
                return {"state": "copie datée", "id": saved[0], "seen": saved[1],
                        "snapshot": json.loads(saved[2])}
            except (Refused, ValueError):
                return {"state": "à relire", "id": None, "seen": None, "snapshot": None}
            token = uuid4().hex
            seen = datetime.now(timezone.utc).isoformat(timespec="seconds")
            raw = encode(current)
            db.execute("INSERT INTO previews(id,opened,snapshot,digest,scope) VALUES (?,?,?,?,?)",
                       (token, seen, raw, sha256(raw).hexdigest(), self.scope))
            return {"state": "courant", "id": token, "seen": seen, "snapshot": current}

    def confirm(self, token):
        with self.db() as db:
            result = db.execute("SELECT snapshot,digest,invalid FROM previews WHERE id=? AND scope=?",
                                (token, self.scope)).fetchone()
            if result is None or result[2]:
                return "relire", None
            raw, digest, _ = result
            try:
                fresh = encode(self.capture())
            except Unavailable:
                return "indisponible", None
            except (Refused, ValueError):
                fresh = None
            if raw != fresh or sha256(raw).hexdigest() != digest:
                db.execute("UPDATE previews SET invalid=1 WHERE id=?", (token,))
                return "relire", None
            db.execute("INSERT INTO jobs(preview,snapshot,digest) VALUES (?,?,?) ON CONFLICT(preview) DO NOTHING",
                       (token, raw, digest))
            job, = db.execute("SELECT id FROM jobs WHERE preview=?", (token,)).fetchone()
            return "validé", job

    def run(self, job):
        """Synthetic effect only. Read the confirmed immutable snapshot, never a branch."""
        with self.db() as db:
            row = db.execute("SELECT snapshot,digest,effect FROM jobs WHERE id=?", (job,)).fetchone()
            if row is None:
                raise Refused("Aucun instantané confirmé")
            raw, digest, previous = row
            if sha256(raw).hexdigest() != digest:
                raise Refused("Empreinte de l’instantané incohérente")
            snapshot = json.loads(raw)
            for entry in snapshot["files"].values():
                if sha256(entry["content"].encode()).hexdigest() != entry["sha256"]:
                    raise Refused("Dépendance de l’instantané incohérente")
            if previous is not None:
                return json.loads(previous)
            effect = {"revisions": snapshot["revisions"],
                      "markers": ["local"] if snapshot["mode"] == "local" else [
                          json.loads(snapshot["files"][f"{snapshot['playbook_source']}/{path}"]["content"])["marker"]
                          for path in DEPS[2:4]
                      ]}
            db.execute("UPDATE jobs SET effect=? WHERE id=?", (json.dumps(effect), job))
            return effect


def selector(view):
    snapshot = view["snapshot"] or {}
    name = escape(snapshot.get("model", {}).get("name", "Aucun"))
    refs = "".join(f"<li>{escape(label)} <code>{escape(ref['commit'])}</code></li>"
                   for label, ref in snapshot.get("revisions", {}).items())
    button = "" if view["state"] == "courant" else " disabled"
    return ('<!doctype html><html lang="fr"><meta charset="utf-8"><title>Sélecteur de qualification</title>'
            f'<main><h1>Modèle et playbook</h1><p role="status">{escape(view["state"])}</p>'
            f'<p>Copie observée le {escape(view["seen"] or "—")}</p>'
            f'<label>Modèle <select><option>{name}</option></select></label>'
            f'<p>Source du playbook {escape(snapshot.get("playbook_source", "locale"))}</p>'
            f'<ul>{refs}</ul><button type="button"{button}>Confirmer la sélection</button></main></html>')
