import { PERFORMANCE_RENDERERS } from "../performance/panels";
import type { RowRenderers } from "./kit/SettingRow";
import type { Entry } from "./registry";
import {
  ReleaseChannelRow,
  ReplayTourRow,
  RequestsRow,
  SelfUpdateRow,
  SupportRow,
  VerifyCopyRow,
  VersionRow,
} from "./rows/about";
import { AccentRow, BackgroundRow, MotionRow, SoundRow } from "./rows/appearance";
import { AutoBackupRow } from "./rows/autoBackup";
import { BackupRow } from "./rows/backup";
import { ClientCard } from "./rows/client";
import { ConfigRow } from "./rows/config";
import { BrowserDataRow, CleanLogsRow, DataFolderRow } from "./rows/data";
import { DevApiRow, McpRow, RelayRow } from "./rows/developer";
import { BootstrapperRow, BreakerRow, MultiRow } from "./rows/launching";
import {
  EncryptionRow,
  MacPermissionsRow,
  MasterPasswordRow,
  PublicNetworkRow,
  RecoveryCodeRow,
  VaultActivityRow,
} from "./rows/security";
import { LookRow, LookShareRow, ThemeRow, ThemesRow } from "./rows/theme";
import { CloseAtRow, ShutdownRow } from "./rows/timers";

export const RENDERERS: RowRenderers = {
  ...PERFORMANCE_RENDERERS,
  multi: MultiRow,
  mcp: McpRow,
  devApi: DevApiRow,
  relay: RelayRow,
  breaker: BreakerRow,
  shutdown: ShutdownRow,
  closeAt: CloseAtRow,
  client: ClientCard,
  bootstrapper: BootstrapperRow,
  theme: ThemeRow,
  themes: ThemesRow,
  look: LookRow,
  lookShare: LookShareRow,
  accent: AccentRow,
  background: BackgroundRow,
  sounds: SoundRow,
  motion: MotionRow,
  encryption: EncryptionRow,
  masterPassword: MasterPasswordRow,
  recoveryCode: RecoveryCodeRow,
  publicNetworks: PublicNetworkRow,
  macPermissions: MacPermissionsRow,
  vaultActivity: VaultActivityRow,
  dataFolder: DataFolderRow,
  backup: BackupRow,
  config: ConfigRow,
  autoBackup: AutoBackupRow,
  cleanLogs: CleanLogsRow,
  browserData: BrowserDataRow,
  selfUpdate: SelfUpdateRow,
  releaseChannel: ReleaseChannelRow,
  version: VersionRow,
  support: SupportRow,
  replayTour: ReplayTourRow,
  verifyCopy: VerifyCopyRow,
  requests: RequestsRow,
};

export const isRow = (e: Entry) => e.place.view === "settings" && (e.control.kind !== "action" || e.id in RENDERERS);
