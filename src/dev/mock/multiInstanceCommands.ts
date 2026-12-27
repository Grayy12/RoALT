import { batch, setBatchCancel } from "./batchProgress";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { endInstance, instances } from "./instances";
import { multiStatus, retakeLock, singleton } from "./multiInstance";
import { settings } from "./settings";

export async function handleMultiInstance(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "multi_instance_status":
      retakeLock();
      return multiStatus();
    case "multi_instance_set":
      settings.multiInstance = args.enabled;
      if (args.enabled) retakeLock();
      else singleton.lockHeld = false;
      return multiStatus();
    case "multi_instance_take_over":
      await sleep(600);
      if (!settings.multiInstance) return fail("invalid", "Turn on multi-instance first.");
      singleton.strangerRunning = false;
      singleton.eventHolder = null;
      singleton.lockHeld = true;
      return multiStatus();
    case "roblox_close_all":
      await sleep(1200);
      singleton.strangerRunning = false;
      instances.forEach((i) => endInstance(i.id, "Closed"));
      retakeLock();
      return multiStatus();
    case "panic_kill":
      await sleep(300);
      if (batch && !batch.done) setBatchCancel(true);
      singleton.strangerRunning = false;
      instances.forEach((i) => endInstance(i.id, "Closed"));
      retakeLock();
      return multiStatus();
    default:
      return next(cmd, args);
  }
}
