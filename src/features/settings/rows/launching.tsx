import { asError, type RobloxClient } from "../../../api";
import { useMultiStatus, useRobloxClient, useSettings } from "../../../data";
import { t } from "../../../i18n";
import { NumberField, Switch } from "../../../ui/controls";
import { Select } from "../../../ui/Field";
import { TONE_COLOR, TONE_SHAPE, type Tone } from "../../../ui/Status";
import { friendly } from "../../../ui/Toast";
import { MultiNotice, useMultiToggle } from "../../launch/MultiNotice";
import { useRow } from "../kit/rowError";
import { SettingRow } from "../kit/SettingRow";

function MultiSwitch() {
  const { ctx, describedBy, setError } = useRow();
  const multi = useMultiStatus().data;
  const { toggle, dialog } = useMultiToggle(
    () => setError(null),
    (e) => setError(friendly(asError(e))),
  );
  return (
    <>
      <Switch
        label={t("settings.multi")}
        checked={multi?.enabled ?? ctx.s.multiInstance}
        onChange={toggle}
        describedBy={describedBy}
      />
      {dialog}
    </>
  );
}

function BreakerFields() {
  const { entry, ctx, write, setError, describedBy } = useRow();
  return (
    <span className="flex flex-wrap items-center gap-3">
      <NumberField
        name={`${t(entry.label)}, ${t("settings.unit.relaunches")}`}
        unit={t("settings.unit.relaunches")}
        short={t("settings.unit.tries")}
        min={1}
        max={20}
        value={ctx.s.breakerMax}
        onCommit={(breakerMax) => void write({ breakerMax })}
        onInvalid={setError}
        describedBy={describedBy}
      />
      <NumberField
        label={t("settings.breakerIn")}
        unit={t("settings.unit.minutes")}
        short={t("settings.unit.min")}
        min={1}
        max={240}
        value={ctx.s.breakerWindowMin}
        onCommit={(breakerWindowMin) => void write({ breakerWindowMin })}
        onInvalid={setError}
        describedBy={describedBy}
      />
    </span>
  );
}

const samePath = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

function BootstrapperChoice({ found }: { found: RobloxClient["bootstrappers"] }) {
  const { entry, ctx, write, describedBy } = useRow();
  const saved = ctx.s.bootstrapper;
  const chosen = found.find((b) => samePath(b.path, saved))?.path ?? saved;
  const missing = chosen !== "" && !found.some((b) => b.path === chosen);
  const options = [
    { value: "", label: t("settings.bootstrapperAuto") },
    ...found.map((b) => ({ value: b.path, label: b.name, disabled: !b.launchable })),
    ...(missing ? [{ value: chosen, label: chosen.split("\\").pop() ?? chosen, disabled: true }] : []),
  ];
  return (
    <Select
      value={chosen}
      onChange={(bootstrapper) => void write({ bootstrapper })}
      options={options}
      aria-label={t(entry.label)}
      aria-describedby={describedBy}
    />
  );
}

export function BootstrapperRow() {
  const client = useRobloxClient().data;
  const chosen = useSettings().data?.bootstrapper;
  const found = client?.bootstrappers ?? [];
  const unusable = !!client && !!chosen && !found.some((b) => samePath(b.path, chosen) && b.launchable);
  return (
    <SettingRow
      id="bootstrapper"
      detail={
        client && (
          <>
            {unusable && <span className="alert block">{t("settings.bootstrapperMissing")}</span>}
            {found.length === 0 && <span className="block text-fg-2">{t("settings.bootstrapperNone")}</span>}
            {found.map((b) => (
              <span key={b.path} className="block">
                {b.launchable ? b.name : `${b.name} · ${t("settings.bootstrapperCantStart")}`}
                <span className="mono block truncate selectable text-fg-2" title={b.path}>
                  {b.path}
                </span>
              </span>
            ))}
          </>
        )
      }
    >
      <BootstrapperChoice found={found} />
    </SettingRow>
  );
}

function BuildHealth() {
  const c = useRobloxClient().data;
  if (!c?.build) return null;
  const version = c.build;
  const [tone, text]: [Tone, string] =
    c.multi.state === "ok"
      ? ["ok", t("settings.multiBuildOk", { version, count: c.multi.clients })]
      : c.multi.state === "broken"
        ? ["attention", t("settings.multiBuildBroken", { version })]
        : ["neutral", t("settings.multiBuildUntested", { version })];
  return (
    <p className="mt-2 flex items-center gap-2 text-[13px] text-fg-2">
      <span
        aria-hidden="true"
        className="status-mark shrink-0"
        data-shape={TONE_SHAPE[tone]}
        style={{ color: TONE_COLOR[tone] }}
      />
      <span className="min-w-0 truncate" data-tip={text}>
        {text}
      </span>
    </p>
  );
}

export function MultiRow() {
  return (
    <SettingRow
      id="multi"
      below={
        <>
          <BuildHealth />
          <MultiNotice wanted={false} className="mt-3" />
        </>
      }
    >
      <MultiSwitch />
    </SettingRow>
  );
}

export function BreakerRow() {
  return (
    <SettingRow id="breaker">
      <BreakerFields />
    </SettingRow>
  );
}
