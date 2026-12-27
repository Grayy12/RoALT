import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { motion } from "motion/react";
import { useInfiniteQuery, useQuery, useQueryClient, type InfiniteData } from "@tanstack/react-query";
import { api, asError, type AccountSummary, type LaunchTarget, type ServerOrder } from "../../api";
import { qk } from "../../data";
import { announce } from "../../ui/a11y";
import { Skeleton } from "../../ui/Bits";
import { Button } from "../../ui/Button";
import { Segmented, Switch } from "../../ui/controls";
import { Input } from "../../ui/Field";
import { Icon } from "../../ui/Icon";
import { Collapse, TWEEN } from "../../ui/motion";
import { friendly } from "../../ui/Toast";
import { t } from "../../i18n";
import { accountName } from "../accounts/shared";
import { useGameDetails } from "../browse/GameDetails";
import { RecentGames } from "../launch/RecentGames";
import { useNow } from "../launch/Running";
import { GameHead, GameHeadGhost } from "./serverBrowser/GameHead";
import { ListEnd } from "./serverBrowser/ListEnd";
import { Sorts } from "./serverBrowser/Sorts";
import { PrivateTable, PublicTable, short, type Pick } from "./ServerTables";
import "./servers.css";

const PAGE = 25;
const SIGNED_IN: ServerOrder[] = ["recommended", "bestLatency"];

export type ServerChoice = {
  target: LaunchTarget | null;
  free: number | null;
  summary: string;
  restricted: boolean;
};

const FadeIn = ({ className, children }: { className?: string; children: ReactNode }) => (
  <motion.div className={className} initial={{ opacity: 0 }} animate={{ opacity: 1 }} transition={TWEEN.fade}>
    {children}
  </motion.div>
);

export function ServerBrowser({
  accounts,
  asker,
  place,
  setPlace,
  onChoice,
  variant = "page",
  onSubmit,
}: {
  accounts: AccountSummary[];
  asker: number | undefined;
  place: number | null;
  setPlace: (placeId: number) => void;
  onChoice: (c: ServerChoice) => void;
  variant?: "page" | "drawer";
  onSubmit?: () => void;
}) {
  const qc = useQueryClient();
  const drawer = variant === "drawer";
  const field = drawer ? "servers-game-drawer" : "servers-game";
  const radio = useId();
  const reasonId = useId();
  const noteId = useId();
  const [text, setText] = useState(place === null ? "" : String(place));
  const [textError, setTextError] = useState<string | null>(null);
  const [view, setView] = useState<"public" | "private">("public");
  const [order, setOrder] = useState<ServerOrder | null>(null);
  const [hideFull, setHideFull] = useState(true);
  const [pick, setPick] = useState<Pick>(null);
  const [loading, setLoading] = useState(false);
  const [nudges, setNudges] = useState(0);
  const details = useGameDetails();
  const [shown, setShown] = useState(place);
  const [asked, setAsked] = useState(asker !== undefined);
  if (place !== shown) {
    setShown(place);
    setText(place === null ? "" : String(place));
    setTextError(null);
    setView("public");
    setPick(null);
  } else if ((asker !== undefined) !== asked) {
    setAsked(asker !== undefined);
    if (order === null && pick?.kind === "public" && asker !== undefined) setOrder("occupancyDesc");
  }

  const valid = accounts.filter((a) => a.status === "valid");
  const asking = asker === undefined ? undefined : accounts.find((a) => a.id === asker);
  const askerName = asking ? accountName(asking) : "";
  const effOrder: ServerOrder = order ?? (asker !== undefined ? "bestLatency" : "occupancyDesc");
  const signedIn = SIGNED_IN.includes(effOrder);
  const needsAccount = asker === undefined && signedIn;
  const locked = (o: ServerOrder) => asker === undefined && SIGNED_IN.includes(o);

  const game = useQuery({
    queryKey: qk.game(place),
    queryFn: () => api.gameInfo(place!),
    enabled: place !== null,
    staleTime: (q) => (q.state.data?.iconUrl ? Infinity : 0),
  });
  const g = game.data;
  const waiting = place !== null && game.isPending;
  const pubKey = [...qk.servers, place, effOrder, hideFull, signedIn ? asker : null];
  const pub = useInfiniteQuery({
    queryKey: pubKey,
    queryFn: ({ pageParam }) =>
      needsAccount
        ? Promise.reject({ kind: "invalid", message: t("servers.needAccountSort") })
        : api.serversList(place!, effOrder, hideFull, PAGE, pageParam ?? undefined, asker),
    initialPageParam: null as string | null,
    getNextPageParam: (p) => p.nextCursor,
    enabled: !!g && view === "public" && !needsAccount,
  });
  const privKey = [...qk.privateServers, place, asker];
  const priv = useInfiniteQuery({
    queryKey: privKey,
    queryFn: ({ pageParam }) => api.privateServersList(place!, asker!, pageParam ?? undefined),
    initialPageParam: null as string | null,
    getNextPageParam: (p) => p.nextCursor,
    enabled: !!g && view === "private" && asker !== undefined,
  });
  const list = view === "public" ? pub : priv;

  const servers = [...new Map(pub.data?.pages.flatMap((p) => p.servers.map((s) => [s.id, s] as const)) ?? []).values()];
  const privates = priv.data?.pages.flatMap((p) => p.servers) ?? [];
  const count = view === "public" ? servers.length : privates.length;
  const joinRestricted = !!priv.data?.pages.some((p) => p.joinRestricted);

  const pubPick = pick?.kind === "public" ? pick.id : null;
  const privPick = pick?.kind === "private" ? privates.find((s) => s.vipServerId === pick.id) : undefined;
  const room = pubPick ? servers.find((s) => s.id === pubPick) : privPick;
  const free = room ? Math.max(0, room.maxPlayers - room.playing) : null;
  const target: LaunchTarget | null =
    place === null
      ? null
      : pubPick
        ? { kind: "server", placeId: place, jobId: pubPick }
        : privPick?.accessCode
          ? { kind: "privateAccess", placeId: place, accessCode: privPick.accessCode }
          : null;
  const summary = pubPick
    ? free === null
      ? short(pubPick)
      : t("servers.summaryFree", { name: short(pubPick), count: free })
    : privPick
      ? t("servers.summaryFree", { name: privPick.name || t("servers.privateServer"), count: free ?? 0 })
      : t("servers.noServerPicked");
  const choice: ServerChoice = { target, free, summary, restricted: !!privPick && joinRestricted };
  const report = useRef(onChoice);
  report.current = onChoice;
  const said = JSON.stringify(choice);
  useEffect(() => {
    report.current(choice);
  }, [said]);

  const loads = useRef(0);
  useEffect(() => () => void loads.current++, []);

  async function load(e: FormEvent) {
    e.preventDefault();
    if (loading) return;
    const mine = ++loads.current;
    const p = await api.targetParse(text).catch(() => null);
    if (mine !== loads.current) return;
    const tgt = p?.kind === "target" ? p.target : null;
    if (!tgt || tgt.kind === "followUser" || tgt.kind === "home") {
      setTextError(p && "reason" in p ? p.reason : t("servers.pasteLink"));
      return;
    }
    setLoading(true);
    try {
      const id = "placeId" in tgt ? tgt.placeId : await api.targetPlace(tgt, asker);
      if (mine !== loads.current) return;
      if (id === place && g && !g.iconUrl) void game.refetch();
      setShown(id);
      setPlace(id);
      setTextError(null);
      setView("public");
      setPick(tgt.kind === "server" ? { kind: "public", id: tgt.jobId } : null);
    } catch (e) {
      if (mine === loads.current) setTextError(friendly(asError(e)));
    } finally {
      if (mine === loads.current) setLoading(false);
    }
  }

  const refresh = () => {
    qc.setQueryData<InfiniteData<unknown>>(
      view === "public" ? pubKey : privKey,
      (d) => d && { pages: d.pages.slice(0, 1), pageParams: d.pageParams.slice(0, 1) },
      { updatedAt: list.dataUpdatedAt },
    );
    void list.refetch();
  };

  const pickOrder = (o: ServerOrder) => {
    if (!locked(o)) return setOrder(o);
    setNudges((n) => n + 1);
    announce(t("servers.needAccountSort"));
  };

  const submitKeys = (e: KeyboardEvent) => {
    if (!onSubmit || e.key !== "Enter" || !(e.ctrlKey || e.metaKey)) return;
    e.preventDefault();
    e.stopPropagation();
    onSubmit();
  };

  const gameError = game.error && asError(game.error);
  const firstPage = (q: { isPending: boolean; isFetching: boolean }) => q.isPending && q.isFetching;
  const status = waiting
    ? t("servers.loadingGame")
    : !g
      ? ""
      : list.isFetching
        ? t("servers.loadingServers")
        : list.isSuccess
          ? t("servers.serversListed", { count })
          : "";
  const shake = nudges ? (nudges % 2 ? "shake" : "shake2") : "";

  const listing =
    view === "public" ? (
      needsAccount && !pub.data ? (
        <div className="grid place-items-center gap-4 py-10 px-6 text-center">
          <p id={reasonId} className={`flex items-center gap-2 text-fg-2 ${shake}`}>
            <Icon name="lock" size={14} />
            {t("servers.needAccountSort")}
          </p>
          <Button
            size="md"
            onClick={(e) => {
              const srv = e.currentTarget.closest(".srv")!;
              flushSync(() => setOrder("occupancyDesc"));
              [...srv.querySelectorAll<HTMLElement>(".srv-sorts [aria-pressed=true], .srv-sort-menu")]
                .find((el) => el.checkVisibility())
                ?.focus();
            }}
          >
            {t("servers.sortBy", { order: t("servers.orderMostFull") })}
          </Button>
        </div>
      ) : (
        <>
          {effOrder === "bestLatency" && servers.length > 0 && (
            <p className="meta px-5 pt-3">{t("servers.samePcNote")}</p>
          )}
          <PublicTable
            servers={firstPage(pub) ? null : servers}
            placeId={place}
            pick={pubPick}
            fastest={effOrder === "bestLatency"}
            radio={radio}
            onPick={(id) => setPick({ kind: "public", id })}
          />
        </>
      )
    ) : asker === undefined ? (
      <p id={noteId} className="py-10 px-6 text-center text-fg-2">
        {valid.length ? t("servers.pickAccountPrivate") : t("servers.noValidAccount")}
      </p>
    ) : (
      <>
        <p className="meta px-5 pt-3">{t("servers.asName", { name: askerName })}</p>
        {joinRestricted && <p className="alert mx-5 mt-2">{t("servers.noJoin", { name: askerName })}</p>}
        <PrivateTable
          servers={firstPage(priv) ? null : privates}
          pick={privPick?.vipServerId ?? null}
          radio={radio}
          onPick={(id) => setPick({ kind: "private", id })}
        />
      </>
    );

  return (
    <>
      <div className="srv flex-1 flex flex-col gap-4" onKeyDown={submitKeys}>
        <div className="srv-head">
          <FadeIn key={g?.placeId ?? (waiting ? "wait" : "none")} className="flex-[1_1_320px] min-w-0">
            {g ? (
              <GameHead game={g} drawer={drawer} onDetails={drawer ? undefined : () => details.open(g.placeId)} />
            ) : (
              <>
                {waiting && <GameHeadGhost drawer={drawer} />}
                {!drawer && <h1 className={waiting ? "sr-only" : "page-title"}>{t("servers.title")}</h1>}
              </>
            )}
          </FadeIn>
          <form
            className={`flex flex-col min-w-[220px] ${drawer ? "flex-[1_1_320px]" : "ms-auto flex-[0_1_320px]"}`}
            onSubmit={(e) => void load(e)}
          >
            <div className="flex gap-2">
              <label htmlFor={field} className="sr-only">
                {t("servers.gameInput")}
              </label>
              <Input
                id={field}
                mono
                autoFocus={!drawer && place === null}
                data-find={drawer ? undefined : ""}
                className="flex-1 min-w-0"
                placeholder={t("servers.gameInput")}
                autoComplete="off"
                value={text}
                invalid={!!textError}
                aria-describedby={textError ? `${field}-error` : undefined}
                onChange={(e) => {
                  setText(e.target.value);
                  setTextError(null);
                }}
              />
              <Button type="submit" busy={loading} aria-disabled={loading || undefined}>
                {t("servers.load")}
              </Button>
            </div>
            <Collapse open={!!textError}>
              <p id={`${field}-error`} role="alert" className="alert text-[13px] pt-1.5">
                {textError}
              </p>
            </Collapse>
          </form>
        </div>

        {place === null ? (
          <div className="empty flex-1 content-center">
            <Icon name="servers" size={22} className="text-fg-3" />
            <p>{t("servers.pastePrompt")}</p>
            <RecentGames onPick={setPlace} />
          </div>
        ) : waiting ? (
          <>
            <div aria-hidden="true" className="flex items-center gap-3">
              <Skeleton width={148} height={34} radius={999} />
              <div className="srv-sorts">
                <Skeleton width={360} height={34} radius={999} />
              </div>
            </div>
            <div className="panel srv-panel scroll flex-1 min-h-[160px] px-2 pb-2">
              <PublicTable servers={null} placeId={null} pick={null} fastest={false} radio={radio} onPick={() => {}} />
            </div>
          </>
        ) : !g ? (
          <div className="empty flex-1 content-center">
            <p role="alert" className="alert">
              {gameError?.kind === "notFound" ? t("servers.noGame") : gameError && friendly(gameError)}
            </p>
            {gameError?.kind !== "notFound" && (
              <Button
                size="md"
                icon="refresh"
                busy={game.isFetching}
                aria-disabled={game.isFetching || undefined}
                onClick={() => !game.isFetching && void game.refetch()}
              >
                {t("common.tryAgain")}
              </Button>
            )}
          </div>
        ) : (
          <>
            <FadeIn className="flex flex-col">
              <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                <Segmented
                  label={t("servers.serverType")}
                  value={view}
                  options={[
                    { value: "public", label: t("servers.public") },
                    { value: "private", label: t("servers.private") },
                  ]}
                  onChange={(v) => {
                    setView(v);
                    setPick(null);
                  }}
                />
                {view === "public" && (
                  <>
                    <Sorts
                      value={effOrder}
                      locked={locked}
                      reasonId={reasonId}
                      fastestFor={asking?.username}
                      onPick={pickOrder}
                    />
                    <label className="flex items-center gap-2.5 text-[13px] font-medium text-fg-2">
                      <Switch label={t("servers.hideFullServers")} checked={hideFull} onChange={setHideFull} />
                      <span aria-hidden="true">{t("servers.hideFull")}</span>
                    </label>
                  </>
                )}
                <span className="flex items-center gap-3 ms-auto">
                  <span className="srv-updated meta tabular-nums">
                    {list.isFetching
                      ? t("common.loading")
                      : list.dataUpdatedAt > 0 && <Updated at={list.dataUpdatedAt} />}
                  </span>
                  <Button
                    size="md"
                    icon="refresh"
                    busy={list.isFetching}
                    aria-disabled={list.isFetching || undefined}
                    disabled={asker === undefined && (view === "private" || needsAccount)}
                    onClick={() => !list.isFetching && refresh()}
                  >
                    {t("servers.refresh")}
                  </Button>
                </span>
              </div>
              <Collapse open={view === "public" && asker === undefined && !needsAccount}>
                <p id={reasonId} className={`srv-sorts-why px-1 pt-2.5 text-[13px] text-fg-3 ${shake}`}>
                  <span className="inline-flex items-center gap-2">
                    <Icon name="lock" size={13} />
                    {t("servers.needAccountSort")}
                  </span>
                </p>
              </Collapse>
            </FadeIn>

            <div className="panel srv-panel scroll flex-1 min-h-[160px] px-2 pb-2">
              <FadeIn key={JSON.stringify(view === "public" ? pubKey : privKey)}>
                {listing}
                <ListEnd
                  list={list}
                  empty={count === 0}
                  emptyText={
                    view === "private"
                      ? t("servers.noPrivate", { name: askerName })
                      : hideFull
                        ? t("servers.noRoom")
                        : t("servers.noServers")
                  }
                  locked={view === "public" && needsAccount}
                  pageSize={PAGE}
                  onRefresh={refresh}
                />
              </FadeIn>
            </div>
          </>
        )}
        <span role="status" className="sr-only">
          {status}
        </span>
      </div>
      {!drawer && details.dialog}
    </>
  );
}

function Updated({ at }: { at: number }) {
  const s = Math.max(0, Math.round((useNow(1000) - at) / 1000));
  return <>{s < 60 ? t("servers.updatedSec", { s }) : t("servers.updatedMin", { m: Math.floor(s / 60) })}</>;
}
