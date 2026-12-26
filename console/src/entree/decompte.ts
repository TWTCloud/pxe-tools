import { useEffect, useState } from "react";

/** Les secondes à attendre avant de recommencer, et de quoi les fixer. */
export function useDecompte(): [number, (secondes: number) => void] {
  const [reste, setReste] = useState(0);
  // Le décompte suit l’horloge, pas une action : il lui faut une minuterie.
  useEffect(() => {
    if (reste === 0) return;
    const minuterie = setTimeout(() => setReste(reste - 1), 1000);
    return () => clearTimeout(minuterie);
  }, [reste]);
  return [reste, setReste];
}
