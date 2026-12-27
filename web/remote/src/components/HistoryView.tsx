import { useEffect, useMemo, useRef, useState } from "react";
import { accountName } from "../fleet";
import { ACTIVITY_KIND, activityDetail, fmtWhen } from "../format";
import { isFree, PLUS_HINT, type PcRuntime, type RemoteManager } from "../transport";
import type { ActivityKind, RemoteHistory, RemotePlayDay } from "../types";
import { parseHistory, parsePlaytime } from "../validate";
import { PlaytimeChart } from "./PlaytimeChart";

const SELECT = "min-h-11 min-w-0 flex-1 rounded-xl border border-white/10 bg-black/40 px-3 text-sm text-white";
const BUTTON =
  "min-h-11 rounded-xl border border-white/10 bg-white/5 px-4 text-xs text-zinc-200 hover:bg-white/10 disabled:opacity-50";

export function HistoryView({ rt, manager }: { rt: PcRuntime; manager: RemoteManager }) {
  const snap = rt.snapshot!;
  const pcId = rt.pc.pcId;
  const free = isFree(rt);
  const [account, setAccount] = useState("");
  const [kind, setKind] = useState<ActivityKind | "">("");
  const [history, setHistory] = useState<RemoteHistory | null>(null);
  const [days, setDays] = useState<RemotePlayDay[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [reload, setReload] = useState(0);
  const asked = useRef(0);

  const names = useMemo(() => new Map(snap.accounts.map((a) => [a.id, accountName(snap, a.id)])), [snap.accounts]);
  const accountId = account ? Number(account) : null;

  const load = async (before: number | null) => {
    const mine = ++asked.current;
    setBusy(true);
    setError(null);
    try {
      const [page, played] = await Promise.all([
        manager.rpc(pcId, { op: "history", before, accountId, kind: kind || null }).then(parseHistory),
        before === null ? manager.rpc(pcId, { op: "playtime", accountId }).then(parsePlaytime) : null,
      ]);
      if (mine !== asked.current) return;
      setHistory((cur) =>
        before === null || !cur ? page : { events: [...cur.events, ...page.events], next: page.next },
      );
      if (played) setDays(played);
    } catch (e) {
      if (mine === asked.current) setError(e instanceof Error ? e.message : String(e));
    } finally {
      if (mine === asked.current) setBusy(false);
    }
  };

  useEffect(() => {
    if (free) return;
    void load(null);
    return () => {
      asked.current++;
    };
  }, [pcId, account, kind, free, reload]);

  if (free) {
    return (
      <div className="glass-card rounded-2xl p-8 text-center">
        <div className="text-base font-semibold text-white">The last 14 days of activity and playtime</div>
        <p className="mt-1.5 text-sm text-zinc-300">{PLUS_HINT}</p>
      </div>
    );
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap gap-2">
        <select aria-label="Account" value={account} onChange={(e) => setAccount(e.target.value)} className={SELECT}>
          <option value="">All accounts</option>
          {[...names].map(([id, name]) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
        <select
          aria-label="Kind of event"
          value={kind}
          onChange={(e) => setKind(e.target.value as ActivityKind | "")}
          className={SELECT}
        >
          <option value="">All events</option>
          {Object.entries(ACTIVITY_KIND).map(([k, label]) => (
            <option key={k} value={k}>
              {label}
            </option>
          ))}
        </select>
        <button type="button" disabled={busy} onClick={() => setReload((n) => n + 1)} className={BUTTON}>
          Refresh
        </button>
      </div>

      {days && <PlaytimeChart days={days} />}

      {error && (
        <p
          role="alert"
          className="rounded-xl border border-amber-400/30 bg-amber-400/10 px-4 py-2.5 text-xs text-amber-200"
        >
          {error}
        </p>
      )}

      <section className="glass-card rounded-2xl p-4" aria-busy={busy}>
        <h2 className="mb-2 text-sm font-semibold text-white">Last 14 days</h2>
        {!history ? (
          <p className="text-xs text-zinc-400">{error ? "Nothing loaded." : "Loading…"}</p>
        ) : history.events.length === 0 ? (
          <p className="text-xs text-zinc-400">
            {account || kind
              ? "Nothing matches these filters."
              : "Nothing happened yet. Games joined, drops and relaunches show up here."}
          </p>
        ) : (
          <ul className="divide-y divide-white/5">
            {history.events.map((e) => {
              const detail = activityDetail(e.kind, e.detail);
              return (
                <li key={e.id} className="grid grid-cols-[1fr_auto] gap-x-3 py-2 text-xs">
                  <span className="min-w-0 break-words font-medium text-zinc-100">{ACTIVITY_KIND[e.kind]}</span>
                  <time dateTime={new Date(e.at).toISOString()} className="tabular-nums text-zinc-400">
                    {fmtWhen(e.at)}
                  </time>
                  <span className="col-span-2 min-w-0 break-words text-zinc-300">
                    {e.accountId == null ? "All clients" : (names.get(e.accountId) ?? "A removed account")}
                    {detail && <span className="text-zinc-400"> · {detail}</span>}
                  </span>
                </li>
              );
            })}
          </ul>
        )}
        {history?.next != null && (
          <button
            type="button"
            disabled={busy}
            onClick={() => void load(history.next)}
            className={`${BUTTON} mt-3 w-full`}
          >
            Show older
          </button>
        )}
      </section>
    </div>
  );
}
