import { useEffect, useState } from "react";
import type { TweakInfo } from "./bindings/TweakInfo";
import { api, errorText, expectApplied } from "./ipc";
import { useApp } from "../stores/app";

/** Items of one module with their present state, and the actions to change them. */
export function useTweaks(module: string) {
  const { history, busy, run, setNotice } = useApp();
  const [items, setItems] = useState<TweakInfo[] | null>(null);
  // The history changes after every action, also after an undo made elsewhere.
  useEffect(() => {
    api.tweaks().then(
      (all) => setItems(all.filter((i) => i.module === module && i.state !== "missing")),
      (e: unknown) => setNotice({ kind: "error", text: errorText(e) }),
    );
  }, [module, history, setNotice]);
  return {
    items,
    busy,
    turnOn: (id: string) => run(() => expectApplied(api.applyTweaks([id], "manual"))),
    turnOff: (id: string) => run(() => expectApplied(api.turnOffTweak(id))),
  };
}
