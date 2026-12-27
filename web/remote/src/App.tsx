import { useEffect, useMemo, useRef, useState } from "react";
import { ClientsView } from "./components/ClientsView";
import { FleetView } from "./components/FleetView";
import { HistoryView } from "./components/HistoryView";
import { InboxSheet } from "./components/InboxSheet";
import { LaunchView } from "./components/LaunchView";
import { MonitorView } from "./components/MonitorView";
import { PairView } from "./components/PairView";
import { PcBoundary } from "./components/PcBoundary";
import { PcNotices } from "./components/PcNotices";
import { PcPill } from "./components/PcPill";
import { PcStatusCard } from "./components/PcStatusCard";
import { BottomTabs, TopTabs, type Tab } from "./components/ViewTabs";
import { fleetOf, isActive } from "./fleet";
import { clearInbox, disableAlerts, readInbox } from "./push";
import { loadPairedPcs, removePairedPc, upsertPairedPc, type PairedPc } from "./storage";
import { has, isFree, RemoteManager, type PcRuntime, type RelayIssue } from "./transport";
import { useDeviceAlerts } from "./useDeviceAlerts";
import { useRepairedPcs } from "./useRepairedPcs";
import { nameKey } from "./validate";

const ALL_PCS = "all";

const RELAY_ISSUE_TEXT: Record<string, string> = {
  frame_too_large: "A message was too large for the relay and was dropped.",
  rate_limited: "The relay is slowing this browser down. Wait a moment before trying again.",
  bad_version: "The relay dropped a message it could not read. Reload this page.",
};

type QrHash = { pairId: string; secretB64: string };

function readAndScrubQrHash(): QrHash | null {
  const m = (window.location.hash || "").match(/^#pair=([a-zA-Z0-9_-]+)\.([a-zA-Z0-9_-]+)/);
  if (!m) return null;
  window.history.replaceState(null, "", window.location.pathname + window.location.search);
  return { pairId: m[1], secretB64: m[2] };
}

export function App() {
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [loadTry, setLoadTry] = useState(0);
  const [pcs, setPcs] = useState<PairedPc[]>([]);
  const [selectedPcId, setSelectedPcId] = useState<string | null>(null);
  const [pairingMode, setPairingMode] = useState(false);
  const [qrHash, setQrHash] = useState<QrHash | null>(() => readAndScrubQrHash());
  const [tab, setTab] = useState<Tab>("clients");
  const [runtimes, setRuntimes] = useState<Record<string, PcRuntime>>({});
  const [toastMsg, setToastMsg] = useState<{ text: string; err: boolean } | null>(null);
  const [upgradeRequired, setUpgradeRequired] = useState(false);
  const [inboxOpen, setInboxOpen] = useState(false);
  const managerRef = useRef<RemoteManager | null>(null);

  const showToast = (text: string, err = false) => {
    setToastMsg({ text, err });
    window.setTimeout(() => setToastMsg((cur) => (cur?.text === text ? null : cur)), 3500);
  };

  useEffect(() => {
    let alive = true;
    setLoadError(null);
    loadPairedPcs().then(
      (savedPcs) => {
        if (!alive) return;
        setLoaded(true);
        setPcs(savedPcs);
        const params = new URLSearchParams(window.location.search);
        const wanted = savedPcs.find((p) => p.pcId === params.get("pc"));
        if (params.has("pc")) {
          params.delete("pc");
          window.history.replaceState(null, "", window.location.pathname + (params.size ? `?${params}` : ""));
        }
        const mgr = new RemoteManager();
        managerRef.current = mgr;
        const first = wanted ?? savedPcs[0];
        if (first) {
          setSelectedPcId(first.pcId);
          mgr.watch(first.pcId);
        }
        let shownIssue: RelayIssue | null = null;
        mgr.subscribe(() => {
          setRuntimes(mgr.getRuntimes());
          setUpgradeRequired(mgr.isUpgradeRequired());
          const issue = mgr.getRelayIssue();
          if (issue && issue !== shownIssue) {
            shownIssue = issue;
            showToast(RELAY_ISSUE_TEXT[issue.code] ?? issue.code, true);
          }
        });
        mgr.setPcs(savedPcs);
      },
      (err: unknown) => {
        if (alive) setLoadError(err instanceof Error ? err.message : String(err));
      },
    );
    return () => {
      alive = false;
      managerRef.current?.destroy();
    };
  }, [loadTry]);

  const { alertsOn, setAlertsOn, alertBusy, toggleAlerts, inbox, setInbox } = useDeviceAlerts({
    managerRef,
    pcs,
    runtimes,
    setSelectedPcId,
    showToast,
  });
  useRepairedPcs({ managerRef, loaded, pcs, runtimes, setPcs });

  const handlePaired = async (pc: PairedPc) => {
    const next = await upsertPairedPc(pc);
    setPcs(next);
    setSelectedPcId(pc.pcId);
    setQrHash(null);
    setPairingMode(false);
    managerRef.current?.setPcs(next);
    showToast(`Paired with ${pc.pcName}`);
  };

  const handleForgetPc = async (pcId: string) => {
    if (alertsOn.includes(pcId)) {
      const mgr = runtimes[pcId]?.status === "online" ? managerRef.current : null;
      await disableAlerts(mgr, pcId)
        .catch(() => disableAlerts(null, pcId))
        .then(setAlertsOn, () => {});
    }
    const next = await removePairedPc(pcId);
    setPcs(next);
    managerRef.current?.setPcs(next);
    if (selectedPcId === pcId) setSelectedPcId(next[0]?.pcId ?? null);
    showToast("Removed paired PC from this browser");
  };

  const showFleet = selectedPcId === ALL_PCS && pcs.length > 1;
  const activePcId = selectedPcId === ALL_PCS ? (showFleet ? null : (pcs[0]?.pcId ?? null)) : selectedPcId;
  const activeRt = activePcId ? (runtimes[activePcId] ?? null) : null;
  const tabs: Tab[] = [
    "clients",
    "launch",
    "monitor",
    ...(has(activeRt ?? undefined, "history") ? (["history"] as const) : []),
  ];
  const shownTab = tabs.includes(tab) ? tab : "clients";
  const historyNeedsPlus = isFree(activeRt ?? undefined);

  const nameClash = useMemo(() => {
    const owners = new Map<string, Set<string>>();
    for (const pc of pcs) {
      for (const name of [pc.pcName, runtimes[pc.pcId]?.snapshot?.pcName]) {
        if (!name) continue;
        const k = nameKey(name);
        owners.set(k, (owners.get(k) ?? new Set()).add(pc.pcId));
      }
    }
    const out = new Set<string>();
    for (const ids of owners.values()) if (ids.size > 1) for (const id of ids) out.add(id);
    return out;
  }, [pcs, runtimes]);

  const totalRunning = useMemo(() => {
    let sum = 0;
    for (const rt of Object.values(runtimes)) {
      if (rt.status === "online" && rt.snapshot) {
        sum += rt.snapshot.instances.filter(isActive).length;
      }
    }
    return sum;
  }, [runtimes]);

  if (loadError) {
    return (
      <div className="flex min-h-screen flex-col items-center justify-center gap-3 px-6 text-center text-sm">
        <div className="font-semibold text-red-300">Could not open this browser's encrypted storage</div>
        <p className="max-w-md text-zinc-400">
          {loadError} Private windows and blocked site data can stop it too; this dashboard needs site storage to keep
          your paired PCs.
        </p>
        <button
          type="button"
          onClick={() => setLoadTry((n) => n + 1)}
          className="rounded-lg bg-lime-400 px-4 py-1.5 text-xs font-semibold text-zinc-950"
        >
          Try again
        </button>
      </div>
    );
  }

  if (!loaded) {
    return (
      <div className="flex min-h-screen items-center justify-center text-sm text-zinc-400">
        Initializing encrypted storage…
      </div>
    );
  }

  if (qrHash || pairingMode || pcs.length === 0) {
    return (
      <PairView
        qrHash={qrHash}
        pairedPcs={pcs}
        canCancel={pcs.length > 0 || !!qrHash}
        onCancel={() => {
          setQrHash(null);
          setPairingMode(false);
        }}
        onPaired={handlePaired}
      />
    );
  }

  return (
    <div className="min-h-screen bg-[#0b0d10] pb-20 sm:pb-8">
      <header className="sticky top-0 z-30 border-b border-white/10 bg-[#0b0d10]/90 backdrop-blur-md">
        <div className="mx-auto flex max-w-6xl flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div className="flex items-center gap-2.5">
            <img src="/icon.svg" alt="RoALT" className="h-8 w-8 rounded-lg" />
            <div>
              <div className="flex items-center gap-2 text-sm font-bold tracking-tight text-white">
                <span>RoALT Remote</span>
                <span className="rounded-full bg-white/10 px-2 py-0.5 font-mono text-[10px] font-normal text-zinc-300">
                  E2EE · {totalRunning} active
                </span>
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {pcs.length > 1 && (
              <button
                type="button"
                onClick={() => setSelectedPcId(ALL_PCS)}
                className={`rounded-full border px-3 py-1.5 text-xs font-medium transition ${
                  showFleet
                    ? "border-lime-400/50 bg-lime-400/15 text-white"
                    : "border-white/10 bg-white/5 text-zinc-300 hover:bg-white/10"
                }`}
              >
                All PCs
              </button>
            )}
            {pcs.map((pc) => (
              <PcPill
                key={pc.pcId}
                pc={pc}
                rt={runtimes[pc.pcId]}
                selected={pc.pcId === activePcId}
                sameName={nameClash.has(pc.pcId)}
                onSelect={() => setSelectedPcId(pc.pcId)}
              />
            ))}
            <button
              type="button"
              onClick={() => {
                setInboxOpen(true);
                void readInbox().then(setInbox, () => {});
              }}
              className="rounded-full border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-zinc-300 hover:bg-white/10"
            >
              Inbox
              {inbox.length > 0 && <span className="ml-1 font-mono text-[10px] text-lime-300">{inbox.length}</span>}
            </button>
            <button
              type="button"
              onClick={() => setPairingMode(true)}
              className="rounded-full border border-dashed border-white/20 px-3 py-1.5 text-xs text-zinc-300 hover:border-lime-400/50 hover:text-white"
            >
              + Pair PC
            </button>
          </div>
        </div>

        {activeRt?.status === "online" && activeRt.snapshot && (
          <TopTabs
            rt={activeRt}
            tabs={tabs}
            shownTab={shownTab}
            historyNeedsPlus={historyNeedsPlus}
            onTab={setTab}
            onForget={() => void handleForgetPc(activeRt.pc.pcId)}
          />
        )}
      </header>

      <main className="mx-auto max-w-6xl px-4 py-4">
        {upgradeRequired && (
          <div className="mb-4 flex flex-wrap items-center justify-between gap-2 rounded-xl border border-amber-400/30 bg-amber-400/10 px-4 py-2.5 text-xs text-amber-200">
            <span>
              <strong>This dashboard is out of date.</strong> Reload the page to update it.
            </span>
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="rounded-lg bg-amber-400 px-3 py-1 font-semibold text-zinc-950"
            >
              Reload
            </button>
          </div>
        )}
        {showFleet && managerRef.current && (
          <FleetView
            fleet={fleetOf(pcs, runtimes)}
            manager={managerRef.current}
            onOpen={setSelectedPcId}
            onToast={showToast}
          />
        )}
        {!activeRt ? null : activeRt.status !== "online" || !activeRt.snapshot ? (
          <PcStatusCard
            rt={activeRt}
            onForget={() => void handleForgetPc(activeRt.pc.pcId)}
            onWatch={() => managerRef.current?.watch(activeRt.pc.pcId)}
          />
        ) : (
          <PcBoundary
            key={activeRt.pc.pcId}
            pcName={activeRt.pc.pcName}
            onForget={() => void handleForgetPc(activeRt.pc.pcId)}
          >
            <div className="space-y-4">
              <PcNotices
                rt={activeRt}
                alertsOn={alertsOn.includes(activeRt.pc.pcId)}
                alertsBusy={alertBusy}
                onAlertsChange={(on) => void toggleAlerts(activeRt.pc.pcId, on)}
              />

              {shownTab === "clients" && (
                <ClientsView key={activeRt.pc.pcId} rt={activeRt} manager={managerRef.current!} onToast={showToast} />
              )}
              {shownTab === "launch" && (
                <LaunchView key={activeRt.pc.pcId} rt={activeRt} manager={managerRef.current!} onToast={showToast} />
              )}
              {shownTab === "monitor" && (
                <MonitorView key={activeRt.pc.pcId} rt={activeRt} manager={managerRef.current!} onToast={showToast} />
              )}
              {shownTab === "history" && (
                <HistoryView key={activeRt.pc.pcId} rt={activeRt} manager={managerRef.current!} />
              )}
            </div>
          </PcBoundary>
        )}
        {activeRt?.status === "online" && activeRt.snapshot && (
          <div className="mt-6 flex justify-center sm:hidden">
            <button
              type="button"
              onClick={() => void handleForgetPc(activeRt.pc.pcId)}
              className="text-xs text-zinc-500 hover:text-red-400"
            >
              Forget <bdi>{activeRt.pc.pcName}</bdi>
            </button>
          </div>
        )}
      </main>

      {activeRt?.status === "online" && activeRt.snapshot && (
        <BottomTabs tabs={tabs} shownTab={shownTab} historyNeedsPlus={historyNeedsPlus} onTab={setTab} />
      )}

      {inboxOpen && (
        <InboxSheet
          items={inbox}
          pcs={pcs}
          onPick={(pc) => {
            if (pcs.some((p) => p.pcId === pc)) setSelectedPcId(pc);
            setInboxOpen(false);
          }}
          onClear={() =>
            void clearInbox().then(
              () => setInbox([]),
              () => {},
            )
          }
          onClose={() => setInboxOpen(false)}
        />
      )}

      {toastMsg && (
        <div
          className={`fixed bottom-20 left-1/2 z-50 -translate-x-1/2 rounded-xl border px-4 py-2.5 text-xs font-medium shadow-xl sm:bottom-6 ${
            toastMsg.err
              ? "border-red-500/40 bg-red-950/95 text-red-200"
              : "border-lime-400/30 bg-zinc-900/95 text-zinc-100"
          }`}
        >
          {toastMsg.text}
        </div>
      )}
    </div>
  );
}
