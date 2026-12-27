import type { Ctx, Entry } from "../registry";
import { ACTION, CUSTOM, SWITCH } from "./controls";

const security = { view: "settings", area: "security" } as const;
const master = (c: Ctx) => c.vault.mode === "master";

export const SECURITY_ENTRIES: readonly Entry[] = [
  {
    id: "encryption",
    place: security,
    label: "settings.encryption",
    field: "vault.mode",
    control: CUSTOM,
    aliases: [
      "dpapi",
      "keychain",
      "keyring",
      "secret service",
      "aes",
      "password",
      "hello",
      "touch id",
      "vault",
      "disable",
      "remove",
      "turn off",
    ],
    hint: (c) =>
      master(c)
        ? "settings.encryptionHintMaster"
        : c.caps.os === "macos"
          ? "settings.encryptionHintKeychain"
          : c.caps.os === "linux"
            ? "settings.encryptionHintLinux"
            : "settings.encryptionHintDpapi",
    more: (c) =>
      master(c)
        ? "settings.encryptionMoreMaster"
        : c.caps.os === "macos"
          ? "settings.encryptionMoreKeychain"
          : c.caps.os === "linux"
            ? "settings.encryptionMoreLinux"
            : "settings.encryptionMoreDpapi",
  },
  {
    id: "masterPassword",
    place: security,
    when: master,
    fallback: "encryption",
    label: "settings.masterPassword",
    hint: "settings.masterPasswordHint",
    control: ACTION,
    aliases: ["password", "change", "vault", "disable", "remove", "turn off"],
  },
  {
    id: "recoveryCode",
    place: security,
    when: master,
    fallback: "encryption",
    label: "vault.recovery.code",
    control: ACTION,
    aliases: ["forgot", "recover"],
    hint: (c) => (c.vault.hasRecovery ? "vault.recovery.rowHintOn" : "vault.recovery.rowHintOff"),
  },
  {
    id: "autoLock",
    place: security,
    when: master,
    fallback: "encryption",
    label: "settings.autoLock",
    hint: "settings.autoLockHint",
    field: "autoLockMinutes",
    aliases: ["lock", "idle", "timeout"],
    control: {
      kind: "segmented",
      label: "settings.autoLockLabel",
      mono: true,
      options: [0, 5, 15, 30, 60].map((n) => ({
        value: n,
        label: n ? { key: "settings.minutes", params: { n } } : "common.off",
      })),
    },
  },
  {
    id: "lockOnSessionLock",
    place: security,
    when: master,
    fallback: "encryption",
    label: "settings.lockOnSessionLock",
    hint: "settings.lockOnSessionLockHint",
    field: "lockOnSessionLock",
    control: SWITCH,
    aliases: ["lock", "win+l", "sleep", "lock screen"],
  },
  {
    id: "clipboard",
    place: security,
    label: "settings.clipboard",
    field: "clipboardClearSeconds",
    control: { kind: "number", min: 5, max: 300, unit: "settings.unit.seconds", short: "settings.unit.s" },
    aliases: ["copy", "cookie"],
  },
  {
    id: "signInWatch",
    place: security,
    label: "settings.signInWatch",
    hint: "settings.signInWatchShort",
    more: "settings.signInWatchHint",
    field: "signInWatch",
    control: SWITCH,
    aliases: ["cookie", "sign in", "expired", "check", "validate"],
  },
  {
    id: "refreshSessions",
    place: security,
    when: (c) => c.s.signInWatch,
    fallback: "signInWatch",
    label: "settings.refreshSessions",
    hint: "settings.refreshSessionsShort",
    more: "settings.refreshSessionsHint",
    field: "refreshSessions",
    control: SWITCH,
    aliases: ["cookie", "session", "refresh", "rotate", "expire"],
  },
  {
    id: "lockPurchases",
    place: security,
    label: "settings.lockPurchases",
    hint: "settings.lockPurchasesShort",
    more: (c) => (c.caps.spendLockStrict ? "settings.lockPurchasesHint" : "settings.lockPurchasesHintMac"),
    field: "lockPurchases",
    control: SWITCH,
    aliases: ["robux", "buy", "spend", "purchase", "premium", "money"],
  },
  {
    id: "publicNetworks",
    place: security,
    when: (c) => c.caps.os === "windows",
    label: "settings.public",
    hint: "settings.publicShort",
    more: "settings.publicHint",
    field: "allowPublicNetworks",
    control: CUSTOM,
    aliases: ["wifi", "network", "cafe", "hotel"],
  },
  {
    id: "macPermissions",
    place: security,
    when: (c) => c.caps.os === "macos",
    label: "settings.macPermissions",
    hint: "settings.macPermissionsHint",
    control: CUSTOM,
    aliases: ["screen recording", "accessibility", "permissions", "privacy", "macos", "tcc"],
  },
  {
    id: "streamer",
    place: security,
    label: "settings.streamer",
    hint: "settings.streamerHint",
    more: "settings.streamerMore",
    field: "streamerMode",
    control: SWITCH,
    aliases: ["stream", "obs", "twitch", "youtube", "hide names", "privacy", "incognito"],
  },
  {
    id: "vaultActivity",
    place: security,
    label: "settings.vaultActivity",
    hint: "settings.vaultActivityHint",
    more: "settings.vaultActivityMore",
    control: ACTION,
    aliases: ["audit", "log", "history", "reveal", "failed", "unlock"],
  },
];
