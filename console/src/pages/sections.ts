/** Sections de la page Réglages, partagées avec la recherche rapide. */
import { peut, voit } from "../droits.ts";
import type { Moi, Permission, Section } from "../api/types.ts";

export interface SectionReglage {
  id: string;
  titre: string;
  groupe: "Essentiel" | "Avancé";
  mots: string;
  /** Rubriques du serveur : l’une d’elles suffit pour que la section soit montrée. */
  rubriques: Section[];
  droit?: Permission;
}

export const SECTIONS: SectionReglage[] = [
  { id: "demarrage-reseau", titre: "Démarrage par le réseau", groupe: "Essentiel", mots: "pxe dhcp interface proxy", rubriques: ["network"] },
  { id: "mises-a-jour", titre: "Mises à jour", groupe: "Essentiel", mots: "version canal paquets redemarrer", rubriques: ["updates"] },
  { id: "comptes", titre: "Comptes et droits", groupe: "Essentiel", mots: "utilisateur mot de passe oidc administrateur", rubriques: ["accounts"] },
  { id: "acces", titre: "Accès à la console", groupe: "Avancé", mots: "session https port certificat tls acme", rubriques: ["settings", "console", "certificates"] },
  { id: "decouverte", titre: "Découverte des appareils", groupe: "Avancé", mots: "inventaire http tftp arret dns", rubriques: ["settings"] },
  { id: "menu-demarrage", titre: "Menu et Secure Boot", groupe: "Avancé", mots: "ipxe cle signature", rubriques: ["ipxe"] },
  { id: "partage-iso", titre: "Partage des ISO", groupe: "Avancé", mots: "nfs proxmox hyperviseur empreinte conservation debian", rubriques: ["console"] },
  { id: "ansible", titre: "Ansible", groupe: "Avancé", mots: "automatisation playbook module", rubriques: ["ansible"] },
  { id: "serveurs-existants", titre: "Serveurs existants", groupe: "Avancé", mots: "ssh applications distants", rubriques: [], droit: "remote_hosts.read" },
  { id: "danger", titre: "Zone de danger", groupe: "Avancé", mots: "effacer reinitialiser inventaire", rubriques: ["console"] },
];

export const sectionsPermises = (moi: Moi | undefined) => SECTIONS.filter((s) => s.droit ? peut(moi, s.droit) : voit(moi, ...s.rubriques));
