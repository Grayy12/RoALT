import { useEffect, useRef, type RefObject } from "react";
import { confirmPairedPc, fallBackStalePairings, type PairedPc } from "./storage";
import type { PcRuntime, RemoteManager } from "./transport";

export function useRepairedPcs({
  managerRef,
  loaded,
  pcs,
  runtimes,
  setPcs,
}: {
  managerRef: RefObject<RemoteManager | null>;
  loaded: boolean;
  pcs: PairedPc[];
  runtimes: Record<string, PcRuntime>;
  setPcs: (pcs: PairedPc[]) => void;
}) {
  const confirming = useRef(new Set<string>());

  useEffect(() => {
    for (const pc of pcs) {
      const rt = runtimes[pc.pcId];
      if (!pc.previous || rt?.status !== "online") continue;
      const key = `${pc.pcId}/${rt.pc.deviceId}`;
      if (confirming.current.has(key)) continue;
      confirming.current.add(key);
      void confirmPairedPc(pc.pcId, rt.pc.deviceId)
        .then((next) => {
          setPcs(next);
          managerRef.current?.setPcs(next);
        })
        .catch((err: unknown) => console.warn("remote: could not save the confirmed pairing", err))
        .finally(() => confirming.current.delete(key));
    }
  }, [pcs, runtimes]);

  useEffect(() => {
    if (!loaded) return;
    const settle = () =>
      void fallBackStalePairings(Date.now()).then(
        (next) => {
          if (!next) return;
          setPcs(next);
          managerRef.current?.setPcs(next);
        },
        (err: unknown) => console.warn("remote: could not switch an unconfirmed pairing", err),
      );
    const timer = window.setInterval(settle, 60_000);
    return () => window.clearInterval(timer);
  }, [loaded]);
}
