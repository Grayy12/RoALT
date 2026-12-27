import { emit } from "@tauri-apps/api/event";
import type { BenchRequest } from "../../bindings/BenchRequest";
import type { BenchStatus } from "../../bindings/BenchStatus";
import type { Args, NextHandler } from "./commandHandler";

let benchState: BenchStatus = { running: false, phase: "idle", clients: 0, planned: 0 };

export async function handleBench(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "bench_status":
      return { ...benchState };
    case "bench_start": {
      const request = args.request as BenchRequest;
      benchState = { running: true, phase: "measuring", preset: request.preset, clients: 3, planned: 8 };
      void emit("bench://changed");
      setTimeout(() => {
        benchState = {
          running: false,
          phase: "done",
          clients: 6,
          planned: 8,
          last: {
            preset: request.preset,
            n: 6,
            more: false,
            limit: "Ram",
            stability: 991,
            battery: false,
            uploaded: request.upload,
            at: Date.now(),
            steps: [1, 2, 3, 4, 5, 6, 7].map((n) => ({ n, fps: n < 7 ? 10 : 7.4, passed: n < 7 })),
            ...(request.upload
              ? {
                  runId: "abcdefghabcdefgh",
                  verdict: { status: "verified", reasons: [], settingsCode: "LAB1-eyJmcHNDYXAiOjEwfQ" },
                }
              : {}),
          },
        };
        void emit("bench://changed");
      }, 4000);
      return null;
    }
    case "bench_stop":
      benchState = { ...benchState, running: false, phase: "idle", error: "The benchmark was stopped." };
      void emit("bench://changed");
      return null;
    case "bench_delete":
      benchState = { ...benchState, last: undefined };
      return null;
    case "bench_estimate":
      return { nP25: 24, nMedian: 31, samples: 14, uncertainty: "medium", basis: "exact" };
    default:
      return next(cmd, args);
  }
}
