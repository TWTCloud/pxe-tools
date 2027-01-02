import { createKumoToastManager } from "@cloudflare/kumo";

export const messages = createKumoToastManager();

export const annoncer = (titre: string, texte?: string, ton: "success" | "error" | "info" | "default" = "success") => {
  messages.add({ title: titre, ...(texte ? { description: texte } : {}), variant: ton, timeout: 5000 });
};

/** Un clic sans confirmation : l’état d’avant revient depuis la notification. */
export function annoncerAnnulable(titre: string, texte: string, annuler: () => void) {
  const id: string = messages.add({
    title: titre, description: texte, variant: "success", timeout: 10_000,
    actions: [{ children: "Annuler", variant: "secondary", onClick: () => { annuler(); messages.close(id); } }],
  });
}
