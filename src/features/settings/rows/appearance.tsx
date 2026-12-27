import { useId, useState } from "react";
import { motion } from "motion/react";
import { useQueryClient } from "@tanstack/react-query";
import { open as openFile } from "@tauri-apps/plugin-dialog";
import { api } from "../../../api";
import { qk, useBackgroundUrl } from "../../../data";
import { t } from "../../../i18n";
import { rovingKeys } from "../../../ui/a11y";
import { Button } from "../../../ui/Button";
import { Segmented, Switch } from "../../../ui/controls";
import { Icon } from "../../../ui/Icon";
import { Collapse, lid, Morph, setMotionPreference, SPRING, Swap, useMotionPreference } from "../../../ui/motion";
import { playSound, previewSound, setSoundPreferences, useSoundPreferences } from "../../../ui/sounds";
import { useRow } from "../kit/rowError";
import { SettingRow } from "../kit/SettingRow";
import { ACCENTS } from "./accents";

const IMAGES = ["png", "jpg", "jpeg", "webp", "gif"];

function AccentPicker() {
  const { ctx, write } = useRow();
  const ring = useId();
  const value = ctx.s.accent;
  const custom = !!value && !ACCENTS.some(([v]) => v === value);
  const pick = (accent: string) => accent !== value && void write({ accent });
  const mark = (on: boolean) =>
    on && <motion.span layoutId={lid("accent", ring)} className="set-ring" transition={SPRING.snappy} />;
  const stop = (on: boolean) => (on ? 0 : -1);
  return (
    <div
      role="group"
      aria-label={t("settings.accentColour")}
      className="set-swatches"
      onKeyDown={(e) =>
        rovingKeys(
          e.target instanceof HTMLInputElement ? Object.create(e, { target: { value: e.currentTarget } }) : e,
          ".swatch:is(button), .set-custom input",
        )
      }
    >
      <button
        type="button"
        className="swatch set-mono"
        tabIndex={stop(!value)}
        aria-pressed={!value}
        aria-label={t("settings.accent.mono")}
        data-tip={t("settings.accent.mono")}
        onClick={() => pick("")}
      >
        <span aria-hidden="true" className="set-mono-half" />
        {mark(!value)}
      </button>
      {ACCENTS.map(([v, name]) => (
        <button
          key={v}
          type="button"
          className="swatch"
          style={{ background: v }}
          tabIndex={stop(v === value)}
          aria-pressed={v === value}
          aria-label={t(name)}
          data-tip={t(name)}
          onClick={() => pick(v)}
        >
          {mark(v === value)}
        </button>
      ))}
      <label
        className="swatch set-custom"
        data-on={custom || undefined}
        data-tip={t("settings.anyColour")}
        style={custom ? { background: value } : undefined}
      >
        {!custom && <Icon name="plus" size={14} />}
        <span className="sr-only">{t(custom ? "settings.customColourOn" : "settings.customColour")}</span>
        <input type="color" tabIndex={stop(custom)} value={value || "#f5f5f5"} onChange={(e) => pick(e.target.value)} />
        {mark(custom)}
      </label>
    </div>
  );
}

export function AccentRow() {
  return (
    <SettingRow id="accent">
      <AccentPicker />
    </SettingRow>
  );
}

function BackgroundControls() {
  const row = useRow();
  const qc = useQueryClient();
  const url = useBackgroundUrl();
  const [busy, setBusy] = useState(false);
  const has = row.ctx.background;
  const run = (p: Promise<unknown>) => {
    setBusy(true);
    row.setError(null);
    p.then(() => qc.invalidateQueries({ queryKey: qk.background }))
      .then(() => row.refocus(), row.fail)
      .finally(() => setBusy(false));
  };
  async function pick() {
    const path = await openFile({
      multiple: false,
      directory: false,
      filters: [{ name: t("settings.images"), extensions: IMAGES }],
      title: t("settings.backgroundDialog"),
    }).catch(row.fail);
    if (path) run(api.backgroundSet(path));
  }
  return (
    <Morph innerClassName="gap-2">
      {has && url && <img src={url} alt="" loading="lazy" className="set-thumb enter" />}
      <Button size="md" busy={busy} onClick={() => !busy && void pick()}>
        <Swap k={has ? "change" : "choose"}>{has ? t("settings.change") : t("settings.choose")}</Swap>
      </Button>
      {has && (
        <Button size="md" variant="ghost" className="enter" onClick={() => !busy && run(api.backgroundClear())}>
          {t("common.remove")}
        </Button>
      )}
    </Morph>
  );
}

export function BackgroundRow() {
  return (
    <SettingRow id="background">
      <BackgroundControls />
    </SettingRow>
  );
}

function SoundSwitch({ on }: { on: boolean }) {
  const { describedBy } = useRow();
  return (
    <Switch
      label={t("settings.soundEffects")}
      checked={on}
      onChange={(enabled) => setSoundPreferences({ enabled })}
      describedBy={describedBy}
    />
  );
}

export function MotionRow() {
  const pref = useMotionPreference();
  return (
    <SettingRow id="motion">
      <Segmented
        label={t("settings.motion")}
        value={pref}
        onChange={setMotionPreference}
        options={[
          { value: "on", label: t("settings.motionOn") },
          { value: "reduced", label: t("settings.motionReduced") },
          { value: "off", label: t("settings.motionOff") },
        ]}
      />
    </SettingRow>
  );
}

export function SoundRow() {
  const sound = useSoundPreferences();
  const id = useId();
  const pct = Math.round(sound.volume * 100);
  return (
    <SettingRow
      id="sounds"
      below={
        <Collapse open={sound.enabled}>
          <div className="set-subs-pad">
            <div className="set-subs">
              <div className="set-row set-line">
                <label htmlFor={id} className="set-text set-label">
                  {t("settings.soundVolume")}
                </label>
                <div className="set-control">
                  <input
                    id={id}
                    className="range set-volume"
                    type="range"
                    min={0}
                    max={100}
                    step={5}
                    value={pct}
                    onChange={(e) => setSoundPreferences({ volume: Number(e.target.value) / 100 })}
                    onPointerUp={() => playSound("click")}
                    onKeyUp={(e) =>
                      ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End"].includes(e.key) &&
                      playSound("click")
                    }
                  />
                  <span className="mono text-fg-2 w-10 text-end">{pct}%</span>
                  <Button size="md" data-sound="off" disabled={!pct} onClick={previewSound}>
                    {t("settings.soundPreview")}
                  </Button>
                </div>
              </div>
            </div>
          </div>
        </Collapse>
      }
    >
      <SoundSwitch on={sound.enabled} />
    </SettingRow>
  );
}
