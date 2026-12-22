/** Sections de la page Réglages, partagées avec la recherche rapide. */
export interface SectionReglage {
  id: string;
  titre: string;
  groupe: "Essentiel" | "Avancé";
  mots: string;
}

export const SECTIONS: SectionReglage[] = [
  { id: "demarrage-reseau", titre: "Démarrage par le réseau", groupe: "Essentiel", mots: "pxe dhcp interface proxy" },
  { id: "mises-a-jour", titre: "Mises à jour", groupe: "Essentiel", mots: "version canal paquets redemarrer" },
  { id: "comptes", titre: "Comptes et droits", groupe: "Essentiel", mots: "utilisateur mot de passe oidc administrateur" },
  { id: "acces", titre: "Accès à la console", groupe: "Avancé", mots: "session https port certificat tls acme" },
  { id: "decouverte", titre: "Découverte des appareils", groupe: "Avancé", mots: "inventaire http tftp arret dns" },
  { id: "menu-demarrage", titre: "Menu et Secure Boot", groupe: "Avancé", mots: "ipxe cle signature" },
  { id: "ansible", titre: "Ansible", groupe: "Avancé", mots: "automatisation playbook module" },
  { id: "danger", titre: "Zone de danger", groupe: "Avancé", mots: "effacer reinitialiser inventaire" },
];
