import type { InboxItem } from "../push";
import type { PairedPc } from "../storage";

export function InboxSheet({
  items,
  pcs,
  onPick,
  onClear,
  onClose,
}: {
  items: InboxItem[];
  pcs: PairedPc[];
  onPick: (pc: string) => void;
  onClear: () => void;
  onClose: () => void;
}) {
  return (
    <div className="fixed inset-0 z-40 flex items-end justify-center bg-black/60 sm:items-center" onClick={onClose}>
      <div
        role="dialog"
        aria-label="Inbox"
        className="glass-card max-h-[80vh] w-full max-w-md overflow-y-auto rounded-t-2xl p-4 sm:rounded-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="mb-3 flex items-center justify-between">
          <div className="text-sm font-semibold text-white">Inbox</div>
          <div className="flex gap-3 text-xs">
            {items.length > 0 && (
              <button type="button" onClick={onClear} className="text-zinc-400 hover:text-red-300">
                Clear
              </button>
            )}
            <button type="button" onClick={onClose} className="text-zinc-400 hover:text-white">
              Close
            </button>
          </div>
        </div>
        {items.length === 0 ? (
          <p className="py-6 text-center text-xs text-zinc-500">
            No alerts yet. Turn on alerts for a PC to get them here.
          </p>
        ) : (
          <ul className="space-y-1.5">
            {items.map((it, i) => (
              <li key={`${it.at}-${i}`}>
                <button
                  type="button"
                  onClick={() => onPick(it.pc)}
                  className="w-full rounded-xl border border-white/10 bg-white/5 px-3 py-2 text-left hover:bg-white/10"
                >
                  <div className="flex justify-between gap-2 text-[11px] text-zinc-400">
                    <bdi className="truncate">{pcs.find((p) => p.pcId === it.pc)?.pcName ?? it.title}</bdi>
                    <span className="shrink-0">{new Date(it.at).toLocaleString()}</span>
                  </div>
                  <div className="mt-0.5 break-words text-xs text-zinc-100">{it.body}</div>
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
