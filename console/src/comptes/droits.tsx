/** Les droits du moteur, rangés par sujet, pour un compte, un groupe du fournisseur ou un jeton. */
import { Checkbox } from "@cloudflare/kumo";
import type { DroitConnu } from "../api/types.ts";

const LOTS: [string, string[]][] = [
  ["Appareils", ["devices.read", "devices.write", "devices.delete", "devices.power"]],
  ["Installations et disques", ["deployments.write", "disks.diagnose", "disks.wipe", "ansible.run"]],
  ["Serveurs distants", ["remote_hosts.read", "remote_hosts.write"]],
  ["Applications", ["applications.read", "applications.write", "applications.access"]],
  ["Activité", ["activity.read", "activity.close", "jobs.read", "logs.read"]],
  ["Systèmes et modèles", ["presets.read", "presets.write", "images.read", "images.write"]],
  ["Réglages", ["settings.read", "settings.write"]],
];

/** Un droit que ces lots ne connaissent pas encore reste visible, sous « Autres ». */
export function lots(droits: DroitConnu[]) {
  const connus = LOTS.flatMap(([, cles]) => cles);
  const autres: [string, string[]] = ["Autres", droits.filter((d) => !connus.includes(d.key)).map((d) => d.key)];
  return [...LOTS, autres]
    .map(([titre, cles]) => ({ titre, droits: droits.filter((d) => cles.includes(d.key)) }))
    .filter((lot) => lot.droits.length > 0);
}

export function ChoixDroits({ droits, choisis, changer }: { droits: DroitConnu[]; choisis: string[]; changer: (choisis: string[]) => void }) {
  return (
    <div className="flex flex-col gap-4">
      {lots(droits).map((lot) => {
        const cles = lot.droits.map((d) => d.key);
        return (
          <Checkbox.Group key={lot.titre} legend={lot.titre} value={choisis.filter((c) => cles.includes(c))} allValues={cles} onValueChange={(v) => changer([...choisis.filter((c) => !cles.includes(c)), ...v])}>
            {lot.droits.map((d) => <Checkbox.Item key={d.key} value={d.key} label={d.label} />)}
          </Checkbox.Group>
        );
      })}
    </div>
  );
}

export const libelles = (droits: DroitConnu[], cles: string[]): string =>
  cles.map((cle) => droits.find((d) => d.key === cle)?.label ?? cle).join(", ");
