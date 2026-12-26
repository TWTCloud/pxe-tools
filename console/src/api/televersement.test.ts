import { expect, test } from "vitest";
import { envoyerFichier } from "./televersement.ts";

function fausseRequete(status: number, responseText = "") {
  const appels: string[][] = [];
  const requete = {
    status: 0,
    responseText,
    upload: {},
    onload: null as (() => void) | null,
    onerror: null,
    onabort: null,
    open: (methode: string, adresse: string) => void appels.push([methode, adresse]),
    setRequestHeader: (nom: string, valeur: string) => void appels.push([nom, valeur]),
    send: () => {
      requete.status = status;
      requete.onload?.();
    },
    abort: () => {},
  };
  return { appels, requete: requete as unknown as XMLHttpRequest };
}

const champs = { kind: "windows-iso", profile: "", sha256: "" } as const;

test("envoi_impose_son_type", async () => {
  const { appels, requete } = fausseRequete(201);
  await envoyerFichier(requete, new Blob(["x"], { type: "application/x-iso9660-image" }), champs, () => {});
  expect(appels).toEqual([
    ["POST", "/api/media/upload?kind=windows-iso"],
    ["Content-Type", "application/octet-stream"],
  ]);
});

test("un_refus_reprend_le_message_du_serveur", async () => {
  const { requete } = fausseRequete(409, "Un envoi de fichier est déjà en cours.\n");
  await expect(envoyerFichier(requete, new Blob(["x"]), champs, () => {})).rejects.toThrow("Un envoi de fichier est déjà en cours.");
});
