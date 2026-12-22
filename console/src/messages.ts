import { createKumoToastManager } from "@cloudflare/kumo";

export const messages = createKumoToastManager();

export const annoncer = (titre: string, texte?: string, ton: "success" | "error" | "info" | "default" = "success") => {
  messages.add({ title: titre, ...(texte ? { description: texte } : {}), variant: ton, timeout: 5000 });
};
