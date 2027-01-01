/** Ce qu’il faut pour donner un fichier Windows ou Red Hat à TWT Deploy. Le serveur revérifie tout. */
import type { ImportMedia } from "./types.ts";

export interface SaisieMedia {
  kind: ImportMedia["kind"];
  /**
   * `editeur` : DVD Red Hat ou évaluation Windows Server, pris chez l’éditeur ; `envoi` : depuis cet
   * ordinateur ; `lien` : téléchargé par le serveur ; `serveur` : dossier d’import.
   */
  origine: "editeur" | "envoi" | "lien" | "serveur";
  fichier: boolean;
  nom: string;
  lien: string;
  sha256: string;
  profile: string;
  /** Chez l’éditeur : les DVD Red Hat et le jeton, ou les versions d’évaluation et leur langue. */
  dvds: string[];
  jeton: string;
  versions: string[];
  langue: string;
  confirme?: boolean;
}

export const somme = (texte: string): boolean => /^[0-9a-f]{64}$/i.test(texte.trim());

/** Microsoft ne publie pas d’empreinte pour l’Evaluation Center ; celles de Red Hat, le serveur les connaît. */
const lienSansSomme = ({ kind, origine, lien }: SaisieMedia) =>
  kind === "windows-iso" && origine === "lien" && lien.startsWith("https://software-static.download.prss.microsoft.com/");

export const sommeFacultative = (saisie: SaisieMedia): boolean => saisie.kind === "rhel9" || saisie.origine === "envoi" || lienSansSomme(saisie);

export function mediaPret(saisie: SaisieMedia): boolean {
  const { kind, origine, fichier, nom, lien, sha256, profile, dvds, jeton, versions, langue } = saisie;
  if (kind === "sles" && (origine !== "serveur" || !somme(sha256) || !saisie.confirme)) return false;
  if (origine === "editeur") return kind === "rhel9" ? dvds.length > 0 && jeton.trim() !== "" : versions.length > 0 && langue !== "";
  if (kind === "winpe" && !/^[a-z0-9-]{1,40}$/.test(profile)) return false;
  if (sha256 ? !somme(sha256) : !sommeFacultative(saisie)) return false;
  if (kind === "rhel9" && sha256 && !saisie.confirme) return false;
  if (origine === "envoi") return fichier;
  if (origine === "lien") return /^https:\/\/\S+$/.test(lien);
  return nom !== "" && !nom.includes("/");
}
