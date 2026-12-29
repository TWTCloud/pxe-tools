// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from 'node:fs';

const credentials = JSON.parse(readFileSync(0, 'utf8'));
const response = await fetch('http://127.0.0.1:3000/api/auth/login', {
  method: 'POST',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify(credentials),
  signal: AbortSignal.timeout(10000),
});
const payload = response.ok ? await response.json() : {};
if (!payload.token || !payload.user?.isAdmin || payload.user.username !== credentials.username ||
    payload.user.passwordChangeRequired) {
  throw new Error('Le compte Umami attendu ne peut pas se connecter.');
}
