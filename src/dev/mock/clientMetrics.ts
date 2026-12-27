import { instances } from "./instances";
import { preview } from "./previewFlags";
import { settings } from "./settings";

let frameAccess: "none" | "allowed" | "yes" = "yes";
if (preview.get("frames") === "denied") frameAccess = "none";
export const allowFrameTiming = () => {
  frameAccess = "allowed";
};

export const frameTiming = () =>
  frameAccess === "none"
    ? "needsAccess"
    : frameAccess === "allowed"
      ? "signOut"
      : !settings.frameTiming
        ? "idle"
        : instances.some((i) => i.state !== "exited")
          ? "on"
          : "idle";

export function fakeMetrics() {
  const t = Date.now() / 1000;
  return instances
    .filter((i) => i.state !== "exited")
    .map((i, n) => {
      const age = (Date.now() - i.startedAt) / 1000;
      const leak = i.accountId === 2 ? age * 4 : 0;
      const wave = (p: number) => (Math.sin(t / p + n * 1.7) + 1) / 2;
      const capped = i.limits.cpuCap ?? 100;
      return {
        instanceId: i.id,
        pid: i.pid,
        cpuPct: age < 2 ? null : Math.min(capped, 2 + 9 * wave(7) + 3 * Math.random()) * (i.limits.eco ? 0.7 : 1),
        memoryMb: 600 + 250 * wave(23) + leak * 0.8,
        privateMb: 900 + 120 * wave(31) + leak,
        readBps: age < 2 ? null : 20_000 + 400_000 * wave(5) * Math.random(),
        writeBps: age < 2 ? null : 5_000 + 60_000 * wave(9),
        gpuPct: age < 2 ? null : 1 + 6 * wave(11),
        gpuMemMb: 190 + 40 * wave(29),
        fps: frameTiming() !== "on" || age < 20 || i.accountId === 3 ? null : (i.limits.eco ? 20 : 58) + 4 * wave(13),
        fpsLow:
          frameTiming() !== "on" || age < 20 || i.accountId === 3 ? null : (i.limits.eco ? 12 : 41) + 6 * wave(17),
        frameWhy:
          frameTiming() === "idle" || (frameTiming() === "on" && age < 20)
            ? null
            : frameTiming() === "on"
              ? i.accountId === 3
                ? ("noDxgi" as const)
                : null
              : ("noAccess" as const),
      };
    });
}
