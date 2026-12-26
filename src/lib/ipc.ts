import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Adapter } from "./bindings/Adapter";
import type { ApiError } from "./bindings/ApiError";
import type { ChangeSet } from "./bindings/ChangeSet";
import type { CleanItem } from "./bindings/CleanItem";
import type { CleanReport } from "./bindings/CleanReport";
import type { CoreChoices } from "./bindings/CoreChoices";
import type { CreatedRestorePoint } from "./bindings/CreatedRestorePoint";
import type { Drive } from "./bindings/Drive";
import type { FolderView } from "./bindings/FolderView";
import type { GameSession } from "./bindings/GameSession";
import type { History } from "./bindings/History";
import type { ImportedProfile } from "./bindings/ImportedProfile";
import type { Leftover } from "./bindings/Leftover";
import type { PausableService } from "./bindings/PausableService";
import type { PingReport } from "./bindings/PingReport";
import type { RescueTool } from "./bindings/RescueTool";
import type { RestorePoint } from "./bindings/RestorePoint";
import type { RevertReport } from "./bindings/RevertReport";
import type { Scope } from "./bindings/Scope";
import type { SelfTestResult } from "./bindings/SelfTestResult";
import type { Settings } from "./bindings/Settings";
import type { Snapshot } from "./bindings/Snapshot";
import type { PowerState } from "./bindings/PowerState";
import type { RunningApp } from "./bindings/RunningApp";
import type { StartupItem } from "./bindings/StartupItem";
import type { StartupMode } from "./bindings/StartupMode";
import type { Trigger } from "./bindings/Trigger";
import type { TweakInfo } from "./bindings/TweakInfo";
import type { App as InstalledApp } from "./bindings/App";
import type { AppList } from "./bindings/AppList";
import type { AppQueue } from "./bindings/AppQueue";
import type { AppTask } from "./bindings/AppTask";
import type { DriveDetails } from "./bindings/DriveDetails";
import type { PhysicalDrive } from "./bindings/PhysicalDrive";
import type { Readings } from "./bindings/Readings";
import type { Throttling } from "./bindings/Throttling";
import { t } from "../strings/en";

export interface GamingState {
  cores: CoreChoices;
  session: GameSession;
  services: PausableService[];
  neverSlowed: string[];
}

/** Calls back on an event of the backend. Returns a function that stops it. */
function on(event: string, callback: () => void) {
  const stop = listen(event, callback);
  return () => void stop.then((f) => f());
}

/** The only place that talks to the backend. */
export const api = {
  snapshot: () => invoke<Snapshot>("snapshot"),
  history: () => invoke<History>("history"),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  helperConnected: () => invoke<boolean>("helper_connected"),
  listRestorePoints: () => invoke<RestorePoint[]>("list_restore_points"),
  createRestorePoint: () => invoke<CreatedRestorePoint>("create_restore_point"),
  rollback: (scope: Scope, id: string, tweakId: string | null, force: boolean) =>
    invoke<ChangeSet>("rollback", { scope, id, tweakId, force }),
  keepInterrupted: (scope: Scope, id: string) => invoke<ChangeSet>("keep_interrupted", { scope, id }),
  revertAll: (force: boolean) => invoke<RevertReport>("revert_all", { force }),
  nonDefault: () => invoke<string[]>("non_default"),
  restoreDefaults: () => invoke<ChangeSet[]>("restore_defaults"),
  startupItems: () => invoke<StartupItem[]>("startup_items"),
  setStartup: (scope: Scope, id: string, mode: StartupMode) => invoke<ChangeSet>("set_startup", { scope, id, mode }),
  autostart: () => invoke<boolean>("autostart"),
  setAutostart: (on: boolean) => invoke<ChangeSet>("set_autostart", { on }),
  powerState: () => invoke<PowerState>("power_state"),
  usePowerPlan: (id: string) => invoke<ChangeSet>("use_power_plan", { id }),
  runningApps: () => invoke<RunningApp[]>("running_apps"),
  onPowerChanged: (callback: () => void) => on("power-changed", callback),
  onGamingChanged: (callback: () => void) => on("gaming-changed", callback),
  tweaks: () => invoke<TweakInfo[]>("tweaks"),
  applyTweaks: (ids: string[], trigger: Trigger) => invoke<ChangeSet[]>("apply_tweaks", { ids, trigger }),
  turnOffTweak: (id: string) => invoke<ChangeSet>("turn_off_tweak", { id }),
  openStore: (id: string) => invoke<void>("open_store", { id }),
  cleanScan: () => invoke<CleanItem[]>("clean_scan"),
  clean: (scope: Scope, ids: string[]) => invoke<CleanReport>("clean", { scope, ids }),
  drives: () => invoke<Drive[]>("drives"),
  analyzeFolder: (path: string) => invoke<FolderView | null>("analyze_folder", { path }),
  cancelAnalysis: () => invoke<void>("cancel_analysis"),
  findLeftovers: () => invoke<Leftover[]>("find_leftovers"),
  recycleLeftovers: (paths: string[]) => invoke<void>("recycle_leftovers", { paths }),
  showInExplorer: (path: string) => invoke<void>("show_in_explorer", { path }),
  openStorageSettings: () => invoke<void>("open_storage_settings"),
  runRescueTool: (tool: RescueTool) => invoke<void>("run_rescue_tool", { tool }),
  exportProfile: () => invoke<string>("export_profile"),
  readProfile: (text: string) => invoke<ImportedProfile>("read_profile", { text }),
  updatesPausedUntil: () => invoke<string | null>("updates_paused_until"),
  pauseUpdates: (weeks: number | null) => invoke<ChangeSet>("pause_updates", { weeks }),
  networkAdapters: () => invoke<Adapter[]>("network_adapters"),
  setAcknowledge: (adapter: string, on: boolean) => invoke<ChangeSet>("set_acknowledge", { adapter, on }),
  pingReport: () => invoke<PingReport | null>("ping_report"),
  measurePing: (host: string) => invoke<PingReport>("measure_ping", { host }),
  useLatestPing: () => invoke<PingReport | null>("use_latest_ping"),
  gamingState: () => invoke<GamingState>("gaming_state"),
  pauseServices: (paused: boolean) => invoke<void>("pause_services", { paused }),
  hardwareReadings: () => invoke<Readings>("hardware_readings"),
  closeHardware: () => invoke<void>("close_hardware"),
  physicalDrives: () => invoke<PhysicalDrive[]>("physical_drives"),
  driveDetails: () => invoke<DriveDetails[]>("drive_details"),
  throttling: () => invoke<Throttling[]>("throttling"),
  installedApps: () => invoke<InstalledApp[]>("installed_apps"),
  searchApps: (text: string) => invoke<InstalledApp[]>("search_apps", { text }),
  appQueue: () => invoke<AppQueue>("app_queue"),
  startApps: (tasks: AppTask[]) => invoke<void>("start_apps", { tasks }),
  stopApps: () => invoke<void>("stop_apps"),
  exportApps: (ids: string[]) => invoke<string>("export_apps", { ids }),
  readApps: (text: string) => invoke<AppList>("read_apps", { text }),
  onAppsChanged: (callback: () => void) => on("apps-changed", callback),
  selfTest: (scope: Scope) => invoke<SelfTestResult[]>("self_test", { scope }),
};

/** Reports a change that did not go through completely as an error. */
export async function expectApplied<T extends ChangeSet | ChangeSet[]>(change: Promise<T>): Promise<T> {
  const result = await change;
  const failed = [result].flat().find((c) => c.status === "failed" || c.status === "partial" || c.status === "pending");
  if (failed) {
    const reason = failed.operations.find((o) => o.error && o.status !== "applied") ?? failed.operations.find((o) => o.error);
    throw { code: "change", message: reason?.error ?? t.common.unexpected } satisfies ApiError;
  }
  return result;
}

export function errorText(error: unknown): string {
  if (typeof error === "string") return error;
  return (error as Partial<ApiError> | null)?.message ?? t.common.unexpected;
}
