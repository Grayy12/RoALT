import type { JoinCandidate, LaunchTarget } from "../../api";
import { accounts, changed, find } from "./accounts";
import { batch, setBatchCancel } from "./batchProgress";
import { startBatch } from "./batchRun";
import { track } from "./clientLifecycle";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { instances } from "./instances";
import { parseTarget, placeOfTarget } from "./launchTargets";
import { retakeLock } from "./multiInstance";
import { FRIENDS, presenceOf } from "./presence";
import { preview } from "./previewFlags";
import { INSTALLING, installing } from "./robloxInstall";
import { MEASURING, tunerState } from "./tunerState";

let pendingLink: LaunchTarget | null = null;
const linkArg = preview.get("link");
const linked = linkArg ? parseTarget(linkArg) : null;
if (linked?.kind === "target" && (linked.target.kind === "place" || linked.target.kind === "server"))
  pendingLink = linked.target;

export async function launch(args: Args) {
  if (installing) return fail("invalid", INSTALLING);
  if (tunerState.checkRun) return fail("invalid", MEASURING);
  if (args.fpsCap && args.fpsCap < 5) return fail("invalid", "The FPS cap must be 0 (off) or 5 to 360.");
  if (batch && !batch.done) return fail("invalid", "A batch is still running.");
  await sleep(1200);
  const a = find(args.accountId);
  if (!a) return fail("notFound", "Not found.");
  if (instances.some((i) => i.accountId === a.id && ["starting", "joining", "inGame", "atHome"].includes(i.state)))
    return fail("invalid", `${a.alias || a.displayName} is already running. Close its client first.`);
  if (a.username === "afk_unit_1") {
    a.status = "invalid";
    changed();
    return fail("cookieInvalid", "This cookie is not valid or has expired. Sign in again.");
  }
  retakeLock();
  const pid = 14000 + Math.floor(Math.random() * 9000);
  track(a.id, pid, args.target, placeOfTarget(args.target), a.username === "studio_nova", 0, args.fpsCap || null);
  return {
    accountId: a.id,
    pid,
    browserTrackerId: Math.floor(Math.random() * 1e12),
    placeId: placeOfTarget(args.target),
    startedAt: Date.now(),
    viaBootstrapper: a.username === "studio_nova",
    warning:
      args.target.kind === "shareLink" && args.target.code.startsWith("0")
        ? "This share link has expired, so Roblox may refuse the join."
        : null,
    fpsCap: args.fpsCap || null,
  };
}

export async function handleLaunching(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "target_parse":
      return parseTarget(String(args.input ?? ""));
    case "take_pending_link": {
      const link = pendingLink;
      pendingLink = null;
      return link;
    }
    case "user_lookup": {
      await sleep(400);
      const name = String(args.name ?? "")
        .trim()
        .replace(/^@/, "");
      if (!name) return fail("invalid", "Type a Roblox username.");
      if (/nobody/i.test(name)) return fail("invalid", `No Roblox user is called "${name}".`);
      const known = [...accounts, ...FRIENDS].find((x) => x.username.toLowerCase() === name.toLowerCase());
      return known
        ? { userId: known.userId, username: known.username, displayName: known.displayName }
        : { userId: 7000000000 + name.length * 7919, username: name, displayName: name.replace(/_/g, " ") };
    }
    case "launch":
      return launch(args);
    case "join_candidates": {
      await sleep(500);
      if (!find(args.accountId)) return fail("notFound", "Not found.");
      const mine = accounts
        .filter((a) => a.id !== args.accountId && a.status === "valid")
        .map((a): JoinCandidate => ({
          userId: a.userId,
          username: a.username,
          displayName: a.displayName,
          accountId: a.id,
          presence: presenceOf(a),
        }));
      return structuredClone([...FRIENDS, ...mine]);
    }
    case "bulk_launch":
      if (installing) return fail("invalid", INSTALLING);
      if (tunerState.checkRun) return fail("invalid", MEASURING);
      await sleep(300);
      return startBatch(args.request);
    case "bulk_cancel":
      if (!batch || batch.batchId !== args.batchId) return fail("notFound", "That batch isn't running.");
      if (!batch.done) setBatchCancel(true);
      return null;
    case "bulk_current":
      return batch && structuredClone(batch);
    default:
      return next(cmd, args);
  }
}
