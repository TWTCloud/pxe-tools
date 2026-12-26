// SPDX-License-Identifier: LGPL-3.0-only
/** Compte les essais réellement exécutés dans chaque navigateur, et refuse une suite qui en ignore. */
import { appendFileSync } from "node:fs";
import type { FullConfig, FullResult, Reporter, Suite } from "@playwright/test/reporter";

export default class Bilan implements Reporter {
  private suite: Suite | undefined;

  onBegin(_configuration: FullConfig, suite: Suite) {
    this.suite = suite;
  }

  async onEnd(resultat: FullResult) {
    const lignes = (this.suite?.suites ?? []).map((projet) => {
      const essais = projet.allTests();
      const connus = essais.filter((e) => e.expectedStatus === "failed" && e.outcome() === "expected").length;
      const ignores = essais.filter((e) => e.outcome() === "skipped").length;
      const echecs = essais.filter((e) => e.outcome() === "unexpected").length;
      return { navigateur: projet.title, executes: essais.length - ignores, echecs, connus, ignores };
    });
    const texte = [
      "| Navigateur | Essais exécutés | En échec | Défauts connus | Ignorés |",
      "| --- | --- | --- | --- | --- |",
      ...lignes.map((l) => `| ${l.navigateur} | ${l.executes} | ${l.echecs} | ${l.connus} | ${l.ignores} |`),
      "",
      `Durée des essais : ${Math.round(resultat.duration / 1000)} s.`,
    ].join("\n");
    console.log(`\n${texte}\n`);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${texte}\n`);
    return lignes.some((l) => l.ignores > 0) ? { status: "failed" as const } : undefined;
  }
}
