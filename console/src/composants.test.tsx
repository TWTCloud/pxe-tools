import { Table } from "@cloudflare/kumo";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import { familleImage } from "./api/systemes-prets.ts";
import { CaseEntete, CaseLigne, Copiable, LogoFamille } from "./composants.tsx";
import { famille } from "./systemes.ts";

test("Oracle Linux a une identité propre et une icône générique", () => {
  const id = familleImage("oracle");
  expect(id).toBe("oracle");
  expect(famille(id)).toMatchObject({ nom: "Oracle Linux", uefi: true });
  const html = renderToStaticMarkup(<LogoFamille id={id} />);
  expect(html).toContain("<svg");
  expect(html).not.toContain("<img");
});

test("copiable_ne_selectionne_que_la_valeur", () => {
  const html = renderToStaticMarkup(<Copiable valeur="10.0.0.12" />);
  // Dans le bouton `select-all`, le « Copié » annoncé partirait avec la valeur.
  expect(html.slice(html.indexOf("<button"), html.indexOf("</button>"))).not.toContain("aria-live");
  expect(html).toContain("aria-live");
  // Seule la valeur est sélectionnable : ni la marque ni le bouton qui l’entoure.
  expect(html).toContain('<span data-valeur="true" class="select-all">10.0.0.12</span>');
  expect(html.match(/select-all/g)).toHaveLength(1);
});

test("cases_annoncees_en_francais", () => {
  const html = renderToStaticMarkup(
    <Table>
      <Table.Header>
        <Table.Row>
          <CaseEntete checked={false} />
        </Table.Row>
      </Table.Header>
      <Table.Body>
        <Table.Row>
          <CaseLigne libelle="Sélectionner atelier-01" checked={false} />
        </Table.Row>
      </Table.Body>
    </Table>,
  );
  expect(html).toContain('aria-label="Tout sélectionner"');
  expect(html).toContain('aria-label="Sélectionner atelier-01"');
  expect(html).not.toContain("Select ");
});
