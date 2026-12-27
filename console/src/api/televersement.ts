/** L’envoi d’un fichier depuis le navigateur : `fetch` ne dit pas combien d’octets sont partis. */
import type { ImportMedia } from "./types.ts";

export interface ChampsEnvoi {
  kind: ImportMedia["kind"];
  profile: string;
  sha256: string;
}

export function adresseEnvoi({ kind, profile, sha256 }: ChampsEnvoi): string {
  const parametres = new URLSearchParams({ kind });
  if (profile) parametres.set("profile", profile);
  if (sha256) parametres.set("sha256", sha256);
  return `/api/media/upload?${parametres}`;
}

export function envoyerFichier(
  requete: XMLHttpRequest,
  fichier: Blob,
  champs: ChampsEnvoi,
  progression: (part: number) => void,
  signal?: AbortSignal,
): Promise<void> {
  return new Promise((reussir, echouer) => {
    const interrompu = () => echouer(new Error("Envoi interrompu. Recommencez le transfert."));
    requete.open("POST", adresseEnvoi(champs));
    // Le serveur refuse tout autre type, y compris celui que le navigateur déduirait du nom du fichier.
    requete.setRequestHeader("Content-Type", "application/octet-stream");
    requete.upload.onprogress = (e) => {
      if (e.lengthComputable) progression(e.loaded / e.total);
    };
    requete.onload = () => {
      if (requete.status === 201) reussir();
      else if (requete.status === 401) echouer(new Error("La session a expiré. Reconnectez-vous, puis recommencez l’envoi."));
      // Cette route répond en texte.
      else echouer(new Error(requete.responseText.trim() || "Le serveur a refusé le fichier."));
    };
    requete.onerror = interrompu;
    requete.onabort = interrompu;
    signal?.addEventListener("abort", () => requete.abort());
    requete.send(fichier);
  });
}
