import { emit } from "@tauri-apps/api/event";
import type { RobloxClient } from "../../api";
import { sleep } from "./clock";
import { fail } from "./commandHandler";
import { instances } from "./instances";
import { singleton } from "./multiInstance";

export let robloxClient: RobloxClient = {
  path: "C:\\Users\\you\\AppData\\Local\\Roblox\\Versions\\version-5e1f0c9a7d3b4e21\\RobloxPlayerBeta.exe",
  bootstrapper: false,
  bootstrapperName: null,
  bootstrappers: [
    {
      name: "Fishstrap",
      path: "C:\\Users\\you\\AppData\\Local\\Fishstrap\\Fishstrap.exe",
      handler: false,
      launchable: true,
    },
    {
      name: "Newstrap",
      path: "C:\\Users\\you\\AppData\\Local\\Newstrap\\Newstrap.exe",
      handler: false,
      launchable: false,
    },
  ],
  version: "version-5e1f0c9a7d3b4e21",
  latest: "version-9ac8595712b447a7",
  outdated: true,
  build: "version-5e1f0c9a7d3b4e21",
  multi: new URLSearchParams(location.search).has("multiBroken") ? { state: "broken" } : { state: "ok", clients: 3 },
};

export let installing = false;
export const INSTALLING = "Roblox is being installed. Launch again once it is done.";

export async function installRoblox() {
  if (installing) return fail("invalid", "Roblox is already being installed.");
  if (instances.some((i) => i.state !== "exited") || singleton.strangerRunning)
    return fail("invalid", "Close every Roblox client first: installing Roblox ends them.");
  installing = true;
  try {
    for (let percent = 0; percent <= 100; percent += 20) {
      void emit("roblox://install", { stage: "downloading", percent });
      await sleep(250);
    }
    void emit("roblox://install", { stage: "verifying" });
    await sleep(500);
    void emit("roblox://install", { stage: "installing" });
    await sleep(1500);
    const latest = robloxClient.latest ?? "version-9ac8595712b447a7";
    robloxClient = {
      ...robloxClient,
      path: robloxClient.path?.replace(/version-[0-9a-f]{16}/, latest) ?? null,
      version: latest,
      outdated: false,
      build: latest,
      multi: { state: "untested" },
    };
    void emit("roblox://install", { stage: "done" });
    void emit("roblox://client", robloxClient);
    return { ...robloxClient };
  } finally {
    installing = false;
  }
}
