import type { ReactNode } from "react";

export function Section({ label, children }: { label?: string; children: ReactNode }) {
  return (
    <section className="acc-sec">
      {label && <h3 className="label text-fg-2">{label}</h3>}
      {children}
    </section>
  );
}

export function Row({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2">
      <span className="flex-[1_1_150px] min-w-0 flex flex-col gap-0.5 break-words">
        <span className="font-medium">{label}</span>
        {hint && <span className="text-[13px] text-fg-3">{hint}</span>}
      </span>
      <span className="ms-auto flex-none">{children}</span>
    </div>
  );
}
