import { accounts } from "./accounts";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { fakeGame } from "./games";
import { placeOfTarget } from "./launchTargets";
import { gameRules, perfParse, perfProfile, setGameRules } from "./performanceProfiles";
import { settings } from "./settings";
import { MEASURING, tunerState } from "./tunerState";

const measuredRooms = new Set<string>();
const dismissedInsights = new Set<string>();
let lastProfile: string | null = null;

export async function handlePerformance(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "performance_profile":
      return perfProfile(args.previewFps);
    case "performance_export":
      lastProfile = perfProfile(args.previewFps);
      return null;
    case "performance_read":
    case "performance_parse": {
      const r = perfParse(cmd === "performance_parse" ? args.text : (lastProfile ?? perfProfile(15)));
      return typeof r === "string" ? fail("invalid", r) : r;
    }
    case "game_rules":
      return [...gameRules].sort((a, b) => a.name.localeCompare(b.name));
    case "game_rule_set": {
      const placeId = placeOfTarget(args.target);
      if (placeId === null || args.target.kind === "shareLink")
        return fail("invalid", "Pick a game, not a player or a share link.");
      const { universeId, name } = fakeGame(placeId);
      const { trimEveryMin, autoSpread, fairCap, memThrottle, previewFps, ...profile } = args.profile;
      const rule = { universeId, name, profile };
      setGameRules([...gameRules.filter((r) => r.universeId !== universeId), rule]);
      return rule;
    }
    case "game_rule_remove":
      setGameRules(gameRules.filter((r) => r.universeId !== args.universeId));
      return null;
    case "performance_benchmark": {
      if (tunerState.checkRun) return fail("invalid", MEASURING);
      await sleep(2000);
      if (args.target === 13)
        return fail("internal", "Windows stopped answering about the clients' memory. Try again.");
      const n = args.target ?? 5;
      if (args.preset) measuredRooms.add(args.preset);
      return {
        saved: args.preset ?? null,
        bench: {
          cores: 8,
          ramMb: 16_384,
          clients: 5,
          background: 4,
          perMb: 1400,
          peakPrivateMb: 1900,
          perCores: 0.6,
          freeCores: 1.2,
          underLimits: false,
          otherMb: 3000,
          otherCores: 0.6,
          gpuPeak: 42,
          caps: "unknown",
          memRestarts: 0,
          longCrashes: 0,
        },
        advice: {
          n,
          tier: "tight",
          ramRatio: 0.61,
          cpuRatio: 0.45,
          room: 7,
          suggestions: [
            { id: "fpsCap", params: { fps: 20 }, profile: { fpsCap: 20 } },
            { id: "minimizeOnLaunch", params: { n }, profile: { minimizeOnLaunch: true } },
            { id: "muteOnLaunch", params: { n }, profile: { muteOnLaunch: true } },
            {
              id: "adaptive",
              params: { cap: 25 },
              profile: {
                adaptive: { enabled: true, background: { cpuCap: 25, eco: true, trimEveryMin: null, affinity: null } },
              },
            },
            { id: "trimEveryMin", params: { min: 30 }, profile: { trimEveryMin: 30 } },
            { id: "previewFps", params: { fps: 15 }, profile: { previewFps: 15 } },
          ],
        },
      };
    }
    case "performance_insights":
      return [
        {
          id: "idleKick",
          key: "idleKick:4410028153",
          params: { n: 3, minutes: 10.5 },
          placeId: 4410028153,
          groupId: null,
          antiAfk: { enabled: true, intervalMin: 9 },
          profile: null,
          accountIds: [],
        },
        {
          id: "groupMemory",
          key: "groupMem:2",
          params: { n: 4 },
          placeId: null,
          groupId: 2,
          antiAfk: null,
          profile: {
            lowGraphics: true,
            lighterRendering: true,
            renderFlags: { ...settings.renderFlags, texture: "lowest" },
          },
          accountIds: accounts.filter((a) => a.groupIds.includes(2)).map((a) => a.id),
        },
      ].filter((i) => !dismissedInsights.has(i.key));
    case "insight_dismiss":
      dismissedInsights.add(args.key);
      return null;
    case "performance_specs":
      await sleep(300);
      return {
        cpu: "AMD Ryzen 5 5600 6-Core Processor",
        threads: 12,
        ramMb: 16_384,
        gpu: "NVIDIA GeForce RTX 3060",
        vramMb: 12_288,
        integrated: false,
        rooms: { maxAlts: 18, balanced: 12, defaults: 7 },
        source: {
          maxAlts: measuredRooms.has("maxAlts") ? "bench" : "guess",
          balanced:
            tunerState.checkDone?.check.verdict === "costs"
              ? "tuner"
              : measuredRooms.has("balanced")
                ? "bench"
                : "guess",
          defaults: measuredRooms.has("defaults") ? "bench" : "guess",
        },
      };
    default:
      return next(cmd, args);
  }
}
