import { renderToStaticMarkup } from "react-dom/server";
import { expect, test, vi } from "vitest";
import moi from "../contract/me.json";
import type { Moi } from "./api/types.ts";
import { LiensCompte, PiedDePage } from "./coquille.tsx";
import { Cadrage } from "./entree/cadrage.tsx";

// Un lien de menu ne se rend pas hors de son menu : ce remplaçant écrit ce que chaque lien demande au menu.
vi.mock("@cloudflare/kumo", async (reel) => {
  const kumo = await reel<typeof import("@cloudflare/kumo")>();
  const LinkItem = ({ href, closeOnClick = false }: { href: string; closeOnClick?: boolean }) => <a href={href} data-ferme={closeOnClick} />;
  return { ...kumo, DropdownMenu: { ...kumo.DropdownMenu, LinkItem } };
});

test("les_liens_du_menu_mon_compte_le_ferment", () => {
  expect(renderToStaticMarkup(<LiensCompte moi={moi as Moi} />)).toBe('<a href="#/compte" data-ferme="true"></a><a href="#/compte/jetons" data-ferme="true"></a>');
});

test("la_console_et_les_parcours_d_entree_portent_la_mention", () => {
  const mention = 'href="https://www.twtcloud.com" target="_blank" rel="noopener noreferrer">Propulsé par TWT Cloud</a>';
  const pied = renderToStaticMarkup(<PiedDePage version="0.1.0 bêta 71" code="https://example.test/source" />);
  expect(pied).toContain('href="https://example.test/source" target="_blank" rel="noopener noreferrer">Code source</a>');
  expect(pied).toContain("TWT Deploy 0.1.0 bêta 71");
  expect(pied).toContain(mention);
  expect(renderToStaticMarkup(<Cadrage titre="Connexion">…</Cadrage>)).toContain(mention);
});
