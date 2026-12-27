import { useEffect, useRef, type ReactNode } from "react";

export function PlusTag() {
  return <span className="rounded bg-lime-400/15 px-1 text-[10px] font-medium text-lime-300">Plus</span>;
}

export function Sheet({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = dialog.current;
    if (el && !el.open) el.showModal();
  }, []);
  return (
    <dialog
      ref={dialog}
      aria-label={title}
      onClose={onClose}
      onClick={(e) => {
        if (e.target === e.currentTarget) e.currentTarget.close();
      }}
      className="m-auto mb-0 max-h-[85dvh] w-full max-w-lg overflow-y-auto rounded-t-2xl border border-white/10 bg-[#14181f] p-0 text-zinc-100 backdrop:bg-black/70 sm:mb-auto sm:rounded-2xl"
    >
      <div className="p-4 pb-[max(1rem,env(safe-area-inset-bottom))]">
        <div className="mb-3 flex items-center justify-between gap-3">
          <h2 className="min-w-0 break-words text-base font-semibold text-white">{title}</h2>
          <button
            type="button"
            onClick={() => dialog.current?.close()}
            className="min-h-11 shrink-0 rounded-lg px-3 text-xs text-zinc-300 hover:bg-white/10"
          >
            Close
          </button>
        </div>
        {children}
      </div>
    </dialog>
  );
}
