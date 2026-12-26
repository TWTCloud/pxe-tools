/** Le champ secret de Kumo parle anglais et se masque en quittant le champ : celui-ci reste un champ ordinaire. */
import { InputGroup } from "@cloudflare/kumo";
import { EyeIcon, EyeSlashIcon } from "@phosphor-icons/react";
import { useState } from "react";

export function ChampSecret({ label, valeur, changer, autoComplete, erreur, aide }: { label: string; valeur: string; changer: (valeur: string) => void; autoComplete: "new-password" | "current-password"; erreur?: string | undefined; aide?: string }) {
  const [visible, setVisible] = useState(false);
  return (
    <InputGroup label={label} {...(erreur ? { error: { message: erreur, match: true as const } } : aide ? { description: aide } : {})}>
      <InputGroup.Input type={visible ? "text" : "password"} value={valeur} onChange={(e) => changer(e.target.value)} autoComplete={autoComplete} autoCapitalize="none" spellCheck={false} {...(erreur ? { "aria-invalid": true } : {})} />
      <InputGroup.Addon align="end">
        <InputGroup.Button type="button" shape="square" className="text-kumo-subtle" icon={visible ? EyeSlashIcon : EyeIcon} aria-label={`${visible ? "Masquer" : "Afficher"} : ${label.toLowerCase()}`} onClick={() => setVisible(!visible)} />
      </InputGroup.Addon>
    </InputGroup>
  );
}
