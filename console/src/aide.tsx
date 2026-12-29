import { LayerDialog } from "@cloudflare/kumo";
import { Touche } from "./composants.tsx";

export const TOUCHES_MARQUES = [
  { marque: "Dell", touche: "F12" },
  { marque: "HP", touche: "F9" },
  { marque: "Lenovo", touche: "F12" },
  { marque: "ASUS", touche: "F8" },
  { marque: "Supermicro", touche: "F11" },
];

export function TouchesMarques() {
  return (
    <ul className="m-0 grid list-none grid-cols-2 gap-x-6 gap-y-2 p-0 text-sm sm:grid-cols-3">
      {TOUCHES_MARQUES.map((t) => (
        <li key={t.marque} className="flex items-center justify-between gap-2">
          <span className="text-kumo-subtle">{t.marque}</span>
          <Touche>{t.touche}</Touche>
        </li>
      ))}
    </ul>
  );
}

export function AideDemarrage({ ouvert, fermer }: { ouvert: boolean; fermer: () => void }) {
  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Démarrer un appareil par le réseau</LayerDialog.Title>
        <LayerDialog.Description>
          Au lieu de lire son disque, l’appareil demande à TWT Deploy quoi faire. C’est ce qu’on appelle le démarrage PXE.
        </LayerDialog.Description>
        <LayerDialog.Body>
          <ol className="m-0 flex list-none flex-col gap-4 p-0 text-base text-kumo-default">
            <Etape numero={1}>Branchez l’appareil avec un câble réseau, sur le même réseau que ce serveur. Le Wi-Fi ne convient pas.</Etape>
            <Etape numero={2}>
              Allumez-le en appuyant plusieurs fois sur la touche du menu de démarrage.
              <div className="mt-3 rounded-lg p-3 ring ring-kumo-hairline">
                <TouchesMarques />
              </div>
            </Etape>
            <Etape numero={3}>
              Choisissez la ligne qui parle de réseau : « Network Boot », « PXE » ou « LAN ». L’appareil apparaît ici en une à deux minutes.
            </Etape>
          </ol>
        </LayerDialog.Body>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}

function Etape({ numero, children }: { numero: number; children: React.ReactNode }) {
  return (
    <li className="flex gap-3">
      <span className="chiffres mt-px inline-flex size-6 shrink-0 items-center justify-center rounded-full text-xs font-medium text-kumo-subtle ring ring-kumo-line">{numero}</span>
      <div className="min-w-0 flex-1 text-pretty">{children}</div>
    </li>
  );
}

const RACCOURCIS = [
  { action: "Recherche rapide", touches: ["⌘", "K"] },
  { action: "Réduire ou ouvrir le menu", touches: ["⌘", "B"] },
  { action: "Fermer une fenêtre", touches: ["Échap"] },
];

export function AideRaccourcis({ ouvert, fermer }: { ouvert: boolean; fermer: () => void }) {
  return (
    <LayerDialog.Root open={ouvert} onOpenChange={(o) => !o && fermer()}>
      <LayerDialog.Content closeLabel="Fermer">
        <LayerDialog.Title>Raccourcis clavier</LayerDialog.Title>
        <LayerDialog.Description>Sous Windows et Linux, remplacez ⌘ par Ctrl.</LayerDialog.Description>
        <LayerDialog.Body>
          <ul className="m-0 flex list-none flex-col p-0">
            {RACCOURCIS.map((r) => (
              <li key={r.action} className="flex items-center justify-between gap-4 border-b border-kumo-hairline py-2.5 text-base last:border-0">
                {r.action}
                <span className="flex gap-1">
                  {r.touches.map((t) => (
                    <Touche key={t}>{t}</Touche>
                  ))}
                </span>
              </li>
            ))}
          </ul>
        </LayerDialog.Body>
      </LayerDialog.Content>
    </LayerDialog.Root>
  );
}
