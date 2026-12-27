import { useEffect, useRef, useState, type Dispatch, type RefObject, type SetStateAction } from "react";
import { alertPcs, disableAlerts, enableAlerts, readInbox, resyncAlerts, type InboxItem } from "./push";
import type { PairedPc } from "./storage";
import type { PcRuntime, RemoteManager } from "./transport";

export function useDeviceAlerts({
  managerRef,
  pcs,
  runtimes,
  setSelectedPcId,
  showToast,
}: {
  managerRef: RefObject<RemoteManager | null>;
  pcs: PairedPc[];
  runtimes: Record<string, PcRuntime>;
  setSelectedPcId: Dispatch<SetStateAction<string | null>>;
  showToast: (text: string, err?: boolean) => void;
}) {
  const [alertsOn, setAlertsOn] = useState<string[]>([]);
  const [alertBusy, setAlertBusy] = useState(false);
  const [inbox, setInbox] = useState<InboxItem[]>([]);
  const alertsSynced = useRef(new Set<string>());

  const pcsRef = useRef(pcs);
  pcsRef.current = pcs;

  useEffect(() => {
    const refreshInbox = () => void readInbox().then(setInbox, () => {});
    refreshInbox();
    void alertPcs().then(setAlertsOn, () => {});
    const onMessage = (e: MessageEvent) => {
      if (e.data?.type === "inbox") refreshInbox();
      if (e.data?.type === "openPc" && typeof e.data.pc === "string") {
        setSelectedPcId((cur) => (pcsRef.current.some((p) => p.pcId === e.data.pc) ? e.data.pc : cur));
        refreshInbox();
      }
    };
    navigator.serviceWorker?.addEventListener("message", onMessage);
    return () => navigator.serviceWorker?.removeEventListener("message", onMessage);
  }, []);

  const toggleAlerts = async (pcId: string, on: boolean) => {
    const mgr = managerRef.current;
    if (!mgr) return;
    setAlertBusy(true);
    try {
      setAlertsOn(on ? await enableAlerts(mgr, pcId) : await disableAlerts(mgr, pcId));
      showToast(on ? "Alerts on for this device" : "Alerts off for this device");
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err), true);
    } finally {
      setAlertBusy(false);
    }
  };

  useEffect(() => {
    const mgr = managerRef.current;
    if (!mgr) return;
    const online = new Set<string>();
    for (const pcId of alertsOn) {
      const rt = runtimes[pcId];
      if (rt?.status !== "online") continue;
      const key = `${pcId}/${rt.pc.deviceId}`;
      online.add(key);
      if (!alertsSynced.current.has(key)) void resyncAlerts(mgr, pcId).then(setAlertsOn, () => {});
    }
    alertsSynced.current = online;
  }, [alertsOn, runtimes]);

  return { alertsOn, setAlertsOn, alertBusy, toggleAlerts, inbox, setInbox };
}
