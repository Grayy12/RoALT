import { useEffect, useState } from "react";
import { CRASH_KIND, fmtDuration, fmtWhen, VERDICT } from "../format";
import type { RemoteManager } from "../transport";
import type { RemoteCrashDetail } from "../types";
import { parseCrash } from "../validate";
import { Sheet } from "./Sheet";

export function CrashSheet({
  manager,
  pcId,
  id,
  name,
  onClose,
}: {
  manager: RemoteManager;
  pcId: string;
  id: number;
  name: string;
  onClose: () => void;
}) {
  const [crash, setCrash] = useState<RemoteCrashDetail | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    manager
      .rpc(pcId, { op: "crashDetail", id })
      .then(parseCrash)
      .then(
        (c) => alive && setCrash(c),
        (e: unknown) => alive && setError(e instanceof Error ? e.message : String(e)),
      );
    return () => {
      alive = false;
    };
  }, [manager, pcId, id]);

  return (
    <Sheet title={name} onClose={onClose}>
      {crash ? (
        <CrashBody crash={crash} />
      ) : error ? (
        <p role="alert" className="text-sm text-amber-200">
          {error}
        </p>
      ) : (
        <p className="text-sm text-zinc-400">Loading…</p>
      )}
    </Sheet>
  );
}

export function CrashBody({ crash }: { crash: RemoteCrashDetail }) {
  const verdict = crash.kind === "crash" && crash.verdict ? VERDICT[crash.verdict] : null;
  const facts = [
    ["What", CRASH_KIND[crash.kind]],
    ["When", fmtWhen(crash.at)],
    ["Ran for", fmtDuration(crash.uptimeMs)],
    ["Game", crash.game ?? (crash.placeId == null ? "Unknown" : `Place ${crash.placeId}`)],
  ];
  return (
    <div className="space-y-4 text-sm">
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
        {facts.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-zinc-400">{k}</dt>
            <dd className="min-w-0 break-words text-zinc-100">{v}</dd>
          </div>
        ))}
      </dl>
      {crash.reason && <p className="break-words text-zinc-200">{crash.reason}</p>}
      {verdict && <p className="text-zinc-200">{verdict}</p>}
      {crash.advice && (
        <div className="rounded-xl bg-white/5 px-3 py-2.5">
          <p className="text-zinc-100">{crash.advice.what}</p>
          <p className="mt-1 text-zinc-300">{crash.advice.todo}</p>
        </div>
      )}
      <section>
        <h3 className="mb-1.5 text-xs font-medium text-zinc-300">End of the client's log</h3>
        <CrashLog log={crash.log} />
      </section>
    </div>
  );
}

function CrashLog({ log }: { log: RemoteCrashDetail["log"] }) {
  if (log.kind === "gone") return <p className="text-xs text-zinc-400">Roblox already deleted this log.</p>;
  if (log.kind === "needsControl")
    return <p className="text-xs text-zinc-400">Only devices with Full control can read the log.</p>;
  if (log.lines.length === 0)
    return <p className="text-xs text-zinc-400">The log holds nothing that is safe to show here.</p>;
  return (
    <>
      <pre
        tabIndex={0}
        aria-label="Log lines"
        className="max-h-72 overflow-auto whitespace-pre-wrap break-all rounded-xl bg-black/50 p-3 font-mono text-[11px] leading-relaxed text-zinc-200"
      >
        {log.lines.join("\n")}
      </pre>
      <p className="mt-1.5 text-[11px] text-zinc-400">Account names and sign-in data are taken out.</p>
    </>
  );
}
