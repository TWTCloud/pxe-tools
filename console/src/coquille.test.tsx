import { renderToStaticMarkup } from "react-dom/server";
import { expect, test, vi } from "vitest";
import moi from "../contract/me.json";
import type { Moi } from "./api/types.ts";
import { LiensCompte } from "./coquille.tsx";

// Un lien de menu ne se rend pas hors de son menu : ce remplaçant écrit ce que chaque lien demande au menu.
vi.mock("@cloudflare/kumo", async (reel) => {
  const kumo = await reel<typeof import("@cloudflare/kumo")>();
  const LinkItem = ({ href, closeOnClick = false }: { href: string; closeOnClick?: boolean }) => <a href={href} data-ferme={closeOnClick} />;
  return { ...kumo, DropdownMenu: { ...kumo.DropdownMenu, LinkItem } };
});

test("les_liens_du_menu_mon_compte_le_ferment", () => {
  expect(renderToStaticMarkup(<LiensCompte moi={moi as Moi} />)).toBe('<a href="#/compte" data-ferme="true"></a><a href="#/compte/jetons" data-ferme="true"></a>');
});
