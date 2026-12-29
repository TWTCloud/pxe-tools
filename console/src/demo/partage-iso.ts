import type { AjoutIso, PartageIso, ReglagesPartageIso, SaisiePartageIso } from "../api/partage-iso.ts";

const share: ReglagesPartageIso = {
  enabled: false, clients: [], keep_debian_iso: false, unavailable: null,
  export: "/var/lib/pxe-tools-share", mount_options: "vers=4.2", job: null,
};
const images: PartageIso["images"] = [];
let prochainId = 1;

export const partageIsoDemo = {
  etat: async (): Promise<PartageIso> => ({
    share: { ...share },
    images: [...images],
    published: share.enabled
      ? [...(share.keep_debian_iso ? ["debian-13.8.0-amd64.iso"] : []), ...images.map((image) => image.filename)]
      : [],
  }),
  regler: async (saisie: SaisiePartageIso) => {
    Object.assign(share, saisie, { job: { id: String(prochainId++), status: "success", error: null } });
    return { ...share };
  },
  ajouter: async (image: AjoutIso) => {
    const id = String(prochainId++);
    const nom = new URL(image.url).pathname.split("/").at(-1);
    images.unshift({
      id, status: "success", progress: 100, error: null, removal: null,
      filename: `iso-${id}-${image.name || (nom?.endsWith(".iso") ? nom : "image.iso")}`, sha256: image.sha256,
    });
    return { id };
  },
  retirer: async (id: string) => {
    const index = images.findIndex((image) => image.id === id);
    if (index >= 0) images.splice(index, 1);
    return { id: String(prochainId++) };
  },
};
