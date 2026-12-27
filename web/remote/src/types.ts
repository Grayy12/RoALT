export type { ActivityKind } from "../../../src/bindings/ActivityKind";
export type { AccountStatus } from "../../../src/bindings/AccountStatus";
export type { BulkItem } from "../../../src/bindings/BulkItem";
export type { BulkStage } from "../../../src/bindings/BulkStage";
export type { ClientMetrics } from "../../../src/bindings/ClientMetrics";
export type { CrashKind } from "../../../src/bindings/CrashKind";
export type { InstanceState } from "../../../src/bindings/InstanceState";
export type { LaunchTarget } from "../../../src/bindings/LaunchTarget";
export type { Limits } from "../../../src/bindings/Limits";
export type { ParsedInput } from "../../../src/bindings/ParsedInput";
export type { RemoteAccount } from "../../../src/bindings/RemoteAccount";
export type { RemoteAccountPatch } from "../../../src/bindings/RemoteAccountPatch";
export type { RemoteAccountSettings } from "../../../src/bindings/RemoteAccountSettings";
export type { RemoteBulk } from "../../../src/bindings/RemoteBulk";
export type { RemoteChoice } from "../../../src/bindings/RemoteChoice";
export type { RemoteCommand } from "../../../src/bindings/RemoteCommand";
export type { RemoteCrash } from "../../../src/bindings/RemoteCrash";
export type { RemoteCrashDetail } from "../../../src/bindings/RemoteCrashDetail";
export type { RemoteEvent } from "../../../src/bindings/RemoteEvent";
export type { RemoteFavourite } from "../../../src/bindings/RemoteFavourite";
export type ScreenshotInfo = { width: number; height: number; bytes: number; parts: number };
export type { RemoteFeature } from "../../../src/bindings/RemoteFeature";
export type { RemoteGroup } from "../../../src/bindings/RemoteGroup";
export type { RemoteHistory } from "../../../src/bindings/RemoteHistory";
export type { RemoteInstance } from "../../../src/bindings/RemoteInstance";
export type { RemotePage } from "../../../src/bindings/RemotePage";
export type { RemotePlan } from "../../../src/bindings/RemotePlan";
export type { RemotePlayDay } from "../../../src/bindings/RemotePlayDay";
export type { RemotePreviewTarget } from "../../../src/bindings/RemotePreviewTarget";
export type { RemoteProfileSwitch } from "../../../src/bindings/RemoteProfileSwitch";
export type { RemoteRole } from "../../../src/bindings/RemoteRole";
export type { RemoteSchedule } from "../../../src/bindings/RemoteSchedule";
export type { RemoteSchedules } from "../../../src/bindings/RemoteSchedules";
export type { RemoteSnapshot } from "../../../src/bindings/RemoteSnapshot";
export type { RemoteTarget } from "../../../src/bindings/RemoteTarget";
export type { SystemUsage } from "../../../src/bindings/SystemUsage";
export type { TunerPhase } from "../../../src/bindings/TunerPhase";

export type PcConnStatus =
  "connecting" | "online" | "offline" | "tooMany" | "tooManyTabs" | "paused" | "deviceBusy" | "needsPlus";

export type PreviewFrame = {
  instanceId: string;
  seq: number;
  ageMs: number;
  status: number;
  picture: boolean;
};
