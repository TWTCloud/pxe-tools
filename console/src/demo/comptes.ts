/** Comptes et jetons dans la démonstration : gardés le temps de la visite, sans aucun secret réel. */
import type { ChangementCompte, Comptes, Jetons, JournalAcces, MoyensDeConnexion, SaisieCompte, SaisieJeton } from "../api/types.ts";

const DROITS: Comptes["rights"] = [
  ["devices.read", "Consulter l’inventaire", true], ["devices.write", "Ajouter ou modifier des appareils", true],
  ["devices.delete", "Supprimer des appareils", false], ["devices.power", "Commander l’alimentation et le démarrage", true],
  ["deployments.write", "Programmer les installations", true], ["disks.diagnose", "Programmer des diagnostics non destructifs", false],
  ["disks.wipe", "Effacer des disques et lancer des diagnostics en écriture", false], ["ansible.run", "Exécuter des opérations Ansible", true],
  ["remote_hosts.read", "Consulter les serveurs distants", true], ["remote_hosts.write", "Ajouter des serveurs distants", true],
  ["applications.read", "Consulter les applications", true], ["applications.write", "Installer, mettre à jour et sauvegarder les applications", true],
  ["applications.access", "Remettre ou réinitialiser l’accès aux applications", true],
  ["activity.read", "Consulter l’activité et les installations", true], ["activity.close", "Clôturer le suivi des opérations", false],
  ["jobs.read", "Consulter l’état des tâches", true], ["presets.read", "Lister les modèles d’installation", true],
  ["presets.write", "Consulter les données et gérer les modèles", false], ["images.read", "Consulter les images PXE", true],
  ["images.write", "Gérer les images PXE", false], ["settings.read", "Consulter les paramètres généraux", false],
  ["settings.write", "Modifier les paramètres généraux", false], ["logs.read", "Consulter les journaux détaillés", false],
].map(([key, label, api]) => ({ key: key as string, label: label as string, api: api as boolean }));

const compte = (id: string, username: string, admin: boolean, rights: string[], { current = false, service = false } = {}): Comptes["accounts"][number] => ({
  id, username, admin, enabled: true, current, rights, password: !service, break_glass: admin, by_groups: false, service, identities: [],
});

const comptes: Comptes = {
  managed: true, external: false, providers: false, rights: DROITS,
  accounts: [compte("1", "admin", true, [], { current: true }), compte("2", "technicien", false, ["devices.read", "deployments.write"])],
  group_providers: [], groups: [],
};

let jetons: Jetons["tokens"] = [
  { id: "1", name: "Suivi du parc", owner: "admin", own: true, service: false, rights: ["devices.read", "activity.read"], state: "active", expires_at: "2027-03-22T09:00:00Z", revoked_at: null },
];
let suivant = 3;

const SECRET = "pxe_exemple_de_demonstration";

export const comptesDemo = (): Comptes => ({ ...comptes, accounts: [...comptes.accounts] });

export const jetonsDemo = (tous: boolean): Jetons => ({ rights: DROITS, offered: DROITS.filter((d) => d.api).map((d) => d.key), tokens: jetons.filter((j) => tous || j.own) });

export function creerCompteDemo({ username, admin, rights, service }: SaisieCompte) {
  comptes.accounts.push(compte(String(suivant++), username, admin, rights, { service }));
}

export function changerCompteDemo(id: string, { enabled, admin, rights }: ChangementCompte) {
  comptes.accounts = comptes.accounts.map((c) =>
    c.id === id ? { ...c, enabled: enabled ?? c.enabled, admin: admin ?? c.admin, rights: rights ?? c.rights } : c);
}

export function creerJetonDemo({ name, rights, account }: SaisieJeton) {
  const id = String(suivant++);
  const service = comptes.accounts.find((c) => c.id === account);
  jetons = [{ id, name, owner: service?.username ?? "admin", own: !service, service: service !== undefined, rights, state: "active", expires_at: null, revoked_at: null }, ...jetons];
  return { id, secret: SECRET };
}

export function renouvelerJetonDemo(id: string, rights: string[]) {
  jetons = jetons.map((j) => (j.id === id ? { ...j, rights } : j));
  return { id, secret: SECRET };
}

export function revoquerJetonDemo(id: string) {
  jetons = jetons.map((j): Jetons["tokens"][number] => (j.id === id ? { ...j, state: "revoked", revoked_at: "2026-12-24T09:00:00Z" } : j));
}

export const connexionDemo = (): MoyensDeConnexion => ({
  password: "available", providers: false, methods: ["Mot de passe"], break_glass: true, last_break_glass: true, link: [], link_by_password: true,
});

export const journalDemo = (): JournalAcces => ({
  events: [
    { at: "2026-12-23T15:42:00Z", actor: "admin", operation: "token.create", target: "1" },
    { at: "2026-12-02T08:10:00Z", actor: "admin", operation: "account.create", target: "technicien" },
  ],
});
