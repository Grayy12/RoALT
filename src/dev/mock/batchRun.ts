import type { BulkProgress, BulkRequest, BulkStage, Instance, LaunchTarget } from "../../api";
import { changed, EXPIRED, find } from "./accounts";
import { batch, batchCancel, bulkChanged, setBatch, setBatchCancel } from "./batchProgress";
import { track } from "./clientLifecycle";
import { sleep } from "./clock";
import { fail } from "./commandHandler";
import { instances } from "./instances";
import { placeOfTarget } from "./launchTargets";
import { multiStatus, retakeLock, singleton } from "./multiInstance";
import { fakeServers } from "./servers";

async function runBatch(b: BulkProgress, fpsCap: number | null) {
  const until = async (ok: () => boolean, ms: number) => {
    for (const end = Date.now() + ms; Date.now() < end && !ok();) await sleep(200);
  };
  let target = b.target;
  let follow = b.sameServer === "followFirst" && target.kind === "place";
  if (b.sameServer === "pickFirst" && target.kind === "place") {
    await sleep(600);
    const fits = fakeServers(target.placeId)
      .filter((s) => s.playing + b.items.length < s.maxPlayers)
      .sort((x, y) => y.playing - x.playing)[0];
    if (fits) {
      b.jobId = fits.id;
      target = { kind: "server", placeId: target.placeId, jobId: fits.id };
    } else {
      follow = true;
      b.note = "No server had room for everyone, so the rest follow the first account.";
    }
  }
  const spread =
    !["off", "pickFirst", "followFirst"].includes(b.sameServer) && target.kind === "place"
      ? fakeServers(target.placeId)
          .filter((s) => s.playing + 2 <= s.maxPlayers)
          .map((s) => s.id)
      : null;
  let prev: Instance | null = null;
  for (const item of b.items) {
    if (prev) {
      const p: Instance = prev;
      await until(() => p.state !== "starting" || batchCancel, 30_000);
      await until(() => batchCancel, b.delayMs - 1000 + Math.random() * 2000);
    }
    if (batchCancel) break;
    item.stage = { kind: "ticket" };
    bulkChanged();
    await sleep(800);
    const a = find(item.accountId);
    if (!a || a.username === "afk_unit_1") {
      if (a) {
        a.status = "invalid";
        changed();
      }
      item.stage = { kind: "failed", message: EXPIRED };
      bulkChanged();
      continue;
    }
    retakeLock();
    const job = spread?.shift();
    const own: LaunchTarget =
      job && target.kind === "place" ? { kind: "server", placeId: target.placeId, jobId: job } : target;
    const i = track(
      a.id,
      14000 + Math.floor(Math.random() * 9000),
      own,
      placeOfTarget(own),
      a.username === "studio_nova",
      0,
      fpsCap,
    );
    item.instanceId = i.id;
    item.stage = { kind: "starting" };
    bulkChanged();
    if (!prev && follow && target.kind === "place") {
      await until(() => batchCancel || i.jobId !== null || i.state === "exited", 10_000);
      if (batchCancel) break;
      if (i.jobId) {
        b.jobId = i.jobId;
        target = { kind: "server", placeId: target.placeId, jobId: i.jobId };
      } else b.note = "Couldn't read the first account's server, so the rest join the game as given.";
    }
    prev = i;
  }
  const settling = (s: BulkStage) => s.kind === "ticket" || s.kind === "starting" || s.kind === "joining";
  if (!batchCancel) await until(() => batchCancel || !b.items.some((x) => settling(x.stage)), 120_000);
  if (batchCancel) {
    for (const item of b.items)
      if (item.stage.kind === "queued" || item.stage.kind === "ticket") item.stage = { kind: "cancelled" };
    b.stopped = "Cancelled";
  }
  b.done = true;
  bulkChanged();
}

export function startBatch(r: BulkRequest) {
  const ids = r.accountIds;
  if (ids.length === 0) return fail("invalid", "Pick at least one account.");
  if (new Set(ids).size !== ids.length) return fail("invalid", "An account is in the list twice.");
  for (const id of ids) {
    const a = find(id);
    if (!a) return fail("notFound", "Not found.");
    if (a.status !== "valid") return fail("invalid", `${a.alias || a.displayName} can't launch: sign in to it again.`);
    if (a.standing === "banned") return fail("invalid", `${a.alias || a.displayName} can't launch: Roblox banned it.`);
    const live = instances.some(
      (i) => i.accountId === id && ["starting", "joining", "inGame", "atHome"].includes(i.state),
    );
    if (live)
      return fail("invalid", `${a.alias || a.displayName} is already running. Untick it or close its client first.`);
  }
  if (batch && !batch.done) return fail("invalid", "A batch is already running.");
  retakeLock();
  if (ids.length > 1 && !singleton.lockHeld)
    return fail("invalid", multiStatus().message ?? "Turn on multi-instance to launch several accounts.");
  setBatchCancel(false);
  const started: BulkProgress = {
    batchId: crypto.randomUUID(),
    target: r.target,
    sameServer: r.sameServer,
    delayMs: Math.min(60_000, Math.max(2000, r.delayMs)),
    jobId: null,
    items: ids.map((accountId) => ({
      accountId,
      userId: find(accountId)?.userId ?? 0,
      stage: { kind: "queued" },
      instanceId: null,
    })),
    stopped: null,
    done: false,
    note: null,
  };
  setBatch(started);
  bulkChanged();
  void runBatch(started, r.fpsCap || null);
  return Promise.resolve(started.batchId);
}
