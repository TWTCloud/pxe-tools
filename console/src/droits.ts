/** Ce que le compte peut faire : le moteur refuse de toute façon, la console évite de le proposer. */
import { createContext, useContext } from "react";
import type { Moi, Permission, Section } from "./api/types.ts";

export const MoiContexte = createContext<Moi | undefined>(undefined);
export const useMoi = () => useContext(MoiContexte);

/** Tant que le compte n’est pas lu, aucune action n’est proposée. */
export const peut = (moi: Moi | undefined, droit: Permission): boolean => moi?.permissions.includes(droit) ?? false;

export const REGLAGES: Section[] = ["settings", "network", "ipxe", "ansible", "console", "certificates", "updates", "accounts"];

/** Sans le compte, rien n’est retiré : le menu ne clignote pas, et une lecture en échec ne le vide pas. */
export const voit = (moi: Moi | undefined, ...sections: Section[]): boolean => !moi || sections.some((s) => moi.sections.includes(s));

/** Les entrées du menu latéral, d’après les rubriques que le serveur accorde. */
export const rubriques = (moi: Moi | undefined) => ({
  accueil: voit(moi, "overview"),
  appareils: voit(moi, "devices"),
  applications: !moi || peut(moi, "applications.read"),
  activite: voit(moi, "activity", "jobs"),
  images: voit(moi, "images"),
  modeles: voit(moi, "presets"),
  reglages: voit(moi, ...REGLAGES) || peut(moi, "remote_hosts.read"),
});
