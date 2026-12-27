import type { Famille, SystemeResume, Systemes } from "./types.ts";

const FAMILLES_DES_IMAGES: Record<string, Famille> = {
  debian: "debian", ubuntu: "ubuntu", proxmox: "proxmox", fedora: "fedora",
  almalinux: "almalinux", rocky: "rocky", centos: "centos", rhel9: "rhel", rhel: "rhel",
};

/** Ce que la recherche rapide propose : les seuls systèmes qu’un appareil peut recevoir. */
export function resumerSystemes({ images, windows }: Systemes): SystemeResume[] {
  const prets = images.flatMap((image) => {
    const family = FAMILLES_DES_IMAGES[image.distro];
    return image.state === "ready" && family ? [{ id: image.id, family, version: image.version }] : [];
  });
  return [...prets, ...windows.map((w, rang) => ({ id: `windows-${rang}`, family: "windows" as const, version: w.editions.join(", ") }))];
}

export const familleImage = (distro: string): Famille => FAMILLES_DES_IMAGES[distro] ?? "alpine";
export const nomProcesseur = (arch: string): string => (arch === "arm64" ? "ARM 64 bits" : "Intel / AMD 64 bits");
