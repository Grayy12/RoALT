import { useState } from "react";
import type { AccountSummary, Settings } from "../../../api";
import { useMonitors, usePlatformCaps, useSetSettings, useSettings } from "../../../data";
import { t } from "../../../i18n";
import { Button } from "../../../ui/Button";
import { NumberField, Segmented, Switch } from "../../../ui/controls";
import { Select } from "../../../ui/Field";
import { Option } from "./Option";
import { useLayoutPreview } from "./useLayoutPreview";

export function EveryLaunchOptions({
  chosen,
  layout,
  delayMs,
}: {
  chosen: AccountSummary[];
  layout: Settings["windowLayout"];
  delayMs: number;
}) {
  const settings = useSettings().data;
  const { windowControl } = usePlatformCaps();
  const monitors = useMonitors().data;
  const setSettings = useSetSettings();
  const [delayError, setDelayError] = useState<string | null>(null);
  const { previewing, previewLayout, stopPreview } = useLayoutPreview(chosen);
  return (
    <div role="group" aria-labelledby="play-every" className="play-opt-group">
      <h3 id="play-every" className="play-opt-head">
        {t("play.everyLaunch")}
      </h3>
      <Option
        id="play-opt-delay"
        label={t("launch.stagger")}
        hint={t("play.staggerHint")}
        below={
          delayError && (
            <p id="play-opt-delay-error" role="alert" className="pt-1.5 text-xs text-attention">
              {delayError}
            </p>
          )
        }
      >
        <NumberField
          name={t("launch.stagger")}
          onInvalid={setDelayError}
          describedBy={delayError ? "play-opt-delay-error" : undefined}
          unit={t("launch.seconds")}
          short={t("launch.secondsShort")}
          min={2}
          max={60}
          step={0.5}
          value={delayMs / 1000}
          onCommit={(s) => setSettings.mutate({ launchDelayMs: Math.round(s * 1000) })}
        />
      </Option>
      {windowControl && (
        <Option id="play-opt-layout" label={t("launch.layout")} more={t("launch.layoutHint")}>
          <Segmented
            label={t("launch.layout")}
            value={layout}
            options={[
              { value: "off", label: t("launch.layoutOff") },
              { value: "fit", label: t("launch.layoutFit") },
              { value: "tiny", label: t("launch.layoutTiny") },
            ]}
            onChange={(windowLayout) =>
              setSettings.mutate(
                { windowLayout },
                { onSuccess: () => windowLayout !== "off" && chosen.length > 0 && previewLayout() },
              )
            }
          />
          {monitors && monitors.length > 1 && (
            <Select
              className="enter"
              aria-label={t("launch.layoutMonitor")}
              value={
                monitors.some((m) => !m.primary && m.id === settings?.launchMonitor) ? settings!.launchMonitor : ""
              }
              options={monitors.map((m, i) => ({
                value: m.primary ? "" : m.id,
                label: t(m.primary ? "launch.monitorMain" : "launch.monitorN", {
                  n: m.id.match(/\d+$/)?.[0] ?? i + 1,
                  w: m.width,
                  h: m.height,
                }),
              }))}
              onChange={(launchMonitor) =>
                setSettings.mutate(
                  { launchMonitor },
                  { onSuccess: () => layout !== "off" && chosen.length > 0 && previewLayout() },
                )
              }
            />
          )}
          {layout !== "off" && (
            <Button
              size="md"
              className="enter"
              icon={previewing ? "eyeOff" : "eye"}
              data-tip={previewing ? undefined : t("launch.layoutPreviewHint")}
              onClick={previewing ? stopPreview : previewLayout}
            >
              {previewing ? t("launch.layoutPreviewStop") : t("launch.layoutPreview")}
            </Button>
          )}
        </Option>
      )}
      {layout !== "off" && (
        <Option id="play-opt-spots" label={t("launch.keepSpots")} hint={t("launch.keepSpotsHint")}>
          <Switch
            label={t("launch.keepSpots")}
            checked={settings?.keepSpots ?? false}
            onChange={(keepSpots) => setSettings.mutate({ keepSpots })}
          />
        </Option>
      )}
      <Option id="play-opt-rejoin" label={t("launch.autoRejoin")} hint={t("play.autoRejoinHint")}>
        <Switch
          label={t("launch.autoRejoin")}
          checked={settings?.autoRejoin ?? false}
          onChange={(autoRejoin) => setSettings.mutate({ autoRejoin })}
        />
      </Option>
    </div>
  );
}
