import { memo, useRef, useState, type MouseEvent } from "react";
import { AnimatePresence, motion } from "motion/react";
import { api, type AccountSummary, type Instance } from "../../api";
import { useGpuAdapters, useGroups, useTunerPick, withGroupDefaults } from "../../data";
import { t } from "../../i18n";
import { Button, IconButton } from "../../ui/Button";
import { Icon } from "../../ui/Icon";
import { Morph, SPRING, Swap, TWEEN } from "../../ui/motion";
import { StatusPill } from "../../ui/Status";
import { toastError } from "../../ui/Toast";
import { Avatar } from "../accounts/shared";
import { launchOne, useLaunchStep } from "../launch/launchQueue";
import { returnTarget } from "../launch/target";
import { STATES, uptime } from "../launch/Running";
import { cardKeys, type CardActions } from "./clientCard/cardActions";
import { cardFlex } from "./clientCard/cardFlex";
import { clientName } from "./clientCard/clientName";
import { tagsOf } from "./clientCard/clientTags";
import { GameName } from "./clientCard/GameName";
import { SizeHandle } from "./clientCard/SizeHandle";
import { Usage } from "./clientCard/Usage";
import { ClientPicture, statePill, usePicture } from "./ClientPicture";
import type { PreviewFps } from "./previewFps";
import { holdCause } from "./home/decisionText";

const nextText = (i: Instance, now: number) =>
  i.next
    .slice(0, 2)
    .map((n) =>
      t(`dashboard.next.${n.kind}`, { time: n.at - now < 60_000 ? t("dashboard.next.soon") : uptime(now, n.at) }),
    )
    .join(" · ");

export const ClientCard = memo(function ClientCard({
  inst: i,
  account: a,
  detailed,
  width,
  menuOpen,
  actions,
  closing,
  afkOn,
  fps,
  now,
  selected,
}: {
  inst: Instance;
  account: AccountSummary | undefined;
  detailed: boolean;
  width: number | undefined;
  menuOpen: boolean;
  actions: CardActions;
  closing: boolean;
  afkOn: boolean;
  fps: PreviewFps;
  now: number;
  selected: boolean;
}) {
  const onMenu = actions.menu;
  const onPick = (range: boolean) => actions.pick(i.id, range);
  const covered = useRef(false);
  const pic = usePicture(i.id, fps, covered);
  const status = pic.status;
  const [inside, setInside] = useState(false);
  const step = useLaunchStep();
  const tab = inside ? 0 : -1;
  const noWindow = status === "noWindow" || (status === null && i.state === "starting");
  const hidden = status === "minimized";
  const name = clientName(i, a);
  const rejoining = i.relaunching && i.state === "disconnected";
  const again = i.state === "disconnected" && !i.relaunching && a ? a : null;
  const advice = i.state === "disconnected" && !i.note ? i.advice : null;
  const pill = statePill(i, closing, pic);
  covered.current = !!pill || menuOpen;
  const groups = useGroups().data;
  const adapters = useGpuAdapters().data;
  const heldBack = !!i.tuned?.level;
  const cause = useTunerPick((s) => (heldBack ? holdCause(s.decisions, i.id) : null)).data ?? null;
  const tags = detailed ? tagsOf(i, a && withGroupDefaults(a, groups ?? []), afkOn, adapters, cause) : [];
  const show = () => api.instanceShow(i.id, "focus").catch(toastError);
  const minimize = () => api.instanceShow(i.id, hidden ? "restore" : "minimize").catch(toastError);
  const menuFrom = (e: MouseEvent<HTMLElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    onMenu({ inst: i, hidden, x: r.right, y: r.top - 8, from: e.currentTarget, beside: r.left });
  };
  const next = nextText(i, now);
  const more = (
    <IconButton
      icon="dots"
      label={t("home.moreFor", { name })}
      aria-haspopup="menu"
      aria-expanded={menuOpen}
      tabIndex={tab}
      onClick={menuFrom}
    />
  );

  return (
    <div
      role="group"
      tabIndex={0}
      aria-label={`${t("dashboard.cardLabel", { name, state: pill?.label ?? STATES[i.state][0] })}${selected ? ` ${t("home.sel.selected")}` : ""}`}
      data-group={i.accountId}
      data-id={i.id}
      data-flip
      data-selected={selected || undefined}
      className={`tile panel home-card ${detailed ? "" : "home-card-compact"}`}
      style={cardFlex(width, detailed)}
      data-tip={detailed ? undefined : next || undefined}
      onFocus={() => setInside(true)}
      onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && setInside(false)}
      onMouseDown={(e) => e.shiftKey && e.preventDefault()}
      onClickCapture={(e) => {
        if (!(e.ctrlKey || e.metaKey || e.shiftKey)) return;
        e.preventDefault();
        e.stopPropagation();
        onPick(e.shiftKey);
      }}
      onDoubleClick={(e) => {
        if (!(e.ctrlKey || e.metaKey || e.shiftKey || (e.target as Element).closest("button, .home-pic"))) void show();
      }}
      {...cardKeys(i, hidden, onMenu, show, onPick)}
    >
      <ClientPicture pic={pic} onShow={() => void show()}>
        <AnimatePresence initial={false}>
          {pill && (
            <motion.div
              key="pill"
              className="home-pill"
              data-tip={pill.tip}
              initial={{ opacity: 0, scale: 0.92 }}
              animate={{ opacity: 1, scale: 1, transition: SPRING.snappy }}
              exit={{ opacity: 0, scale: 0.92, transition: TWEEN.exit }}
            >
              <Morph>
                <StatusPill tone={pill.tone} pulse={pill.pulse} label={<Swap k={pill.label}>{pill.label}</Swap>} />
              </Morph>
            </motion.div>
          )}
        </AnimatePresence>
        <button
          type="button"
          className="grip"
          tabIndex={tab}
          aria-label={t("accounts.reorder", { name })}
          {...actions.grip(i.id)}
        >
          <Icon name="grip" size={14} />
        </button>
        {!detailed && (
          <div className="home-act">
            <IconButton icon="eye" label={t("home.show")} disabled={noWindow} tabIndex={tab} onClick={show} />
            {again ? (
              <IconButton
                icon="play"
                label={step ?? t("home.playAgain")}
                disabled={step !== null}
                tabIndex={tab}
                onClick={() => void launchOne(again, returnTarget(i), i.fpsCap)}
              />
            ) : (
              <IconButton
                icon={hidden ? "external" : "minimize"}
                label={hidden ? t("dashboard.restore") : t("dashboard.minimize")}
                disabled={noWindow}
                tabIndex={tab}
                onClick={minimize}
              />
            )}
            {more}
          </div>
        )}
      </ClientPicture>
      {detailed ? (
        <div className="home-info">
          <div className="flex items-center gap-2.5 min-w-0">
            {a && <Avatar account={a} size={32} />}
            <div className="flex-1 min-w-0 flex flex-col">
              <span className="font-medium truncate">{name}</span>
              <span className="flex gap-1 text-[13px] text-fg-2 min-w-0">
                <GameName placeId={i.placeId} home={i.target.kind === "home"} />
                <span className="flex-none tabular-nums">· {uptime(i.startedAt, now)}</span>
              </span>
            </div>
          </div>
          {next && <p className="text-[13px] text-fg-2 truncate">{next}</p>}
          {i.note && !rejoining && <p className="alert text-[13px]">{i.note}</p>}
          {advice && <p className="text-[13px] text-fg-2">{advice.what}</p>}
          {tags.length > 0 && (
            <div className="flex flex-wrap gap-1">
              {tags.map((g) => (
                <span
                  key={g.label}
                  className={`tag ${g.tone === "attention" ? "text-attention" : ""}`}
                  data-tone={g.tone === "busy" ? g.tone : undefined}
                  data-tip={g.tip}
                  tabIndex={g.tip ? tab : undefined}
                >
                  {g.label}
                  {g.tip && <span className="sr-only"> {g.tip}</span>}
                </span>
              ))}
            </div>
          )}
          <Usage id={i.id} />
          <div className="flex gap-1.5 pe-3.5">
            <Button size="md" icon="eye" className="flex-1 min-w-0" disabled={noWindow} tabIndex={tab} onClick={show}>
              {t("home.show")}
            </Button>
            {again ? (
              <Button
                size="md"
                icon="play"
                className="flex-1 min-w-0"
                disabled={step !== null}
                tabIndex={tab}
                onClick={() => void launchOne(again, returnTarget(i), i.fpsCap)}
              >
                <span className="truncate">{step ?? t("home.playAgain")}</span>
              </Button>
            ) : (
              <Button
                size="md"
                icon={hidden ? "external" : "minimize"}
                className="flex-1 min-w-0"
                disabled={noWindow}
                tabIndex={tab}
                onClick={minimize}
              >
                {hidden ? t("dashboard.restore") : t("dashboard.minimize")}
              </Button>
            )}
            {more}
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-0.5 min-w-0 ps-1 pe-5 pb-0.5">
          <span className="font-medium truncate text-[13px]">{a?.username ?? name}</span>
          {i.note && !rejoining && <span className="alert text-[12px]">{i.note}</span>}
          {advice && <span className="text-[12px] text-fg-2 truncate">{advice.what}</span>}
          {next && <span className="sr-only">{next}</span>}
        </div>
      )}
      <SizeHandle
        name={name}
        detailed={detailed}
        tab={tab}
        onSize={(w) => actions.size(i.accountId, w)}
        onSizing={actions.sizing}
      />
    </div>
  );
});
