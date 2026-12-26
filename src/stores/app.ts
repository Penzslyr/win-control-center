import { create } from "zustand";
import type { ModuleId } from "../app/modules";
import type { History } from "../lib/bindings/History";
import type { Settings } from "../lib/bindings/Settings";
import type { Snapshot } from "../lib/bindings/Snapshot";
import { api, errorText } from "../lib/ipc";

export interface Notice {
  kind: "ok" | "error";
  text: string;
}

interface AppStore {
  page: ModuleId;
  settings: Settings | null;
  history: History | null;
  snapshot: Snapshot | null;
  helperOn: boolean;
  busy: boolean;
  notice: Notice | null;
  go: (page: ModuleId) => void;
  setNotice: (notice: Notice | null) => void;
  load: () => Promise<void>;
  refresh: () => Promise<void>;
  updateSettings: (patch: Partial<Settings>) => Promise<void>;
  /** Runs one action at a time, reports its error, and refreshes what it may have changed. */
  run: <T>(action: () => Promise<T>) => Promise<T | undefined>;
}

export const useApp = create<AppStore>((set, get) => ({
  page: "dashboard",
  settings: null,
  history: null,
  snapshot: null,
  helperOn: false,
  busy: false,
  notice: null,

  go: (page) => set({ page, notice: null }),
  setNotice: (notice) => set({ notice }),

  load: async () => {
    try {
      set({ settings: await api.getSettings() });
    } catch (e) {
      set({ notice: { kind: "error", text: errorText(e) } });
    }
    await get().refresh();
  },

  refresh: async () => {
    // Loaded separately, so that one failure does not hide the rest.
    const parts = await Promise.allSettled([
      api.history().then((history) => set({ history })),
      api.snapshot().then((snapshot) => set({ snapshot })),
      api.helperConnected().then((helperOn) => set({ helperOn })),
    ]);
    const failed = parts.find((p) => p.status === "rejected");
    if (failed) set({ notice: { kind: "error", text: errorText(failed.reason) } });
  },

  updateSettings: async (patch) => {
    const previous = get().settings;
    if (!previous) return;
    const settings = { ...previous, ...patch };
    set({ settings });
    try {
      await api.saveSettings(settings);
    } catch (e) {
      set({ settings: previous, notice: { kind: "error", text: errorText(e) } });
    }
  },

  run: async (action) => {
    if (get().busy) return undefined;
    set({ busy: true, notice: null });
    try {
      return await action();
    } catch (e) {
      set({ notice: { kind: "error", text: errorText(e) } });
      return undefined;
    } finally {
      await get().refresh();
      set({ busy: false });
    }
  },
}));
