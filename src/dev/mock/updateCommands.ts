import { APP_VERSION, appUpdate, NEXT_VERSION, setAppUpdate } from "./appUpdate";
import { batch } from "./batchProgress";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { DEMO } from "./previewFlags";
import { installRoblox, robloxClient } from "./robloxInstall";

export async function handleUpdates(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "self_update_status":
      return { current: APP_VERSION, available: appUpdate };
    case "self_update_check":
      await sleep(800);
      setAppUpdate(DEMO ? null : NEXT_VERSION);
      return { current: APP_VERSION, available: appUpdate };
    case "self_update_install":
      if (!appUpdate) return fail("invalid", "RoALT is up to date.");
      if (batch && !batch.done)
        return fail("invalid", "Wait for the running launch, batch or auto-rejoin to finish, then update RoALT.");
      await sleep(2500);
      location.reload();
      return new Promise(() => {});
    case "roblox_client":
      return { ...robloxClient };
    case "roblox_install":
      return installRoblox();
    default:
      return next(cmd, args);
  }
}
