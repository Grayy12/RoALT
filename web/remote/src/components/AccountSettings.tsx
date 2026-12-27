import { useEffect, useRef, useState } from "react";
import type { RemoteManager } from "../transport";
import type {
  RemoteAccount,
  RemoteAccountPatch,
  RemoteAccountSettings,
  RemoteChoice,
  RemoteProfileSwitch,
} from "../types";
import { parseAccountSettings } from "../validate";
import { Sheet } from "./Sheet";

const ROW = "flex min-h-11 items-center justify-between gap-3 rounded-xl border border-white/10 bg-black/25 px-3 py-2";
const CHOICES: [RemoteChoice, string][] = [
  ["sameAsPc", "PC setting"],
  ["on", "On"],
  ["off", "Off"],
];
const PROFILE = [
  ["lowGraphics", "Low graphics"],
  ["lighterRendering", "Lighter rendering"],
  ["muteOnLaunch", "Mute on launch"],
  ["minimizeOnLaunch", "Minimize on launch"],
] as const;

export function AccountSettings({
  manager,
  pcId,
  account,
  name,
  accounts,
  readonly,
  limited,
  onClose,
}: {
  manager: RemoteManager;
  pcId: string;
  account: number;
  name: string;
  accounts: RemoteAccount[];
  readonly: boolean;
  limited: boolean;
  onClose: () => void;
}) {
  const [settings, setSettings] = useState<RemoteAccountSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const asked = useRef(0);

  const ask = async (cmd: Record<string, unknown>) => {
    const mine = ++asked.current;
    try {
      const next = parseAccountSettings(await manager.rpc(pcId, { accountId: account, ...cmd }));
      if (mine !== asked.current) return;
      setSettings(next);
      setError(null);
    } catch (e) {
      if (mine === asked.current) setError(e instanceof Error ? e.message : String(e));
    }
  };

  useEffect(() => {
    if (!saving) void ask({ op: "accountSettings" });
  }, [pcId, account, accounts]);

  const save = async (patch: RemoteAccountPatch) => {
    setSaving(true);
    await ask({ op: "accountSettingsSet", patch });
    setSaving(false);
  };

  return (
    <Sheet title={name} onClose={onClose}>
      {error && (
        <p
          role="alert"
          className="mb-3 rounded-xl border border-amber-400/30 bg-amber-400/10 px-3 py-2 text-xs text-amber-200"
        >
          {error}
        </p>
      )}
      {settings && (
        <SettingsForm
          key={settings.fpsCap}
          s={settings}
          disabled={readonly || saving}
          limited={limited}
          onChange={(p) => void save(p)}
        />
      )}
      {!settings && !error && <p className="text-sm text-zinc-400">Loading…</p>}
    </Sheet>
  );
}

export function SettingsForm({
  s,
  disabled,
  limited,
  onChange,
}: {
  s: RemoteAccountSettings;
  disabled: boolean;
  limited: boolean;
  onChange: (patch: RemoteAccountPatch) => void;
}) {
  const [fps, setFps] = useState(s.fpsCap ? String(s.fpsCap) : "");
  const wanted = fps.trim() === "" ? 0 : Number(fps);
  const fpsBad = wanted !== 0 && !(Number.isInteger(wanted) && wanted >= 5 && wanted <= 360);
  const inherited = s.inheritedFpsCap ? `${s.inheritedFpsCap} FPS, as set on the PC` : "no cap, as set on the PC";
  return (
    <div className="space-y-2 text-sm">
      <form
        className={ROW}
        onSubmit={(e) => {
          e.preventDefault();
          onChange({ fpsCap: wanted });
        }}
      >
        <label htmlFor="account-fps" className="min-w-0 text-zinc-100">
          FPS cap
          <span className="block text-xs text-zinc-400">{fpsBad ? "5 to 360, or empty" : `Empty: ${inherited}`}</span>
        </label>
        <span className="flex shrink-0 items-center gap-2">
          <input
            id="account-fps"
            inputMode="numeric"
            value={fps}
            disabled={disabled}
            aria-invalid={fpsBad}
            onChange={(e) => setFps(e.target.value)}
            className="h-11 w-16 rounded-lg border border-white/10 bg-black/40 px-2 text-center text-white disabled:opacity-60"
          />
          <button
            type="submit"
            disabled={disabled || fpsBad || wanted === (s.fpsCap ?? 0)}
            className="min-h-11 rounded-lg bg-lime-400 px-3 text-xs font-semibold text-zinc-950 disabled:opacity-40"
          >
            Save
          </button>
        </span>
      </form>
      <Toggle
        label="Full quality"
        hint="Leaves its graphics alone"
        on={s.fullQuality}
        byGroup={s.groupFullQuality}
        disabled={disabled}
        onChange={(fullQuality) => onChange({ fullQuality })}
      />
      <Toggle
        label="MAIN"
        hint={
          limited
            ? "This device is limited to some accounts, so it can't change MAIN"
            : "Takes MAIN away from the account that has it now"
        }
        on={s.main}
        disabled={disabled || limited}
        onChange={(main) => onChange({ main })}
      />
      <Toggle
        label="Rejoin the same server"
        on={s.rejoinSameServer}
        byGroup={s.groupRejoinSameServer}
        disabled={disabled}
        onChange={(rejoinSameServer) => onChange({ rejoinSameServer })}
      />
      <Toggle
        label="Anti-AFK"
        hint="Changes at once"
        on={s.antiAfk}
        disabled={disabled}
        onChange={(antiAfk) => onChange({ antiAfk })}
      />
      {PROFILE.map(([field, label]) => (
        <Choice
          key={field}
          label={label}
          value={s[field]}
          disabled={disabled}
          onChange={(choice) => onChange({ [field]: choice })}
        />
      ))}
      <p className="pt-1 text-xs text-zinc-400">A running client changes at its next launch, except Anti-AFK.</p>
    </div>
  );
}

function Toggle({
  label,
  hint,
  on,
  byGroup = false,
  disabled,
  onChange,
}: {
  label: string;
  hint?: string;
  on: boolean;
  byGroup?: boolean;
  disabled: boolean;
  onChange: (on: boolean) => void;
}) {
  const text = byGroup ? "On for its whole group" : hint;
  return (
    <label className={ROW}>
      <span className="min-w-0 text-zinc-100">
        {label}
        {text && <span className="block text-xs text-zinc-400">{text}</span>}
      </span>
      <input
        type="checkbox"
        role="switch"
        checked={on || byGroup}
        disabled={disabled || byGroup}
        onChange={(e) => onChange(e.target.checked)}
        className="h-5 w-5 shrink-0 accent-lime-400 disabled:opacity-60"
      />
    </label>
  );
}

function Choice({
  label,
  value,
  disabled,
  onChange,
}: {
  label: string;
  value: RemoteProfileSwitch;
  disabled: boolean;
  onChange: (choice: RemoteChoice) => void;
}) {
  return (
    <label className={ROW}>
      <span className="min-w-0 text-zinc-100">{label}</span>
      <select
        value={value.own}
        disabled={disabled}
        onChange={(e) => onChange(e.target.value as RemoteChoice)}
        className="h-11 shrink-0 rounded-lg border border-white/10 bg-black/40 px-2 text-sm text-white disabled:opacity-60"
      >
        {CHOICES.map(([choice, text]) => (
          <option key={choice} value={choice}>
            {choice === "sameAsPc" ? `${text} (${value.pc ? "on" : "off"})` : text}
          </option>
        ))}
      </select>
    </label>
  );
}
