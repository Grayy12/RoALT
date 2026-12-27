import type { MultiInstanceStatus } from "../../api";
import { instances } from "./instances";
import { settings } from "./settings";

export const singleton = { strangerRunning: true, lockHeld: false, eventHolder: null as string | null };

export const multiStatus = (): MultiInstanceStatus => {
  const { strangerRunning, lockHeld } = singleton;
  const blockedBy = lockHeld
    ? []
    : [...(strangerRunning ? [9120] : []), ...instances.filter((i) => i.state !== "exited").map((i) => i.pid)];
  const message =
    !settings.multiInstance || lockHeld
      ? null
      : blockedBy.length
        ? "Roblox is already running. Close it (including its tray icon) to run several clients."
        : "Multi-instance isn't active yet. Turn it off and on again to retry.";
  return {
    enabled: settings.multiInstance,
    active: lockHeld,
    protectSharedLogin: settings.protectSharedLogin,
    blockedBy,
    message,
  };
};

export const retakeLock = () => {
  const { strangerRunning, lockHeld, eventHolder } = singleton;
  const holder = instances.some((i) => i.id === eventHolder && i.state !== "exited");
  if (settings.multiInstance && !lockHeld && !strangerRunning && !holder) singleton.lockHeld = true;
};
