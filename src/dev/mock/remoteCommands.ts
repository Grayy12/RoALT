import { emit } from "@tauri-apps/api/event";
import type { RemoteDevice, RemotePairSession, RemotePlusStatus, RemoteSchedule } from "../../api";
import { DAY } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { settings } from "./settings";
import { vault } from "./vault";

let remoteDevices: RemoteDevice[] = new URLSearchParams(location.search).has("remoteDevices")
  ? [
      {
        id: "phone",
        label: "Pixel 9",
        role: "control",
        groups: null,
        createdAt: Date.now(),
        lastSeenAt: Date.now(),
        connected: true,
        pending: false,
        push: true,
      },
      {
        id: "ipad",
        label: "Living room iPad",
        role: "control",
        groups: [2],
        createdAt: Date.now(),
        lastSeenAt: Date.now() - 3_600_000,
        connected: false,
        pending: false,
        push: false,
      },
    ]
  : [];
let remotePairing: RemotePairSession | null = null;
let remotePaused = false;
let remotePlanned: RemoteSchedule[] = [
  {
    id: 1,
    at: Date.now() + 2 * 3_600_000,
    state: "waiting",
    note: null,
    favourite: "Evening farm",
    accounts: [1, 2, 3],
    placeId: null,
    device: "Pixel 9",
  },
  {
    id: 2,
    at: Date.now() + 26 * 3_600_000,
    state: "waiting",
    note: null,
    favourite: null,
    accounts: [4, 5],
    placeId: 606849621,
    device: "Living room iPad",
  },
];
const REMOTE_PLUS_PC = "00000000-0000-4000-8000-000000000001";
const remotePlusUnpaid = {
  hasKey: false,
  paid: false,
  renewsAt: null,
  endsAt: null,
  problem: null,
  pcs: [],
  waiting: false,
};
const remotePlusMocks: Record<string, RemotePlusStatus> = {
  free: { ...remotePlusUnpaid, plan: { tier: "free", until: null } },
  grace: { ...remotePlusUnpaid, plan: { tier: "grace", until: Date.now() + 21 * DAY } },
  plus: {
    ...remotePlusUnpaid,
    plan: { tier: "plus", until: Date.now() + 3 * DAY },
    hasKey: true,
    paid: true,
    renewsAt: Date.now() + 18 * DAY,
  },
  ending: {
    ...remotePlusUnpaid,
    plan: { tier: "plus", until: Date.now() + 3 * DAY },
    hasKey: true,
    paid: true,
    endsAt: Date.now() + 9 * DAY,
  },
  unpaid: { ...remotePlusUnpaid, plan: { tier: "free", until: null }, hasKey: true, problem: "notPaid" },
  invalid: { ...remotePlusUnpaid, plan: { tier: "free", until: null }, hasKey: true, problem: "invalidKey" },
  down: {
    ...remotePlusUnpaid,
    plan: { tier: "plus", until: Date.now() + DAY },
    hasKey: true,
    paid: true,
    renewsAt: Date.now() + 18 * DAY,
    problem: "unreachable",
  },
  limit: {
    ...remotePlusUnpaid,
    plan: { tier: "free", until: null },
    hasKey: true,
    problem: "pcLimit",
    pcs: ["Living room", "Laptop", "Server in the basement next to the washing machine", "VPS 1", "VPS 2"].map(
      (label, i) => ({
        pcId: `00000000-0000-4000-8000-00000000001${i}`,
        label,
        lastSeen: Date.now() - i * 3 * DAY,
      }),
    ),
  },
};
let remotePlus = remotePlusMocks[new URLSearchParams(location.search).get("remotePlus") ?? "grace"] ?? null;
const setRemotePlus = (next: string) => {
  remotePlus = remotePlusMocks[next];
  void emit("remote://changed");
  return null;
};

export async function handleRemote(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "remote_status":
      return {
        state: !settings.remote.enabled ? "off" : remoteDevices.length || remotePairing ? "connected" : "idle",
        pcId: "00000000-0000-4000-8000-000000000001",
        pcName: settings.remote.pcName || "My PC",
        relayUrl: settings.remote.relayUrl,
        error: null,
        devices: remoteDevices,
        activeViewers: remoteDevices.filter((d) => d.connected).length,
        watching: 0,
        paused: remotePaused,
        pairing: remotePairing,
        plus: remotePlus,
        planned: remoteDevices.length ? remotePlanned : [],
        offlineAlerts: remoteDevices.length ? !new URLSearchParams(location.search).has("oldRelay") : null,
      };
    case "remote_pair_start": {
      if (!settings.remote.enabled) settings.remote = { ...settings.remote, enabled: true };
      const pairId = "demo1234abcd5678";
      remotePairing = {
        pairId,
        qrUrl: `https://remote.roalt.dev/#pair=${pairId}.mocksecretkey0123456789abcdef`,
        manualCode: "ROAL-7429",
        expiresAt: Date.now() + 120_000,
        pending: null,
        aborted: false,
      };
      void emit("remote://changed");
      return remotePairing;
    }
    case "remote_pair_cancel":
      remotePairing = null;
      void emit("remote://changed");
      return null;
    case "remote_pair_approve": {
      if (args.approve && remotePairing?.pending) {
        remoteDevices = [
          {
            id: remotePairing.pending.deviceId,
            label: remotePairing.pending.label,
            role: args.role === "control" ? "control" : "readonly",
            groups: (args.groups as number[] | null) ?? null,
            createdAt: Date.now(),
            lastSeenAt: Date.now(),
            connected: true,
            pending: false,
            push: true,
          },
          ...remoteDevices,
        ];
        void emit("remote://pairing", { outcome: "paired", label: remotePairing.pending.label });
      }
      remotePairing = null;
      void emit("remote://changed");
      return null;
    }
    case "remote_device_revoke":
      remoteDevices = remoteDevices.filter((d) => d.id !== args.deviceId);
      void emit("remote://changed");
      return null;
    case "remote_device_update":
      remoteDevices = remoteDevices.map((d) =>
        d.id === args.deviceId
          ? {
              ...d,
              label: typeof args.label === "string" && args.label.trim() ? args.label.trim() : d.label,
              role: (args.role as "control" | "readonly") ?? d.role,
            }
          : d,
      );
      void emit("remote://changed");
      return null;
    case "remote_device_scope":
      remoteDevices = remoteDevices.map((d) =>
        d.id === args.deviceId ? { ...d, groups: (args.groups as number[] | null) ?? null } : d,
      );
      void emit("remote://changed");
      return null;
    case "remote_schedule_cancel":
      remotePlanned = remotePlanned.filter((p) => p.id !== args.id);
      void emit("remote://changed");
      return null;
    case "remote_push_test":
      return remoteDevices.some((d) => d.id === args.deviceId && d.push)
        ? null
        : fail("invalid", "This device doesn't get alerts. Turn on alerts on the device first.");
    case "remote_plus_buy":
      if (remotePlus) remotePlus = { ...remotePlus, hasKey: true, problem: null, waiting: true };
      setTimeout(() => setRemotePlus("plus"), 6000);
      void emit("remote://changed");
      return null;
    case "remote_plus_enter":
      if (!/^rplus_[0-9A-Za-z]{71}$/.test(String(args.key)))
        return fail("invalid", "That key isn't valid. Check that you copied all of it.");
      return setRemotePlus("plus");
    case "remote_plus_key":
      if (vault.locked) return fail("locked", "Unlock RoALT first.");
      return "rplus_0123456789ABCDEFGHIJKLabcdefghijklmnopqrstuvwxyz0123456789ABCDEFG1FAAT1";
    case "remote_plus_refresh":
    case "remote_plus_billing":
      return null;
    case "remote_plus_release":
      return setRemotePlus(args.pcId === REMOTE_PLUS_PC ? "free" : "plus");
    case "remote_set_paused":
      remotePaused = !!args.paused;
      if (remotePaused) remoteDevices = remoteDevices.map((d) => ({ ...d, connected: false }));
      void emit("remote://changed");
      return null;
    default:
      return next(cmd, args);
  }
}
