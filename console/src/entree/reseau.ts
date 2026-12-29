/** L’étape du réseau : ce qui est proposé, ce qui est vérifié avant l’envoi, ce qui part au serveur. */
import type { Configuration, DemandeReseau, Interface, Role } from "./serveur.ts";

export type RoleReseau = Exclude<Role, "console">;

export const ADRESSES: Record<RoleReseau, string> = { proxy: "Box ou routeur", external: "DHCP déjà réglé", server: "TWT Deploy" };

export interface Saisie {
  role: RoleReseau;
  /** Les prises choisies, au format du serveur : `eth0|192.0.2.10`. */
  prises: string[];
  acceptees: string;
  annonces: string;
  premiere: string;
  derniere: string;
  passerelle: string;
  dns: string;
  accord: boolean;
}
export type Erreurs = Partial<Record<Exclude<keyof Saisie, "role">, string>>;

/** Les champs nommés par un refus du serveur. */
export const CHAMPS: Record<string, keyof Erreurs> = { networks: "prises", clients: "acceptees", announcements: "annonces", first: "premiere", last: "derniere", gateway: "passerelle", dns: "dns", confirm: "accord" };

export const cle = (i: Interface) => `${i.interface}|${i.address}`;

export function saisieInitiale({ network, interfaces }: Pick<Configuration, "network" | "interfaces">): Saisie {
  const garde = network && network.role !== "console" ? { ...network, role: network.role } : undefined;
  return {
    role: garde?.role ?? "proxy",
    prises: garde?.networks ?? [],
    acceptees: garde?.clients ?? "",
    annonces: garde?.announcements ?? "",
    premiere: garde?.dhcp?.first ?? "",
    derniere: garde?.dhcp?.last ?? "",
    passerelle: garde?.dhcp?.gateway ?? "",
    dns: garde?.dhcp?.dns ?? "",
    // Jamais repris : c’est à la personne de le confirmer pour cette plage-ci.
    accord: false,
  };
}

/** Une prise débranchée entre-temps n’est plus choisie ; seule, elle n’a pas à l’être. */
export function prisesRetenues(prises: string[], interfaces: Interface[]): Interface[] {
  return interfaces.length === 1 ? interfaces : interfaces.filter((i) => prises.includes(cle(i)));
}

const IPV4 = /^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/;
const CIDR = /^(\d{1,3}\.){3}\d{1,3}\/\d{1,2}$/;
const nombre = (ip: string) => ip.split(".").reduce((n, x) => n * 256 + Number(x), 0);
const mots = (texte: string) => texte.split(/\s+/).filter(Boolean);

/** Les limites n’existent que pour une seule prise, et pas quand TWT Deploy donne les adresses. */
export const limitable = (role: RoleReseau, retenues: Interface[]) => role !== "server" && retenues.length < 2;

export function erreursDuReseau(s: Saisie, retenues: Interface[]): Erreurs {
  const erreurs: Erreurs = {};
  if (retenues.length === 0) erreurs.prises = "Choisissez au moins une prise.";
  else if (s.role === "server" && retenues.length > 1) erreurs.prises = "Une seule prise quand TWT Deploy donne les adresses.";
  if (limitable(s.role, retenues)) {
    if (s.acceptees && !CIDR.test(s.acceptees)) erreurs.acceptees = "Exemple : 192.0.2.0/25";
    if (s.role === "proxy" && s.annonces && !CIDR.test(s.annonces)) erreurs.annonces = "Exemple : 192.0.2.0/25";
  }
  if (s.role !== "server") return erreurs;
  if (!IPV4.test(s.premiere)) erreurs.premiere = "Exemple : 192.0.2.100";
  if (!IPV4.test(s.derniere)) erreurs.derniere = "Exemple : 192.0.2.200";
  else if (!erreurs.premiere && nombre(s.derniere) < nombre(s.premiere)) erreurs.derniere = "Elle doit venir après la première.";
  if (s.passerelle && !IPV4.test(s.passerelle)) erreurs.passerelle = "Exemple : 192.0.2.1, ou rien.";
  if (mots(s.dns).length > 3) erreurs.dns = "Trois serveurs au plus.";
  else if (mots(s.dns).some((x) => !IPV4.test(x))) erreurs.dns = "Exemple : 192.0.2.1";
  if (!s.accord) erreurs.accord = "Confirmez pour continuer.";
  return erreurs;
}

/** Ce qui est masqué à l’écran ne part pas : une limite saisie puis cachée surprendrait. */
export function demande(s: Saisie, retenues: Interface[]): DemandeReseau {
  const limites = limitable(s.role, retenues);
  return {
    role: s.role,
    networks: retenues.map(cle),
    clients: limites ? s.acceptees : "",
    announcements: limites && s.role === "proxy" ? s.annonces : "",
    ...(s.role === "server" ? { dhcp: { first: s.premiere, last: s.derniere, gateway: s.passerelle, dns: mots(s.dns).join(" "), confirm: s.accord } } : {}),
  };
}
