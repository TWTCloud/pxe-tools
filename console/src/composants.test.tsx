import { Table } from "@cloudflare/kumo";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import { CaseEntete, CaseLigne } from "./composants.tsx";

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
