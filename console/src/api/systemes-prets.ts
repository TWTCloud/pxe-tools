import type { Famille, MediaImporte, SystemeResume, Systemes } from "./types.ts";

const FAMILLES_DES_IMAGES: Record<string, Famille> = {
  debian: "debian", ubuntu: "ubuntu", proxmox: "proxmox", "proxmox-backup": "proxmox-backup", fedora: "fedora",
  almalinux: "almalinux", rocky: "rocky", centos: "centos", rhel9: "rhel", rhel: "rhel", oracle: "oracle", opensuse: "opensuse", sles: "sles", "xcp-ng": "xcp-ng",
};

/** Ce que la recherche rapide propose : les seuls systèmes qu’un appareil peut recevoir. */
export function resumerSystemes({ images, media }: Systemes): SystemeResume[] {
  const prets = images.flatMap((image) => {
    const family = FAMILLES_DES_IMAGES[image.distro];
    return image.state === "ready" && family ? [{ id: image.id, family, version: image.version }] : [];
  });
  const importes = media
    .filter((m) => m.state === "ready" && !imageSeule(m))
    .map((m) => ({ id: m.key, family: m.family, version: m.version ?? m.editions.join(", ") }));
  return [...prets, ...importes];
}

/** Une image Windows sans rien pour démarrer : elle attend l’archive WinPE qui s’en servira. */
export const imageSeule = (media: MediaImporte): boolean => media.key.startsWith("windows-image/");

export const familleImage = (distro: string): Famille => FAMILLES_DES_IMAGES[distro] ?? "alpine";
export const nomProcesseur = (arch: string): string => (arch === "arm64" ? "ARM 64 bits" : "Intel / AMD 64 bits");
