/** Les systèmes que TWT Deploy sait installer : leur nom, leur logo et une phrase pour les reconnaître. */
import almalinux from "./assets/logos/almalinux.svg";
import alpine from "./assets/logos/alpine-brandmark.svg";
import centos from "./assets/logos/centos.svg";
import debian from "./assets/logos/debian.svg";
import fedora from "./assets/logos/fedora.svg";
import proxmox from "./assets/logos/proxmox.svg";
import rocky from "./assets/logos/rocky.svg";
import ubuntu from "./assets/logos/ubuntu.svg";
import windows from "./assets/logos/windows-11.png";
import type { Famille } from "./api/types.ts";

export interface FamilleSysteme {
  id: Famille;
  nom: string;
  logo?: string;
  /** Une phrase pour quelqu'un qui ne connaît pas ce système. */
  usage: string;
  editeur: string;
  /** Le moteur demande un micrologiciel UEFI pour tous les systèmes sauf Debian. */
  uefi: boolean;
}

export const FAMILLES: FamilleSysteme[] = [
  { id: "debian", nom: "Debian", logo: debian, usage: "Stable et polyvalent. Un bon premier choix pour un serveur.", editeur: "Projet Debian", uefi: false },
  { id: "ubuntu", nom: "Ubuntu Server", logo: ubuntu, usage: "Très documenté, mis à jour pendant cinq ans.", editeur: "Canonical", uefi: true },
  { id: "windows", nom: "Windows", logo: windows, usage: "Pour un poste de travail. Demande une licence Microsoft.", editeur: "Microsoft", uefi: true },
  { id: "proxmox", nom: "Proxmox VE", logo: proxmox, usage: "Pour faire tourner plusieurs machines virtuelles.", editeur: "Proxmox", uefi: true },
  { id: "proxmox-backup", nom: "Proxmox Backup Server", logo: proxmox, usage: "Pour sauvegarder et restaurer vos systèmes.", editeur: "Proxmox", uefi: true },
  { id: "xcp-ng", nom: "XCP-ng", usage: "Hyperviseur Xen. XCP-ng ne démarre pas avec Secure Boot actif.", editeur: "Projet XCP-ng", uefi: true },
  { id: "fedora", nom: "Fedora Server", logo: fedora, usage: "Des logiciels récents, une nouvelle version tous les six mois.", editeur: "Projet Fedora", uefi: true },
  { id: "almalinux", nom: "AlmaLinux", logo: almalinux, usage: "Compatible avec Red Hat, suivi pendant dix ans.", editeur: "AlmaLinux OS Foundation", uefi: true },
  { id: "rocky", nom: "Rocky Linux", logo: rocky, usage: "Compatible avec Red Hat, suivi pendant dix ans.", editeur: "RESF", uefi: true },
  { id: "centos", nom: "CentOS Stream", logo: centos, usage: "La version de préparation de Red Hat Enterprise Linux.", editeur: "Projet CentOS", uefi: true },
  { id: "rhel", nom: "Red Hat Enterprise Linux", usage: "Pour les entreprises. Demande un compte Red Hat.", editeur: "Red Hat", uefi: true },
  { id: "opensuse", nom: "openSUSE Leap", usage: "Distribution communautaire openSUSE.", editeur: "openSUSE", uefi: true },
  { id: "sles", nom: "SUSE Linux Enterprise Server", usage: "Fournissez l’ISO Full officielle et son empreinte SHA-256.", editeur: "SUSE", uefi: true },
  { id: "oracle", nom: "Oracle Linux", usage: "Compatible avec Red Hat, avec les noyaux proposés par Oracle.", editeur: "Oracle", uefi: true },
];

export const famille = (id: Famille): FamilleSysteme =>
  FAMILLES.find((f) => f.id === id) ?? { id: "alpine", nom: "Alpine Linux", logo: alpine, usage: "", editeur: "Alpine", uefi: false };

export const estProxmox = (id: string): boolean => id === "proxmox" || id === "proxmox-backup";

export const utiliseKickstart = (id: string): boolean => ["almalinux", "rocky", "centos", "fedora", "oracle", "rhel"].includes(id);
