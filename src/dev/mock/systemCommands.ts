import { allowFrameTiming, fakeMetrics, frameTiming } from "./clientMetrics";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { GPUS } from "./gpuAdapters";
import { mockLinux, mockMac, preview } from "./previewFlags";
import { settings } from "./settings";

let bandwidthActive = false;
const osState: Record<string, { ok: boolean; undo: boolean }> = {
  commit: { ok: false, undo: false },
  powerPlan: { ok: false, undo: false },
  backgroundRecording: { ok: false, undo: false },
};
const osChecks = () =>
  Object.entries(osState).map(([id, c]) => ({
    id,
    ...c,
    params: id === "commit" ? { limitGb: 17.9, ramGb: 15.9 } : {},
  }));

export async function handleSystem(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "instances_metrics":
      return fakeMetrics();
    case "system_usage": {
      const m = fakeMetrics();
      return {
        cpuPct: Math.min(100, 12 + m.reduce((n, x) => n + (x.cpuPct ?? 0), 0)),
        memUsedMb: 7000 + m.reduce((n, x) => n + x.privateMb, 0),
        memTotalMb: 32_768,
      };
    }
    case "own_usage":
      return { cpuPct: 1.2, memoryMb: 310, privateMb: 420, processes: 6 };
    case "cpu_topology":
      return preview.has("hybrid") ? [...Array(8).fill(1), ...Array(8).fill(0)] : [];
    case "gpu_adapters":
      return mockMac || mockLinux ? [] : GPUS;
    case "bandwidth_status":
      if (preview.get("bandwidth") === "error")
        return fail("internal", "Windows didn't say which QoS policies are set.");
      return { kbps: settings.bandwidthKbps, active: settings.bandwidthKbps > 0 && bandwidthActive };
    case "bandwidth_apply":
      await sleep(1500);
      if (args.kbps !== 0 && (args.kbps < 64 || args.kbps > 10_000_000))
        return fail("invalid", "The bandwidth limit must be 0 (none) or 64 to 10000000 kbit/s.");
      if (args.kbps === 1234)
        return fail("invalid", "The bandwidth limit needs admin rights; the prompt was declined.");
      settings.bandwidthKbps = args.kbps;
      bandwidthActive = true;
      return { kbps: settings.bandwidthKbps, active: args.kbps > 0 };
    case "frame_timing_status":
      return frameTiming();
    case "frame_timing_allow":
      await sleep(1200);
      allowFrameTiming();
      return frameTiming();
    case "os_checks":
      return osChecks();
    case "os_fix":
      await sleep(300);
      if (args.id !== "commit") osState[args.id] = args.undo ? { ok: false, undo: false } : { ok: true, undo: true };
      return osChecks();
    default:
      return next(cmd, args);
  }
}
