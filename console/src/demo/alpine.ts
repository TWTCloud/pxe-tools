// SPDX-License-Identifier: AGPL-3.0-only
import type { SystemeService } from "../api/types.ts";

const libre = { allowed: true, reason: null };
let presente = true;

export function systemeServiceDemo(): SystemeService {
  return {
    name: "Alpine", version: "3.22", state: presente ? "ready" : "absent",
    progress: null, message: null, job: null, size_bytes: presente ? 512 * 1024 * 1024 : 0,
    actions: { download: presente ? null : libre, delete: presente ? libre : null },
  };
}

export function preparerServiceDemo() {
  presente = true;
}

export function retirerServiceDemo() {
  presente = false;
}
