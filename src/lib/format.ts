import type { Operation } from "./bindings/Operation";
import type { Target } from "./bindings/Target";
import type { TweakInfo } from "./bindings/TweakInfo";
import { t, tweakText } from "../strings/en";

type State = Operation["before"];

const dateTime = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" });

export function formatTime(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? t.dashboard.unknown : dateTime.format(date);
}

const units = ["B", "KB", "MB", "GB", "TB"];

export function formatBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toLocaleString("en", { maximumFractionDigits: unit > 0 && value < 100 ? 1 : 0 })} ${units[unit]}`;
}

export function formatMs(ms: number): string {
  return `${ms.toLocaleString("en", { maximumFractionDigits: ms < 100 ? 1 : 0 })} ms`;
}

export function formatTarget(target: Target): string {
  if (target.kind === "service") return target.name;
  if (target.kind === "task") return target.path;
  if (target.kind === "powerPlan") return t.history.powerPlan;
  if (target.kind === "app") return target.family;
  return `${target.hive}\\${target.key}\\${target.name}`;
}

/** Values that Windows stores in a form only it understands. */
function formatSwitch(state: State, target: Target): string | undefined {
  if (target.kind === "app") return state.exists ? t.history.installed : t.history.removed;
  if (target.kind !== "registry") return undefined;
  const { on, off } = t.history;
  if (target.key.includes("\\StartupApproved\\")) {
    const hex = (state.data as { hex?: string } | undefined)?.hex;
    return hex && parseInt(hex.slice(0, 2), 16) % 2 === 1 ? off : on;
  }
  if (target.key.endsWith("\\Shell Extensions\\Blocked")) return state.exists ? off : on;
  if (target.key.includes("\\SystemAppData\\")) return state.data === 2 || state.data === 4 ? on : off;
  return undefined;
}

export function formatState(state: State, target?: Target): string {
  const known = target && formatSwitch(state, target);
  if (known) return known;
  if (!state.exists) return t.history.notSet;
  if (typeof state.startType === "string") {
    const start = t.history.start[state.startType as keyof typeof t.history.start];
    const parts = [state.delayedAutoStart ? `${start} (${t.history.delayed})` : start];
    if (typeof state.running === "boolean") parts.push(state.running ? t.history.running : t.history.stopped);
    return parts.join(", ");
  }
  if (typeof state.scheme === "string") return typeof state.name === "string" ? state.name : state.scheme;
  if (typeof state.enabled === "boolean") {
    const minutes = /^PT(\d+)M$/.exec(String(state.delay))?.[1];
    return state.enabled ? (minutes ? t.startup.delayed(Number(minutes)) : t.history.on) : t.history.off;
  }
  const { data } = state;
  // Windows stores the dates of an update pause as text.
  if (target?.kind === "registry" && target.name.startsWith("Pause") && typeof data === "string") return formatTime(data);
  if (Array.isArray(data)) return data.join(", ");
  if (data && typeof data === "object" && "hex" in data) return `0x${String(data.hex)}`;
  return data === "" ? '""' : String(data);
}

export function tweakName(id: string): string {
  return tweakText(id)?.name ?? id;
}

/** Name of the item an operation belongs to, whether from the catalog or found on the PC. */
export function operationName(op: Operation): string {
  return op.label ?? tweakName(op.tweakId);
}

/** What applying an item does, for lists that mix different kinds of items. */
export function actionName(item: TweakInfo): string {
  const name = tweakName(item.id);
  if (item.target.kind === "service") return t.tweak.turnOffService(name);
  return item.target.kind === "app" ? t.tweak.removeApp(name) : name;
}
