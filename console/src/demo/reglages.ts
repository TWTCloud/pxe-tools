/** Les réglages de la démonstration, gardés le temps de la visite. */
import { ErreurApi } from "../api/client.ts";
import type {
  CertificatConsole, EtatMisesAJour, PortConsole, ReglagesGeneraux, ReseauPxe, SaisieAcme, SaisieReseau, ServicesServeur,
} from "../api/types.ts";

let generaux: ReglagesGeneraux = {
  editable: { general: true, administrator: true, session: true },
  boot_protocol: "http",
  discovery_wait_minutes: 60,
  dns: ["192.0.2.1"],
  ipxe: false,
  session: { idle_minutes: 480, max_minutes: 480 },
};

let reseau: ReseauPxe = {
  role: "proxy",
  addresses: [{ value: "eth0|192.0.2.10", interface: "eth0", address: "192.0.2.10", subnet: "192.0.2.0/24", selected: true }],
  missing_interfaces: false,
  custom_subnet: null,
  proxy_subnet: null,
  dhcp: null,
  pending: false,
};

let certificat: CertificatConsole = {
  certificate: { kind: "instance", names: ["pxe.exemple.test"], host: null, expires: null },
  acme: { managed_by_service: false, mode: "off", contact: "", host: "pxe.exemple.test", directory: null, root_ca: null, service_authority: false, progress: null },
};

let port: PortConsole = { port: 443, http_port: 80, direct: true, trial: null };

let misesAJour: EtatMisesAJour = {
  phase: "up_to_date",
  available: false,
  message: "TWT Deploy et les modules installés sont à jour.",
  blockers: [],
  progress: null,
  reboot_required: false,
  release_notes: "https://github.com/TWTCloud/twt-deploy/releases",
  installed: { "pxe-tools": "0.1.0~beta" },
  candidates: {},
  plan: "",
  channel: "stable",
  checked_at: 1_766_000_000,
  auto_check: true,
};

export const reglagesDemo = () => generaux;
export const reseauDemo = () => reseau;
export const certificatDemo = () => certificat;
export const portDemo = () => port;
export const misesAJourDemo = () => misesAJour;

export const servicesDemo = (traitementArrete: boolean): ServicesServeur => ({
  services: [
    { id: "console", name: "Console web", details: "", tone: "success", state: "Accessible" },
    { id: "http", name: "HTTP PXE", details: "192.0.2.10:80", tone: "success", state: "Actif" },
    traitementArrete
      ? { id: "worker", name: "Service de traitement", details: "Aucun signal récent", tone: "danger", state: "Arrêté" }
      : { id: "worker", name: "Service de traitement", details: "", tone: "success", state: "Actif" },
  ],
});

export function reglerDemo(changement: Partial<ReglagesGeneraux>) {
  generaux = { ...generaux, ...changement };
}

export function reglerReseauDemo(saisie: SaisieReseau) {
  if (saisie.role === "server" && !saisie.dhcp?.confirm)
    throw new ErreurApi(422, "Confirmez que TWT Deploy sera le seul serveur DHCP sur le réseau choisi.", "invalid_request", "dhcp.confirm");
  reseau = {
    ...reseau,
    role: saisie.role,
    addresses: reseau.addresses.map((a) => ({ ...a, selected: saisie.addresses.includes(a.value) })),
    custom_subnet: saisie.custom_subnet,
    proxy_subnet: saisie.proxy_subnet,
    dhcp: saisie.dhcp && { first: saisie.dhcp.first, last: saisie.dhcp.last, gateway: saisie.dhcp.gateway || null, dns: saisie.dhcp.dns },
  };
}

export function certificatImporteDemo(importe: boolean) {
  certificat = { ...certificat, certificate: { ...certificat.certificate, kind: importe ? "imported" : "instance" } };
}

export function acmeDemo(saisie: SaisieAcme) {
  certificat = { ...certificat, acme: { ...certificat.acme, mode: saisie.mode, contact: saisie.contact, host: saisie.host || null, progress: saisie.mode === "off" ? null : "waiting" } };
}

export function essaiDemo(nouveau: number | null) {
  port = { ...port, trial: nouveau === null ? null : { port: nouveau, mine: true, seconds_left: 120 } };
  return port;
}

export function majDemo(changement: Partial<EtatMisesAJour>) {
  misesAJour = { ...misesAJour, ...changement };
}
