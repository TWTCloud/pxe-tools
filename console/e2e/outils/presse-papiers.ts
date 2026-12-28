// SPDX-License-Identifier: LGPL-3.0-only
import { expect, type Page } from "@playwright/test";

/** Colle comme une personne le ferait : lire le presse-papiers par script demande un droit que Firefox et WebKit n’ont pas. */
export async function colle(page: Page): Promise<string> {
  await page.keyboard.press("Control+k");
  const champ = page.getByRole("combobox", { name: "Recherche rapide" });
  await expect(champ).toBeFocused();
  await page.keyboard.press("ControlOrMeta+v");
  const valeur = await champ.inputValue();
  await page.keyboard.press("Escape");
  await expect(champ).toBeHidden();
  return valeur;
}
