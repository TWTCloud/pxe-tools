// SPDX-License-Identifier: LGPL-3.0-only
/**
 * Démarre le vrai serveur Rust, console activée, sur une base jetable remplie par `tools/ui-audit/seed.py`.
 * Tout vit dans un dossier temporaire et n’écoute que sur la boucle locale ; aucun service n’exécute les
 * opérations demandées : un effacement ou une installation reste une ligne dans la base.
 */
import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { request, type APIRequestContext, type APIResponse } from "@playwright/test";

const DEPOT = resolve(import.meta.dirname, "../../..");
export const CODE = "31826574";
export const COMPTE = "operateur-essai";

export type Session = Awaited<ReturnType<APIRequestContext["storageState"]>>;

export interface Serveur {
  origine: string;
  session: Session;
  /** L’en-tête `Cookie` de la session, pour le relais HTTP. */
  cookie: string;
  api: APIRequestContext;
  /** Écrit dans la base ce qu’un appareil ou le service de traitement y écrirait. */
  base: <T>(agir: (base: DatabaseSync) => T) => T;
  fermer: () => Promise<void>;
}

// Sous les ports que le système donne aux connexions sortantes, et une plage par worker : un port trouvé libre le reste
// jusqu’au démarrage du serveur.
let prochainPort = 20_000 + Number(process.env.TEST_PARALLEL_INDEX ?? 0) * 200;

async function portLibre(): Promise<number> {
  const port = prochainPort++;
  const ecoute = createServer();
  const libre = await new Promise<boolean>((rendre) => ecoute.once("error", () => rendre(false)).listen(port, "127.0.0.1", () => rendre(true)));
  if (!libre) return portLibre();
  await new Promise((fini) => ecoute.close(fini));
  return port;
}

const lireTexte = (html: string) =>
  html.replace(/&#(\d+);/g, (_, code: string) => String.fromCodePoint(Number(code))).replace(/&#x([0-9a-f]+);/gi, (_, code: string) => String.fromCodePoint(Number.parseInt(code, 16)))
    .replaceAll("&quot;", '"').replaceAll("&apos;", "'").replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&amp;", "&");

function champCache(html: string, nom: string): string {
  const trouve = new RegExp(`name="${nom}" value="([^"]*)"`).exec(html)?.[1];
  if (trouve === undefined) throw new Error(`Champ « ${nom} » absent de l’assistant de configuration.`);
  return lireTexte(trouve);
}

/** Les écrans de l’assistant de premier démarrage, sans navigateur : le serveur reste seul juge de chaque étape. */
async function configurer(api: APIRequestContext) {
  const etape = async (chemin: string, form: Record<string, string>) => {
    const reponse: APIResponse = await api.post(chemin, { form, maxRedirects: 0 });
    if (reponse.status() !== 303) throw new Error(`${chemin} a répondu ${reponse.status()} : ${(await reponse.text()).slice(0, 2000)}`);
  };
  const motDePasse = randomBytes(18).toString("base64url");
  await etape("/init/code", { code: CODE });
  await etape("/init/admin", { username: COMPTE, password: motDePasse, password_confirm: motDePasse });
  await etape("/init/network", { role: "console" });
  await etape("/init/options", { skip_options: "yes" });
  const revue = await (await api.get("/init/done")).text();
  await etape("/init/complete", { plan: champCache(revue, "plan"), options: champCache(revue, "options"), confirmation: "yes" });
}

/** `configure: false` laisse le serveur à son premier démarrage, avant le code de configuration. */
export async function demarrer({ vide = false, configure = true } = {}): Promise<Serveur> {
  const binaire = process.env.E2E_SERVEUR ?? join(DEPOT, "server/target/debug/pxe-tools-server");
  if (!existsSync(binaire)) throw new Error(`Serveur absent : ${binaire}. Voir console/e2e/README.md.`);
  const racine = realpathSync(mkdtempSync(join(tmpdir(), "pxe-e2e-")));
  const dossier = (nom: string) => {
    mkdirSync(join(racine, nom), { mode: 0o700 });
    return join(racine, nom);
  };
  const donnees = join(racine, "donnees");
  execFileSync("python3", [join(DEPOT, "tools/ui-audit/seed.py"), donnees, ...(vide ? ["--empty"] : [])], { stdio: ["ignore", "ignore", "inherit"] });
  const secrets = dossier("secrets");
  writeFileSync(join(secrets, "setup-code"), `${CODE}\n`);
  writeFileSync(join(racine, "master.key"), randomBytes(32), { mode: 0o600 });
  execFileSync("openssl", ["req", "-x509", "-nodes", "-newkey", "rsa:2048", "-days", "1", "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1",
    "-keyout", join(secrets, "key.pem"), "-out", join(secrets, "cert.pem")], { stdio: "ignore" });

  const [http, https] = [await portLibre(), await portLibre()];
  const cheminBase = join(donnees, "pxe-tools.sqlite");
  const cheminJournal = join(racine, "serveur.log");
  const journal = openSync(cheminJournal, "w");
  const processus = spawn(binaire, ["--serve-guided", join(donnees, "db.conf")], {
    stdio: ["ignore", journal, journal],
    env: {
      PATH: "/usr/sbin:/usr/bin:/sbin:/bin",
      TZ: "UTC",
      AUTH_MODE: "local",
      PXE_TOOLS_CONSOLE_APP: "1",
      CREDENTIALS_DIRECTORY: secrets,
      HTTP_ROOT: join(donnees, "http"),
      TFTP_ROOT: dossier("tftp"),
      PXE_DB_DRIVER: "sqlite",
      PXE_DB_PATH: cheminBase,
      PXE_SETUP_DATA_ROOT: donnees,
      PXE_ADMIN_BIND: "127.0.0.1",
      PXE_HTTP_PORT: String(http),
      PXE_HTTPS_PORT: String(https),
      PXE_TLS_IMPORT_DIR: dossier("tls-import"),
      PXE_SESSION_DIR: dossier("sessions"),
      PXE_MASTER_KEY_PATH: join(racine, "master.key"),
      PXE_VAULT_UNLOCK_DIR: dossier("vault"),
      ANSIBLE_WORKDIR: dossier("playbooks"),
    },
  });
  closeSync(journal);
  const origine = `https://127.0.0.1:${https}`;
  const api = await request.newContext({ baseURL: origine, ignoreHTTPSErrors: true, extraHTTPHeaders: { Origin: origine, "X-PXE-Console-Request": "1" } });
  const fermer = async () => {
    await api.dispose();
    if (processus.exitCode === null && processus.signalCode === null) {
      const fini = new Promise((rendre) => processus.once("exit", rendre));
      processus.kill("SIGKILL");
      await fini;
    }
    rmSync(racine, { recursive: true, force: true });
  };

  try {
    for (let essai = 0; ; essai += 1) {
      if (await api.get("/healthz").then((r) => r.ok(), () => false)) break;
      if (essai === 100 || processus.exitCode !== null) throw new Error("Le serveur n’a pas démarré.");
      await new Promise((rendre) => setTimeout(rendre, 100));
    }
    if (configure) await configurer(api);
    const page = await api.get(configure ? "/app/" : "/init/code");
    if (page.headers()["content-type"] !== "text/html; charset=utf-8" || !(await page.text()).includes('id="root"'))
      throw new Error("Le serveur ne sert pas la console : construisez console/dist avant de le compiler.");
  } catch (erreur) {
    const trace = readFileSync(cheminJournal, "utf8");
    await fermer();
    throw new Error(`${erreur instanceof Error ? erreur.message : erreur}\n${trace}`);
  }

  const base: Serveur["base"] = (agir) => {
    const connexion = new DatabaseSync(cheminBase, { timeout: 5000 });
    try {
      return agir(connexion);
    } finally {
      connexion.close();
    }
  };
  // Le serveur est déjà lié à la boucle locale : le réglage ne sert plus qu’à permettre de programmer une installation.
  if (configure) base((b) => b.exec("UPDATE settings SET value='on' WHERE key='pxe_enabled'"));
  const session = await api.storageState();
  return { origine, session, cookie: session.cookies.map((c) => `${c.name}=${c.value}`).join("; "), api, base, fermer };
}
