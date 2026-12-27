import { Activity, lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useQueryClient } from "@tanstack/react-query";
import { LoadFailed, toast } from "../ui/Toast";
import type { Favourite, Instance, LaunchTarget, Settings, VaultStatus } from "../api";
import { qk, useAccounts, useGroups, usePlatformCaps, useSetSettings } from "../data";
import { t } from "../i18n";
import type { Tab as AddTab } from "../features/accounts/AddAccountDialog";
import { SignInAgainHost } from "../features/accounts/SignInAgainDialog";
import { DashboardView } from "../features/dashboard/DashboardView";
import { useHomeTabs } from "../features/dashboard/homeLayout";
import { favouriteAccountIds } from "../features/launch/Favourites";
import { LaunchFlight } from "../features/launch/LaunchButton";
import { lastLaunchAccount, setSessionFps } from "../features/launch/launchQueue";
import { isLive } from "../features/launch/Running";
import { draftFor, EMPTY_DRAFT, type Draft } from "../features/launch/target";
import { jumpTo } from "../features/settings/jumpTo";
import { SeasonSnow } from "../features/season/Snow";
import { useSplashPhase } from "../features/splash/phase";
import {
  markSeenThisRun,
  onReplay,
  opensOnItsOwn,
  REPLAY_BUILD,
  seenThisRun,
  useOnboardingOpen,
} from "../features/onboarding/replay";
import { useMotionOff } from "../ui/motion";
import { Divider, usePanelWidth } from "../ui/Resizer";
import type { SimpleAsk, SimpleTab } from "../features/simple/SimpleView";
import { AdvancedToggle } from "./AdvancedToggle";
import { LiveActivities } from "./LiveActivities";
import { useNavigationRequests, VIEW_NAME, type BrowseRequest, type Request, type View } from "./navigation";
import { AdvancedIsland } from "./shell/AdvancedIsland";
import {
  AccountsView,
  BrowseView,
  CrashesView,
  DebugView,
  DiscordView,
  LaunchView,
  ModsView,
  MonitorView,
  ServersView,
  SettingsView,
  SimpleView,
} from "./shell/lazyViews";
import { SideAccountRail } from "./shell/SideAccountRail";
import { SimpleIsland } from "./shell/SimpleIsland";
import { SIMPLE_NAME } from "./shell/simpleName";
import { useIncomingLinks } from "./shell/useIncomingLinks";
import { usePreloadViews } from "./shell/usePreloadViews";
import { useSameServer } from "./shell/useSameServer";
import { useShellKeys } from "./shell/useShellKeys";
import { useViews } from "./shell/useViews";
import { ViewStage } from "./shell/ViewStage";
import { WarmUp } from "./shell/WarmUp";

const OfferDialog = lazy(() => import("../features/simple/OfferDialog"));
const CommandPalette = lazy(() => import("./CommandPalette"));
const Onboarding = lazy(() => import("../features/onboarding/Onboarding").then((m) => ({ default: m.Onboarding })));
const Tour = lazy(() => import("../features/onboarding/Tour").then((m) => ({ default: m.Tour })));
const AddAccountDialog = lazy(() =>
  import("../features/accounts/AddAccountDialog").then((m) => ({ default: m.AddAccountDialog })),
);

let askSeq = 0;

export function Shell({
  vault,
  settings,
  islandSlot,
  onLock,
}: {
  vault: VaultStatus;
  settings: Settings;
  islandSlot: HTMLElement | null;
  onLock?: () => void;
}) {
  const nav = usePanelWidth("nav", 228, 180, 320);
  const caps = usePlatformCaps();
  const qc = useQueryClient();
  const accounts = useAccounts();
  const groups = useGroups();
  const { view, keptViews, stageRef, still, area, go, openArea } = useViews();
  const motionOff = useMotionOff();
  const [group, setGroup] = useState<number | null>(null);
  const [selected, setSelected] = useState<number | null>(null);
  const [picked, setPicked] = useState<number[]>(() => {
    const id = lastLaunchAccount();
    return id === null ? [] : [id];
  });
  const [sameServer, setSameServer] = useSameServer();
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const homeTabs = useHomeTabs(accounts.data);
  const [serversPlace, setServersPlace] = useState<number | null>(null);
  const [browseAsk, setBrowseAsk] = useState<(BrowseRequest & { n: number }) | null>(null);
  const [adding, setAdding] = useState(false);
  const [addOn, setAddOn] = useState<AddTab>("login");
  const [palette, setPalette] = useState(false);
  const phase = useSplashPhase();
  const setSettings = useSetSettings({ quiet: true });
  const [onboarding, setOnboarding] = useOnboardingOpen(phase === "gone" && !!accounts.data, () =>
    opensOnItsOwn(REPLAY_BUILD, settings.onboarded, accounts.data?.length ?? 0, seenThisRun()),
  );
  const [touring, setTouring] = useState(false);
  useEffect(() => onReplay(() => setOnboarding(true)), [setOnboarding]);
  useEffect(() => {
    if (onboarding && REPLAY_BUILD) markSeenThisRun();
  }, [onboarding]);
  const known = useRef<Set<number> | null>(null);
  const seeded = useRef<number | null>(null);
  const advanced = settings.advancedMode;
  const { mutate: saveMode } = useSetSettings();
  const [tab, setTab] = useState<SimpleTab>("play");
  const [simpleAsk, setSimpleAsk] = useState<SimpleAsk | null>(null);
  const [offer, setOffer] = useState<{ request: Request; open: boolean } | null>(null);
  const onceAdvanced = useRef<Request | null>(null);
  const setAdvanced = (on: boolean, then: Request | null = null) => {
    onceAdvanced.current = then;
    setSimpleAsk(null);
    setOffer(null);
    saveMode({ advancedMode: on });
  };
  const simplePlay = (link?: LaunchTarget) => {
    setTab("play");
    setSimpleAsk({ n: ++askSeq, link });
  };
  const viewName = t(advanced ? VIEW_NAME[view] : SIMPLE_NAME[tab]);

  useEffect(() => {
    document.title = `${viewName} · RoALT`;
  }, [viewName]);

  usePreloadViews(advanced);

  useEffect(() => {
    if (!accounts.data) return;
    const ids = new Set(accounts.data.map((a) => a.id));
    if (known.current && [...ids].some((id) => !known.current?.has(id)))
      qc.invalidateQueries({ queryKey: qk.headshots });
    known.current = ids;
    const valid = accounts.data.filter((a) => a.status === "valid");
    if (valid.length === 1) {
      const only = valid[0].id;
      setPicked((prev) => (prev.some((id) => valid.some((a) => a.id === id)) ? prev : [only]));
    }
  }, [accounts.data, qc]);

  const openAdd = (tab: AddTab = "login") => {
    setAddOn(tab);
    setAdding(true);
  };

  const openServers = (opts: { focus?: string } = {}) => {
    const p = draft.parsed?.text === draft.text ? draft.parsed.value : null;
    const target = p?.kind === "target" ? p.target : null;
    if (target && "placeId" in target && target.placeId !== seeded.current) {
      seeded.current = target.placeId;
      setServersPlace(target.placeId);
    }
    go("servers", opts);
  };

  const route = (r: Request, opts: { focus?: string } = {}) => {
    if (!advanced) {
      if (r.play) simplePlay(r.play);
      else if (r.setting) setOffer({ request: r, open: true });
      else if (r.view === "launch") setTab("play");
      else if (r.view === "dashboard") setTab("running");
      else if (r.view === "settings" && !r.area) setTab("settings");
      else setOffer({ request: r, open: true });
      return;
    }
    if (r.view === "settings" && r.area) return openArea(r.area);
    if (r.browse) setBrowseAsk({ ...r.browse, n: ++askSeq });
    if (r.play) setDraft(draftFor(r.play));
    if (r.view === "servers") openServers(opts);
    else go(r.view, opts);
  };

  const handlers = useRef({ route, advanced });
  handlers.current = { route, advanced };
  useNavigationRequests(useCallback((r: Request) => handlers.current.route(r), []));

  useEffect(() => {
    const next = onceAdvanced.current;
    if (!advanced || !next) return;
    onceAdvanced.current = null;
    if (next.setting) jumpTo(next.setting);
    else handlers.current.route(next);
  }, [advanced]);

  useIncomingLinks(handlers, setDraft);
  useShellKeys({ route, openAdd, advanced, go, simplePlay, setPalette });

  const failed = accounts.error ?? groups.error;
  if (failed)
    return (
      <LoadFailed
        error={failed}
        busy={accounts.isFetching || groups.isFetching}
        onRetry={() => {
          accounts.refetch();
          groups.refetch();
        }}
      />
    );
  if (!accounts.data || !groups.data) return <div className="flex-1" />;

  const showAll = () => {
    go("accounts");
    setGroup(null);
  };
  const launchAs = (ids: number[]) => {
    const currentInstances = qc.getQueryData<Instance[]>(qk.instances) ?? [];
    const live = new Set(currentInstances.filter(isLive).map((i) => i.accountId));
    const valid = ids.filter((id) => !live.has(id) && accounts.data?.some((a) => a.id === id && a.status === "valid"));
    if (valid.length < ids.length) toast(t("app.leftOut", { count: ids.length - valid.length }));
    if (!valid.length) return;
    setPicked(valid);
    if (advanced) go("launch");
    else simplePlay();
  };
  const pickFavourite = (f: Favourite) => {
    setDraft(draftFor(f.target, f.id, f.name));
    const valid = favouriteAccountIds(f, accounts.data ?? []).filter((id) =>
      accounts.data?.some((a) => a.id === id && a.status === "valid"),
    );
    if (valid.length) setPicked(valid);
    if (!advanced) return simplePlay(f.target);
    if (f.options.sameServer) setSameServer(f.options.sameServer);
    if (f.options.fpsCap) setSessionFps(f.options.fpsCap);
    go("launch");
  };

  const drawView = (v: View) =>
    v === "dashboard" ? (
      <DashboardView
        accounts={accounts.data}
        home={homeTabs}
        onAdd={() => openAdd()}
        onImport={() => openAdd("many")}
        onAccounts={showAll}
        onPickFavourite={pickFavourite}
      />
    ) : v === "accounts" ? (
      <AccountsView
        accounts={accounts.data}
        groups={groups.data}
        density={settings.density}
        vaultMode={vault.mode}
        clipboardSeconds={settings.clipboardClearSeconds}
        group={group}
        setGroup={setGroup}
        selected={selected}
        setSelected={setSelected}
        onAdd={() => openAdd()}
        onLaunch={launchAs}
      />
    ) : v === "launch" ? (
      <LaunchView
        accounts={accounts.data}
        picked={picked}
        setPicked={setPicked}
        sameServer={sameServer}
        setSameServer={setSameServer}
        draft={draft}
        setDraft={setDraft}
        onAdd={() => openAdd()}
        onServers={openServers}
        onPickFavourite={pickFavourite}
        onHome={() => go("dashboard")}
        onAccounts={showAll}
        onSettings={() => jumpTo("client")}
      />
    ) : v === "browse" ? (
      <BrowseView accounts={accounts.data} ask={browseAsk} />
    ) : v === "servers" ? (
      <ServersView
        accounts={accounts.data}
        picked={picked}
        setPicked={setPicked}
        place={serversPlace}
        setPlace={setServersPlace}
      />
    ) : v === "monitor" ? (
      <MonitorView accounts={accounts.data} />
    ) : v === "discord" ? (
      <DiscordView />
    ) : v === "mods" ? (
      <ModsView />
    ) : v === "crashes" ? (
      <CrashesView />
    ) : v === "debug" ? (
      <DebugView />
    ) : (
      <SettingsView area={area} />
    );

  const side = advanced && settings.tabLayout === "side";
  return (
    <div className="shell">
      <span className="sr-only" aria-live="polite">
        {viewName}
      </span>
      {phase !== "play" && <SeasonSnow />}
      {islandSlot &&
        phase !== "play" &&
        createPortal(
          <>
            {advanced ? (
              <AdvancedIsland
                view={view}
                accountCount={accounts.data.length}
                live={<LiveActivities accounts={accounts.data} settings={settings} onPick={launchAs} />}
                go={go}
                openServers={openServers}
                showAll={showAll}
              />
            ) : (
              <SimpleIsland
                tab={tab}
                setTab={setTab}
                live={<LiveActivities accounts={accounts.data} settings={settings} onPick={launchAs} />}
              />
            )}
            <AdvancedToggle on={advanced} onChange={setAdvanced} />
          </>,
          islandSlot,
        )}
      <LaunchFlight />
      {side && (
        <>
          <SideAccountRail
            width={nav.width}
            accounts={accounts.data}
            home={homeTabs}
            onHome={view === "dashboard"}
            onOpen={() => go("dashboard")}
            onAdd={() => openAdd()}
          />
          <Divider panel={nav} side="left" label={t("app.sidebarWidth")} />
        </>
      )}
      <div ref={stageRef} className="stage">
        <Suspense fallback={null}>
          {advanced ? (
            <>
              {keptViews.map((v) => (
                <Activity key={v} mode={v === view ? "visible" : "hidden"}>
                  <ViewStage
                    still={still}
                    enter={touring ? "none" : "view-in"}
                    exit={touring || motionOff ? "none" : "view-out"}
                    update="none"
                    default="none"
                  >
                    {drawView(v)}
                  </ViewStage>
                </Activity>
              ))}
              {view === "browse" && (
                <ViewStage
                  key="browse"
                  still={still}
                  enter={touring ? "none" : "view-in"}
                  exit={touring || motionOff ? "none" : "view-out"}
                  update="none"
                  default="none"
                >
                  {drawView("browse")}
                </ViewStage>
              )}
            </>
          ) : (
            <ViewStage
              key="simple"
              still={still}
              enter={touring ? "none" : "view-in"}
              exit={touring || motionOff ? "none" : "view-out"}
              update="none"
              default="none"
            >
              <SimpleView
                tab={tab}
                setTab={setTab}
                ask={simpleAsk}
                accounts={accounts.data}
                picked={picked}
                setPicked={setPicked}
                onAdd={() => openAdd()}
                onAdvanced={() => setAdvanced(true)}
              />
            </ViewStage>
          )}
        </Suspense>
      </div>
      {advanced && <WarmUp draw={drawView} mods={caps.mods} skip={keptViews} />}
      {offer && (
        <Suspense fallback={null}>
          <OfferDialog
            request={offer.request}
            open={offer.open}
            onClose={() => setOffer({ ...offer, open: false })}
            onAdvanced={() => setAdvanced(true, offer.request)}
          />
        </Suspense>
      )}

      {onboarding && (
        <Suspense fallback={null}>
          <Onboarding
            open={onboarding}
            settings={settings}
            accounts={accounts.data}
            onAdd={openAdd}
            onFinish={(tour) => {
              setOnboarding(false);
              if (!settings.onboarded) setSettings.mutate({ onboarded: true });
              setTouring(tour);
            }}
          />
        </Suspense>
      )}
      {touring && (
        <Suspense fallback={null}>
          <Tour simple={!advanced} onClose={() => setTouring(false)} />
        </Suspense>
      )}
      {palette && (
        <Suspense fallback={null}>
          <CommandPalette
            accounts={accounts.data}
            onClose={() => setPalette(false)}
            onView={(view) => route({ view })}
            onPickFavourite={pickFavourite}
            onAdd={() => openAdd()}
            onLock={onLock}
          />
        </Suspense>
      )}
      <SignInAgainHost />
      {adding && (
        <Suspense fallback={null}>
          <AddAccountDialog
            open={adding}
            startOn={addOn}
            firstRun={accounts.data.length === 0}
            group={advanced && view === "accounts" ? group : null}
            onClose={() => setAdding(false)}
            onAdded={(a, into) => {
              if (accounts.data.length === 0) {
                setPicked([a.id]);
                return;
              }
              if (!advanced) {
                setPicked([...picked, a.id]);
                return;
              }
              if (into !== null && into === group) go("accounts");
              else showAll();
              setSelected(a.id);
            }}
          />
        </Suspense>
      )}
    </div>
  );
}
