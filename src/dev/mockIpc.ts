import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { handleAccounts } from "./mock/accountCommands";
import { handleApp } from "./mock/appCommands";
import { handleBackground } from "./mock/backgroundCommands";
import { handleBackups } from "./mock/backupCommands";
import { handleBench } from "./mock/benchCommands";
import type { Args, CommandHandler, NextHandler } from "./mock/commandHandler";
import { handleDiagnostics } from "./mock/diagnosticsCommands";
import { handleDiscord } from "./mock/discordCommands";
import { handleFavourites } from "./mock/favouriteCommands";
import { handleGames } from "./mock/gameCommands";
import { handleGroups } from "./mock/groupCommands";
import { handleHistory } from "./mock/historyCommands";
import { handleInstances } from "./mock/instanceCommands";
import { handleLaunching } from "./mock/launchCommands";
import { handleMods } from "./mock/modCommands";
import { handleMultiInstance } from "./mock/multiInstanceCommands";
import { handleNews } from "./mock/newsCommands";
import { handlePerformance } from "./mock/performanceCommands";
import { handleQa } from "./mock/qaCommands";
import { handleRemote } from "./mock/remoteCommands";
import { handleSchedules } from "./mock/scheduleCommands";
import { handleServers } from "./mock/serverCommands";
import { handleSettings } from "./mock/settingsCommands";
import { handleSystem } from "./mock/systemCommands";
import { handleTimetable } from "./mock/timetableCommands";
import { handleTuner } from "./mock/tunerCommands";
import { handleUpdates } from "./mock/updateCommands";
import { handleVault } from "./mock/vaultCommands";
import { handleWallet } from "./mock/walletCommands";
import { handleWindows } from "./mock/windowCommands";
import "./mock/previewScenario";

const domains: CommandHandler[] = [
  handleVault,
  handleSettings,
  handleAccounts,
  handleGroups,
  handleFavourites,
  handleLaunching,
  handleInstances,
  handleWindows,
  handleMultiInstance,
  handleServers,
  handleGames,
  handleWallet,
  handleMods,
  handleSystem,
  handleTuner,
  handleBench,
  handlePerformance,
  handleHistory,
  handleDiagnostics,
  handleDiscord,
  handleNews,
  handleUpdates,
  handleQa,
  handleRemote,
  handleBackups,
  handleBackground,
  handleSchedules,
  handleTimetable,
  handleApp,
];

const unhandled: NextHandler = async (cmd) => {
  if (!/^plugin:(window|opener|clipboard-manager)\|/.test(cmd)) console.warn("[mock ipc] unhandled", cmd);
  return null;
};

const handle = domains.reduceRight<NextHandler>((next, domain) => (cmd, args) => domain(cmd, args, next), unhandled);

mockWindows("main");
mockIPC((cmd, args) => handle(cmd, (args ?? {}) as Args), { shouldMockEvents: true });
