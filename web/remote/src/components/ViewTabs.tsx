import type { PcRuntime } from "../transport";
import { PlusTag } from "./Sheet";

export type Tab = "clients" | "launch" | "monitor" | "history";

type TabChoice = {
  tabs: Tab[];
  shownTab: Tab;
  historyNeedsPlus: boolean;
  onTab: (tab: Tab) => void;
};

export function TopTabs({
  rt,
  tabs,
  shownTab,
  historyNeedsPlus,
  onTab,
  onForget,
}: TabChoice & { rt: PcRuntime; onForget: () => void }) {
  const snap = rt.snapshot!;
  return (
    <div className="mx-auto hidden max-w-6xl items-center justify-between border-t border-white/5 px-4 sm:flex">
      <div className="flex gap-1 py-1.5">
        {tabs.map((t) => (
          <button
            key={t}
            type="button"
            onClick={() => onTab(t)}
            className={`rounded-lg px-3.5 py-1.5 text-xs font-medium capitalize transition ${
              shownTab === t ? "bg-white/10 text-white" : "text-zinc-400 hover:text-zinc-200"
            }`}
          >
            {t}
            {t === "history" && historyNeedsPlus && (
              <span className="ml-1.5">
                <PlusTag />
              </span>
            )}
          </button>
        ))}
      </div>
      <div className="flex items-center gap-3 text-xs text-zinc-500">
        {snap.pcName !== rt.pc.pcName && (
          <span className="max-w-[16rem] truncate text-amber-300">
            Now calls itself “<bdi>{snap.pcName}</bdi>”
          </span>
        )}
        <span>
          RoALT v{snap.appVersion} · {snap.role === "readonly" ? "View only" : "Full control"}
        </span>
        <button type="button" onClick={onForget} className="text-zinc-500 hover:text-red-400">
          Forget PC
        </button>
      </div>
    </div>
  );
}

export function BottomTabs({ tabs, shownTab, historyNeedsPlus, onTab }: TabChoice) {
  return (
    <nav className="fixed inset-x-0 bottom-0 z-30 grid auto-cols-fr grid-flow-col border-t border-white/10 bg-[#0b0d10]/95 backdrop-blur-md sm:hidden">
      {tabs.map((t) => (
        <button
          key={t}
          type="button"
          onClick={() => onTab(t)}
          className={`py-3 text-xs font-semibold capitalize ${shownTab === t ? "text-lime-400" : "text-zinc-400"}`}
        >
          {t}
          {t === "history" && historyNeedsPlus && (
            <span className="ml-1">
              <PlusTag />
            </span>
          )}
        </button>
      ))}
    </nav>
  );
}
