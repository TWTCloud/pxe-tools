#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Compare two console capture sets and check the pull request's route scope."""

import argparse
from collections import Counter, defaultdict
from dataclasses import dataclass
import json
from pathlib import Path
import re
from urllib.parse import urlsplit


SCOPE_PREFIX = "UI-Scope:"
ROUTE = re.compile(r"/[A-Za-z0-9._~%/-]*")
FILENAME = re.compile(r"[a-z0-9]+(?:-[a-z0-9]+)*\.png")
SHA = re.compile(r"[a-f0-9]{40}")


@dataclass(frozen=True)
class Change:
    filename: str
    before_page: str | None
    after_page: str | None
    reason: str
    outside_scope: frozenset[str]


def manifest(directory):
    index = json.loads((directory / "index-captures.json").read_text(encoding="utf-8"))
    images = {file.name for file in directory.glob("*.png") if file.is_file()}
    if not isinstance(index, dict) or not index or index.keys() != images:
        raise ValueError(f"L’index {directory} doit correspondre aux PNG présents.")
    pages = {}
    for filename, entry in index.items():
        parts = urlsplit(entry["path"])
        if not FILENAME.fullmatch(filename) or parts.scheme or parts.netloc or not ROUTE.fullmatch(parts.path):
            raise ValueError(f"Entrée invalide dans l’index {directory} pour {filename!r}.")
        pages[filename] = parts.path
    return pages


def pulled_scope(event_file, base_sha, head_sha):
    pr = json.loads(event_file.read_text(encoding="utf-8"))["pull_request"]
    if (pr["base"]["sha"], pr["head"]["sha"]) != (base_sha, head_sha):
        raise ValueError("Les SHA comparés diffèrent de ceux de l’événement de la PR.")
    return {
        line.removeprefix(SCOPE_PREFIX).strip()
        for line in (pr["body"] or "").splitlines()
        if line.startswith(SCOPE_PREFIX)
    }


def compare(directory, declared):
    before_dir, after_dir = directory / "before", directory / "after"
    before, after = manifest(before_dir), manifest(after_dir)
    totals = defaultdict(Counter)
    changes = []
    for filename in sorted(before.keys() | after.keys()):
        before_page, after_page = before.get(filename), after.get(filename)
        pages = frozenset(page for page in (before_page, after_page) if page is not None)
        if before_page is None:
            reason = "Capture ajoutée"
        elif after_page is None:
            reason = "Capture retirée"
        elif before_page != after_page:
            reason = "Chemin de la capture modifié"
        elif (before_dir / filename).read_bytes() != (after_dir / filename).read_bytes():
            reason = "PNG modifié"
        else:
            totals[before_page]["identical"] += 1
            continue

        outside = pages - declared
        for page in pages:
            totals[page]["outside" if page in outside else "declared"] += 1
        changes.append(Change(filename, before_page, after_page, reason, outside))
    return totals, changes


def report(directory, base_sha, head_sha, declared, totals, changes):
    unknown = declared - totals.keys()
    outside = sum(bool(change.outside_scope) for change in changes)
    identical = sum(counts["identical"] for counts in totals.values())
    summary = f"{identical} captures identiques, {len(changes)} écarts, dont {outside} hors périmètre."
    scope = ", ".join(f"`{page}`" for page in sorted(declared)) or "aucun chemin"
    lines = [
        "# Comparaison visuelle de la console", "",
        f"Base `{base_sha}`, tête `{head_sha}`.", "",
        summary, "",
        f"Périmètre déclaré dans la comparaison ({scope}).", "",
    ]
    if unknown:
        paths = ", ".join(f"`{page}`" for page in sorted(unknown))
        lines += [f"Chemins déclarés absents de la matrice ({paths}).", ""]
    lines += [
        "| Page | Identiques | Dans le périmètre | Hors périmètre |",
        "| --- | ---: | ---: | ---: |",
        *(
            f"| `{page}` | {counts['identical']} | {counts['declared']} | {counts['outside']} |"
            for page, counts in sorted(totals.items())
        ),
    ]
    if changes:
        lines += [
            "", "## Écarts détaillés", "",
            "| Capture | Page avant | Avant | Page après | Après | Écart | Hors périmètre |",
            "| --- | --- | --- | --- | --- | --- | --- |",
        ]
        for change in changes:
            filename = change.filename
            before = f"`{change.before_page}` | [PNG](before/{filename})" if change.before_page else "— | —"
            after = f"`{change.after_page}` | [PNG](after/{filename})" if change.after_page else "— | —"
            paths = ", ".join(f"`{page}`" for page in sorted(change.outside_scope)) or "—"
            lines.append(f"| `{filename}` | {before} | {after} | {change.reason} | {paths} |")
    (directory / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(summary)
    if unknown:
        print(f"Chemins déclarés absents de la matrice ({', '.join(sorted(unknown))}).")
    return int(bool(unknown or outside))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="directory containing before/ and after/ captures")
    parser.add_argument("--base-sha", required=True)
    parser.add_argument("--head-sha", required=True)
    scope_source = parser.add_mutually_exclusive_group()
    scope_source.add_argument("--pr-event", type=Path, help="GitHub pull_request event JSON")
    scope_source.add_argument("--scope", action="append", default=[], help="exact changed path, repeatable")
    args = parser.parse_args()
    if not SHA.fullmatch(args.base_sha) or not SHA.fullmatch(args.head_sha):
        parser.error("Les SHA doivent comporter 40 caractères hexadécimaux.")
    try:
        declared = pulled_scope(args.pr_event, args.base_sha, args.head_sha) if args.pr_event else set(args.scope)
        if any(not ROUTE.fullmatch(page) or page.startswith("//") for page in declared):
            raise ValueError("Chaque déclaration UI-Scope doit contenir un chemin exact, sans requête ni ancre.")
        totals, changes = compare(args.directory, declared)
        return report(args.directory, args.base_sha, args.head_sha, declared, totals, changes)
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
