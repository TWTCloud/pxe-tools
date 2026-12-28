import { expect, test, vi } from "vitest";
import { ErreurApi, ErreurCoupure, SessionTerminee, creerClient } from "./client.ts";

const json = (statut: number, corps: unknown, entetes?: Record<string, string>) =>
  new Response(JSON.stringify(corps), { status: statut, ...(entetes ? { headers: entetes } : {}) });
const texte = (statut: number, corps: string, entetes?: Record<string, string>) =>
  new Response(corps, { status: statut, ...(entetes ? { headers: entetes } : {}) });

/** Un serveur qui ne répond jamais. */
const MUET = new Error("muet");

/** `reponses` est consommé dans l’ordre ; une `Error` simule un réseau coupé. */
function banc(...reponses: (Response | Error)[]) {
  const appels: { chemin: string; options: RequestInit }[] = [];
  const attentes: number[] = [];
  const quitter = vi.fn<(adresse: string) => void>();
  const recharger = vi.fn();
  const abandon = new AbortController();
  const client = creerClient({
    fetch: (async (chemin: string, options: RequestInit) => {
      appels.push({ chemin, options });
      const suite = reponses.shift();
      if (suite === MUET) return new Promise((_, rejeter) => options.signal?.addEventListener("abort", () => rejeter(new DOMException("", "TimeoutError"))));
      if (!suite) throw new Error("appel inattendu");
      if (suite instanceof Error) throw suite;
      return suite;
    }) as typeof fetch,
    quitter,
    adresse: () => "/app/#/appareils/atelier-03",
    attendre: (ms) => {
      attentes.push(ms);
      // Différée d’un tour : la coupure reste observable avant la première interrogation.
      return new Promise((rendre) => setTimeout(rendre, 0));
    },
    limite: () => abandon.signal,
    recharger,
  });
  return { client, appels, attentes, quitter, recharger, abandon };
}

test("redirige_vers_la_connexion_sur_401", async () => {
  const expiree = { "x-pxe-login-required": "1", "x-pxe-session-ended": "idle" };
  const { client, appels, quitter } = banc(texte(401, "Authentication required\n", expiree), texte(401, "Authentication required\n", expiree));

  await expect(client.lire("/admin/notifications")).rejects.toBeInstanceOf(SessionTerminee);
  await expect(client.ecrire("POST", "/admin/api/devices", { mac: "02:00:00:00:00:01" })).rejects.toBeInstanceOf(SessionTerminee);

  expect(quitter).toHaveBeenCalledOnce();
  expect(quitter).toHaveBeenCalledWith("/login?next=%2Fapp%2F%23%2Fappareils%2Fatelier-03&reason=idle");
  expect(appels[0]?.options.headers).toMatchObject({ "X-PXE-Console-Request": "1" });
});

test("une_demande_partie_avec_la_session_remplacee_est_refaite_avec_la_nouvelle", async () => {
  const refus = () => texte(401, "Authentication required\n", { "x-pxe-login-required": "1" });
  const attendues: ((reponse: Response) => void)[] = [];
  const quitter = vi.fn();
  const client = creerClient({
    fetch: (() => new Promise<Response>((rendre) => attendues.push(rendre))) as typeof fetch,
    quitter, adresse: () => "/app/", attendre: async () => {}, limite: () => new AbortController().signal, recharger: vi.fn(),
  });
  const repondre = async (rang: number, reponse: Response) => {
    attendues[rang]?.(reponse);
    await new Promise((rendre) => setTimeout(rendre, 0));
  };

  // Refusée pendant le changement, ou seulement après : dans les deux cas, elle portait l’ancienne session.
  const pendant = client.ecrire("POST", "/admin/session");
  const apres = client.lire("/admin/notifications?app");
  const changement = client.remplacerSession("/admin/api/me/password", {});
  await repondre(0, refus());
  expect(attendues).toHaveLength(3);
  await repondre(2, json(200, { signed_out: false }));
  await expect(changement).resolves.toEqual({ signed_out: false });
  await repondre(1, refus());
  expect(attendues).toHaveLength(5);
  await repondre(3, json(200, { remaining: 600 }));
  await repondre(4, json(200, []));
  await expect(pendant).resolves.toEqual({ remaining: 600 });
  await expect(apres).resolves.toEqual([]);
  expect(quitter).not.toHaveBeenCalled();

  // Avec la nouvelle session, un refus ramène bien à la connexion.
  const ensuite = expect(client.lire("/admin/api/me")).rejects.toBeInstanceOf(SessionTerminee);
  await repondre(5, refus());
  await ensuite;
  expect(quitter).toHaveBeenCalledOnce();
});

test("un_401_sans_demande_de_connexion_reste_une_erreur", async () => {
  const { client, quitter } = banc(texte(401, "Authentik authentication required\n"));
  await expect(client.lire("/admin/api/me")).rejects.toMatchObject({ statut: 401 });
  expect(quitter).not.toHaveBeenCalled();
});

test("reessaie_apres_un_503", async () => {
  const occupe = () => texte(503, "Le serveur est occupé. Réessayez dans un instant.\n");
  const { client, appels, attentes } = banc(occupe(), occupe(), json(200, { username: "admin" }));

  await expect(client.lire("/admin/api/me")).resolves.toEqual({ username: "admin" });
  expect(appels).toHaveLength(3);
  expect(attentes).toEqual([500, 1000]);
});

test("abandonne_apres_trois_503", async () => {
  const occupe = () => texte(503, "Le serveur est occupé. Réessayez dans un instant.\n");
  const { client, appels } = banc(occupe(), occupe(), occupe(), occupe());

  await expect(client.lire("/admin/api/me")).rejects.toMatchObject({ statut: 503, message: "Le serveur est occupé. Réessayez dans un instant." });
  expect(appels).toHaveLength(4);
});

test("ne_rejoue_pas_une_ecriture_apres_un_503", async () => {
  const { client, appels } = banc(texte(503, "Console unavailable\n"));
  await expect(client.ecrire("POST", "/admin/api/devices", {})).rejects.toBeInstanceOf(ErreurApi);
  expect(appels).toHaveLength(1);
});

test("reprend_apres_une_coupure", async () => {
  const coupe = new TypeError("Failed to fetch");
  const { client, appels } = banc(coupe, coupe, texte(502, "Bad Gateway"), json(200, { remaining: 600 }), json(200, []));
  const etats: string[] = [];
  const reprise = new Promise<void>((rendre) => client.surReprise(rendre));
  client.abonner(() => etats.push(client.connexion()));

  await expect(client.lire("/admin/notifications")).rejects.toBeInstanceOf(ErreurCoupure);
  expect(client.connexion()).toBe("coupee");

  await reprise;
  expect(etats).toEqual(["coupee", "ouverte"]);
  expect(appels.map((a) => a.chemin)).toEqual(["/admin/notifications", "/admin/session", "/admin/session", "/admin/session"]);
  await expect(client.lire("/admin/notifications")).resolves.toEqual([]);
});

test("rend_les_erreurs_de_l_api", async () => {
  const { client } = banc(json(409, { error: "disk_changed", message: "Le disque a changé.", field: "disk" }));
  await expect(client.ecrire("POST", "/admin/api/devices/1/install/debian", {})).rejects.toMatchObject({
    statut: 409,
    code: "disk_changed",
    champ: "disk",
    message: "Le disque a changé.",
  });
});

test("un_serveur_muet_est_une_coupure", async () => {
  const { client, appels, abandon } = banc(MUET, json(200, { remaining: 600 }));

  const lecture = client.lire("/admin/notifications");
  expect(appels[0]?.options.signal).toBe(abandon.signal);
  abandon.abort();

  await expect(lecture).rejects.toBeInstanceOf(ErreurCoupure);
  expect(client.connexion()).toBe("coupee");
});

test("n_abandonne_pas_une_ecriture", async () => {
  const { client, appels } = banc(json(200, {}));
  await client.ecrire("POST", "/admin/api/devices", {});
  expect(appels[0]?.options.signal).toBeUndefined();
});

test("une_ecriture_sans_donnee_reste_du_json_pour_l_api", async () => {
  const { client, appels } = banc(json(200, {}), json(200, { remaining: 600 }));

  await client.ecrire("DELETE", "/admin/api/devices/1/pending-command");
  expect(appels[0]?.options.body).toBe("{}");
  expect(appels[0]?.options.headers).toMatchObject({ "Content-Type": "application/json" });

  await client.ecrire("POST", "/admin/session");
  expect(appels[1]?.options.body).toBeUndefined();
  expect(appels[1]?.options.headers).not.toHaveProperty("Content-Type");
});

test("une_reponse_interrompue_est_une_coupure", async () => {
  const interrompue = new Response(new ReadableStream({ start: (flux) => flux.error(new TypeError("network error")) }));
  const { client } = banc(interrompue, json(200, { remaining: 600 }));
  await expect(client.lire("/admin/notifications")).rejects.toBeInstanceOf(ErreurCoupure);
});

test("recharge_la_page_sur_une_redirection", async () => {
  const redirigee = { type: "opaqueredirect", status: 0, ok: false, headers: new Headers(), text: async () => "" } as Response;
  const { client, appels, recharger } = banc(redirigee);

  await expect(client.lire("/admin/session")).rejects.toBeInstanceOf(ErreurApi);
  expect(recharger).toHaveBeenCalledOnce();
  expect(appels[0]?.options.redirect).toBe("manual");
  expect(client.connexion()).toBe("ouverte");
});

test("n_affiche_pas_une_page_html_comme_message", async () => {
  const { client } = banc(texte(403, "<!doctype html><title>Accès réservé</title>", { "content-type": "text/html; charset=utf-8" }));
  await expect(client.lire("/settings/updates/status")).rejects.toMatchObject({ statut: 403, message: "La demande a échoué." });
});
