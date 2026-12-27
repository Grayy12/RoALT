import type { Instance } from "../../api";
import { accounts, changed, find } from "./accounts";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { endInstance, instances, instancesChanged, setInstances } from "./instances";
import { launch } from "./launchCommands";
import { preview } from "./previewFlags";
import { settings } from "./settings";
import { tunerStatus } from "./tunerStatus";

const remember = (i: Instance) => {
  const a = find(i.accountId);
  if (!a) return;
  const plain =
    i.limits.cpuCap === null &&
    !i.limits.eco &&
    i.limits.trimEveryMin === null &&
    i.limits.affinity === null &&
    i.antiAfk;
  a.clientLimits = plain ? null : { limits: { ...i.limits }, antiAfk: i.antiAfk };
  changed();
};

export async function handleInstances(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "instances_list":
      if (preview.get("instances") === "slow") await sleep(2500);
      if (preview.get("instances") === "fail") return fail("internal", "Couldn't read the running clients.");
      {
        const tuner = tunerStatus();
        const running = !["off", "noMain", "mainNotRunning", "mainHeld"].includes(tuner.phase);
        const tuned = (id: string) => {
          const a = settings.tuner.mode === "auto" && running ? tuner.alts.find((x) => x.instanceId === id) : undefined;
          return a && (a.level > 0 || a.exempt) ? { level: a.level, cap: a.cap, exempt: a.exempt } : null;
        };
        return structuredClone(instances).map((i) =>
          settings.tuner.mode === "auto" && accounts.find((a) => a.id === i.accountId)?.main
            ? { ...i, appliedLimits: { cpuCap: null, eco: false, trimEveryMin: null, affinity: null, boost: true } }
            : { ...i, tuned: tuned(i.id) },
        );
      }
    case "instance_close":
      await sleep(600);
      endInstance(args.id, "Closed");
      return null;
    case "instance_move": {
      const i = instances.find((x) => x.id === args.id);
      if (!i) return fail("notFound", "Not found.");
      await sleep(600);
      endInstance(i.id, "Closed");
      return launch({ accountId: i.accountId, target: args.target, fpsCap: args.fpsCap });
    }
    case "instances_close_all":
      await sleep(900);
      instances.forEach((i) => endInstance(i.id, "Closed"));
      return null;
    case "instance_set_limits": {
      const i = instances.find((x) => x.id === args.id && x.state !== "exited");
      if (!i) return fail("notFound", "Not found.");
      if (args.limits.affinity === 0) return fail("invalid", "Pick at least one CPU core.");
      i.limits = args.limits;
      remember(i);
      instancesChanged();
      return null;
    }
    case "instances_apply_limits": {
      if (args.limits.affinity === 0) return fail("invalid", "Pick at least one CPU core.");
      const live = instances.filter((x) => x.state !== "exited");
      live.forEach((i) => (i.limits = args.limits));
      instancesChanged();
      return live.length;
    }
    case "instance_set_anti_afk": {
      const i = instances.find((x) => x.id === args.id && x.state !== "exited");
      if (!i) return fail("notFound", "Not found.");
      i.antiAfk = args.enabled;
      remember(i);
      instancesChanged();
      return null;
    }
    case "accounts_set_anti_afk": {
      for (const id of args.ids as number[]) {
        const a = find(id);
        if (!a) continue;
        a.clientLimits = {
          limits: a.clientLimits?.limits ?? { cpuCap: null, eco: false, trimEveryMin: null, affinity: null },
          antiAfk: args.enabled,
        };
        for (const i of instances.filter((x) => x.accountId === id && x.state !== "exited")) {
          i.antiAfk = args.enabled;
          remember(i);
        }
      }
      changed();
      instancesChanged();
      return null;
    }
    case "instance_take_control": {
      const i = instances.find((x) => x.id === args.id && x.state !== "exited");
      if (!i) return fail("notFound", "Not found.");
      i.held = args.on;
      if (args.on) i.micro = false;
      instancesChanged();
      return null;
    }
    case "instance_trim":
      await sleep(300);
      return instances.some((x) => x.id === args.id && x.state !== "exited")
        ? [840, 210]
        : fail("notFound", "Not found.");
    case "instance_stop_relaunch": {
      const i = instances.find((x) => x.id === args.id);
      if (i) {
        i.relaunching = false;
        i.relaunchProblem = null;
      }
      instancesChanged();
      return null;
    }
    case "instances_retry_relaunch":
      for (const i of instances.filter((x) => x.relaunching)) {
        i.relaunching = false;
        i.relaunchProblem = null;
        i.state = "joining";
        setTimeout(() => {
          i.state = "inGame";
          instancesChanged();
        }, 2000);
      }
      instancesChanged();
      return null;
    case "preflight":
      return instances.some((x) => x.state !== "exited")
        ? [
            { id: "signIn", level: "fail", detail: null, count: 2 },
            { id: "rejoin", level: "warn", detail: null, count: null },
          ]
        : [];
    case "relaunch_outage":
      return preview.has("outage") ? Date.now() - 600_000 : null;
    case "mock_trouble": {
      const i = instances.find((x) => x.state === "inGame");
      if (i) {
        i.state = "disconnected";
        i.relaunching = true;
        i.relaunchProblem = "Couldn't reach Roblox. Check your connection and try again.";
        instancesChanged();
      }
      return null;
    }
    case "instances_clear_ended":
      setInstances(instances.filter((i) => i.state !== "exited"));
      instancesChanged();
      return null;
    default:
      return next(cmd, args);
  }
}
