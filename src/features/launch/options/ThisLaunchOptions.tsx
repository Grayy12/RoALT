import type { SameServer } from "../../../api";
import { t } from "../../../i18n";
import { OffOrNumberField, Segmented, Switch } from "../../../ui/controls";
import { Collapse } from "../../../ui/motion";
import { RANGES } from "../../../ui/ranges";
import { Option } from "./Option";

export function ThisLaunchOptions({
  fps,
  setFps,
  sameServer,
  setSameServer,
  together,
  spread,
}: {
  fps: number;
  setFps: (fps: number) => void;
  sameServer: SameServer;
  setSameServer: (s: SameServer) => void;
  together: boolean;
  spread: boolean;
}) {
  return (
    <div role="group" aria-labelledby="play-this" className="play-opt-group">
      <h3 id="play-this" className="play-opt-head">
        {t("play.thisLaunch")}
      </h3>
      <Option id="play-opt-fps" label={t("launch.fpsCap")} hint={t("launch.fpsHint")}>
        <OffOrNumberField
          label={t("launch.fpsCap")}
          value={fps}
          range={RANGES.fpsCap}
          unit="FPS"
          short="FPS"
          onCommit={setFps}
        />
      </Option>
      <Option
        id="play-opt-same"
        label={t("launch.sameServer")}
        hint={t("play.sameServerHint")}
        below={
          <Collapse open={together}>
            <div className="pt-2.5">
              <Segmented
                label={t("launch.findServer")}
                value={together ? sameServer : "pickFirst"}
                options={[
                  { value: "pickFirst", label: t("launch.pickServer") },
                  { value: "followFirst", label: t("launch.followFirst") },
                ]}
                onChange={setSameServer}
              />
            </div>
          </Collapse>
        }
      >
        <Switch
          label={t("launch.sameServer")}
          checked={together}
          onChange={(on) => setSameServer(on ? "pickFirst" : "off")}
        />
      </Option>
      <Option
        id="play-opt-spread"
        label={t("launch.spread")}
        hint={t("play.spreadHint")}
        below={
          <Collapse open={spread}>
            <div className="pt-2.5">
              <Segmented
                label={t("launch.findServer")}
                value={spread ? sameServer : "randomPublic"}
                options={[
                  { value: "ownPrivate", label: t("launch.spreadOwn") },
                  { value: "randomPublic", label: t("launch.spreadRandom") },
                  { value: "closest", label: t("launch.spreadClosest") },
                  { value: "mostFull", label: t("servers.orderMostFull") },
                  { value: "mostEmpty", label: t("servers.orderMostEmpty") },
                ]}
                onChange={setSameServer}
              />
            </div>
          </Collapse>
        }
      >
        <Switch
          label={t("launch.spread")}
          checked={spread}
          onChange={(on) => setSameServer(on ? "randomPublic" : "off")}
        />
      </Option>
    </div>
  );
}
