import { useEffect, useMemo, useState } from "react";
import { has, isFree, PLUS_HINT, type PcRuntime, type RemoteManager } from "../transport";
import { PlusTag, Sheet } from "./Sheet";

const BUTTON =
  "inline-flex items-center gap-1.5 rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/10 disabled:opacity-50";

export function pictureName(account: string, at: Date): string {
  const two = (n: number) => String(n).padStart(2, "0");
  const day = `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}`;
  const time = [at.getHours(), at.getMinutes(), at.getSeconds()].map(two).join("-");
  const safe = account
    .replace(/[^\p{L}\p{N} _-]/gu, "")
    .trim()
    .slice(0, 40);
  return ["RoALT", safe, day, time].filter(Boolean).join(" ") + ".jpg";
}

function canShare(file: File): boolean {
  return typeof navigator.canShare === "function" && navigator.canShare({ files: [file] });
}

export function ScreenshotButton({
  manager,
  rt,
  instanceId,
  account,
  onError,
}: {
  manager: RemoteManager;
  rt: PcRuntime;
  instanceId: string;
  account: string;
  onError: (msg: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [file, setFile] = useState<File | null>(null);
  if (!has(rt, "screenshot")) return null;
  const free = isFree(rt);

  const take = async () => {
    if (free) return onError(PLUS_HINT);
    setBusy(true);
    try {
      const jpeg = await manager.screenshot(rt.pc.pcId, instanceId);
      setFile(new File([jpeg], pictureName(account, new Date()), { type: "image/jpeg" }));
    } catch (e: unknown) {
      onError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <button type="button" disabled={busy} aria-busy={busy} onClick={() => void take()} className={BUTTON}>
        {busy ? "Taking screenshot…" : "Screenshot"}
        {free && <PlusTag />}
      </button>
      {file && <PictureSheet file={file} account={account} onClose={() => setFile(null)} onError={onError} />}
    </>
  );
}

function PictureSheet({
  file,
  account,
  onClose,
  onError,
}: {
  file: File;
  account: string;
  onClose: () => void;
  onError: (msg: string) => void;
}) {
  const url = useMemo(() => URL.createObjectURL(file), [file]);
  useEffect(() => () => URL.revokeObjectURL(url), [url]);

  const share = async () => {
    try {
      await navigator.share({ files: [file] });
    } catch (e: unknown) {
      if (!(e instanceof Error && e.name === "AbortError"))
        onError("This device could not share the picture. Save it instead.");
    }
  };

  return (
    <Sheet title="Screenshot" onClose={onClose}>
      <img
        src={url}
        alt={`Screenshot of ${account}`}
        className="max-h-[60dvh] w-full rounded-lg bg-black object-contain"
      />
      <div className="mt-3 flex gap-2">
        <a
          href={url}
          download={file.name}
          className="inline-flex min-h-11 flex-1 items-center justify-center rounded-lg bg-lime-400 px-4 text-xs font-semibold text-zinc-950"
        >
          Save
        </a>
        {canShare(file) && (
          <button
            type="button"
            onClick={() => void share()}
            className="min-h-11 flex-1 rounded-lg border border-white/15 px-4 text-xs font-semibold text-white hover:bg-white/10"
          >
            Share
          </button>
        )}
      </div>
    </Sheet>
  );
}
