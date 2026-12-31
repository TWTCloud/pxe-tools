import { client } from "./client.ts";

export interface TacheIso {
  id: string;
  status: "pending" | "running" | "success" | "failed" | "skipped";
  error: string | null;
}

export interface ReglagesPartageIso {
  enabled: boolean;
  clients: string[];
  keep_debian_iso: boolean;
  unavailable: string | null;
  export: string;
  mount_options: string;
  job: TacheIso | null;
}

export interface ImportIso extends TacheIso {
  filename: string;
  sha256: string;
  progress: number;
  removal: TacheIso | null;
}

export interface PartageIso {
  share: ReglagesPartageIso;
  images: ImportIso[];
  published: string[];
}

export type AjoutIso = { name: string; url: string; sha256: string };
export type SaisiePartageIso = Pick<ReglagesPartageIso, "enabled" | "clients" | "keep_debian_iso">;

const ROUTE = "/settings/iso-share";

export const partageIso = {
  etat: () => client.lire<PartageIso>(ROUTE + "/images"),
  regler: (saisie: SaisiePartageIso) => {
    const corps = new URLSearchParams({
      enabled: saisie.enabled ? "on" : "off",
      keep_debian_iso: saisie.keep_debian_iso ? "on" : "off",
    });
    saisie.clients.forEach((adresse) => corps.append("clients", adresse));
    return client.ecrire<ReglagesPartageIso>("POST", ROUTE, corps);
  },
  ajouter: (image: AjoutIso) => client.formulaire<{ id: string }>(ROUTE + "/images", image),
  retirer: (id: string) => client.formulaire<{ id: string }>(ROUTE + "/images/remove", { id }),
};
