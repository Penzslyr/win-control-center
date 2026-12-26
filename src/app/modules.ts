import {
  Activity, AppWindow, Gamepad2, HardDrive, LayoutDashboard, LifeBuoy, Network, PackageMinus,
  Rocket, Settings, ShieldCheck, Zap, type LucideIcon,
} from "lucide-react";
import type { Strings } from "../strings/en";

export type ModuleId = keyof Strings["modules"];
export type GroupId = keyof Strings["groups"];

export interface ModuleInfo {
  id: ModuleId;
  icon: LucideIcon;
  group: GroupId | null;
}

export const modules: ModuleInfo[] = [
  { id: "dashboard", icon: LayoutDashboard, group: null },
  { id: "debloat", icon: PackageMinus, group: "optimize" },
  { id: "gaming", icon: Gamepad2, group: "optimize" },
  { id: "startup", icon: Rocket, group: "optimize" },
  { id: "power", icon: Zap, group: "optimize" },
  { id: "network", icon: Network, group: "optimize" },
  { id: "cleaner", icon: HardDrive, group: "maintain" },
  { id: "winget", icon: AppWindow, group: "maintain" },
  { id: "rescue", icon: LifeBuoy, group: "maintain" },
  { id: "privacy", icon: ShieldCheck, group: "system" },
  { id: "hardware", icon: Activity, group: "system" },
  { id: "settings", icon: Settings, group: null },
];

export const groups: GroupId[] = ["optimize", "maintain", "system"];

/** Always visible: without these the user could not undo changes or unhide modules. */
export const alwaysVisible: ModuleId[] = ["dashboard", "rescue", "settings"];
