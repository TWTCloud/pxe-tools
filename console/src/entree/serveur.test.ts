import { afterEach, expect, test, vi } from "vitest";
import { donnerCode, lireAcces, lireConfiguration, Muet, Refus } from "./serveur.ts";

afterEach(() => vi.unstubAllGlobals());

const repondre = (reponse: Response | Error) => {
  const appel = vi.fn((_chemin: string, _options: RequestInit) => (reponse instanceof Error ? Promise.reject(reponse) : Promise.resolve(reponse)));
  vi.stubGlobal("fetch", appel);
  return appel;
};

test("le_code_part_en_json_et_jamais_dans_l_adresse", async () => {
  const appel = repondre(Response.json({ next: "/init/admin" }));
  expect(await donnerCode("4821-0673")).toEqual({ next: "/init/admin" });
  const [chemin, options] = appel.mock.calls[0]!;
  expect(chemin).toBe("/init/api/code");
  expect(options).toMatchObject({ method: "POST", body: '{"code":"4821-0673"}', headers: { "Content-Type": "application/json", "X-PXE-Console-Request": "1" } });
});

test("un_refus_garde_sa_raison_et_son_attente", async () => {
  repondre(Response.json({ error: "rate_limited", message: "Patientez." }, { status: 429, headers: { "Retry-After": "24" } }));
  const refus = await donnerCode("0000-0000").catch((e: unknown) => e);
  expect(refus).toBeInstanceOf(Refus);
  expect(refus).toMatchObject({ statut: 429, code: "rate_limited", message: "Patientez.", attente: 24 });
});

test("un_serveur_muet_n_est_pas_un_refus", async () => {
  repondre(new TypeError("Failed to fetch"));
  await expect(lireAcces()).rejects.toBeInstanceOf(Muet);
  repondre(new Response("<html>", { status: 502 }));
  await expect(lireAcces()).rejects.toBeInstanceOf(Muet);
  repondre(new Response("<html>", { status: 200 }));
  await expect(lireAcces()).rejects.toMatchObject({ message: "Le serveur a renvoyé une réponse illisible." });
});

test("une_session_finie_ou_une_etape_close_change_de_page", async () => {
  const assign = vi.fn();
  vi.stubGlobal("window", { location: { pathname: "/init/network", assign } });
  const rendu = vi.fn();
  for (const [statut, code] of [[401, "login_required"], [409, "closed"]] as const) {
    repondre(Response.json({ error: code, message: "…" }, { status: statut }));
    void lireConfiguration().then(rendu, rendu);
  }
  await vi.waitFor(() => expect(assign).toHaveBeenCalledTimes(2));
  expect(assign.mock.calls.flat().sort()).toEqual(["/init", "/login?next=%2Finit%2Fnetwork"]);
  expect(rendu).not.toHaveBeenCalled();
});
