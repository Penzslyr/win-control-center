import { useState } from "react";
import type { TweakInfo } from "../lib/bindings/TweakInfo";
import { useTweaks } from "../lib/useTweaks";
import { t, tweakText } from "../strings/en";
import { TweakHint, TweakLabel } from "./TweakLabel";
import { ConfirmDialog, Toggle } from "./ui";

/** Switches for catalog items, meant to be placed in a `List`. */
export function TweakToggles({ items, busy, turnOn, turnOff }: { items: TweakInfo[] } & Pick<ReturnType<typeof useTweaks>, "busy" | "turnOn" | "turnOff">) {
  const [asking, setAsking] = useState<TweakInfo | null>(null);
  const change = (item: TweakInfo, on: boolean) => {
    if (!on) void turnOff(item.id);
    else if (item.reversibility === "FULL") void turnOn(item.id);
    else setAsking(item);
  };
  const text = asking && tweakText(asking.id);
  return (
    <>
      {items.map((item) => {
        const isOn = item.state === "on";
        const isStuck = isOn && !item.canTurnOff;
        return (
          <Toggle key={item.id} label={<TweakLabel item={item} />} checked={isOn} disabled={busy || isStuck}
            hint={<TweakHint item={item} extra={isStuck ? t.tweak.unknownOriginal : undefined} />}
            onChange={(on) => change(item, on)} />
        );
      })}
      {asking && text && (
        <ConfirmDialog danger title={t.tweak.anywayTitle(text.name)} body={text.description} confirm={t.tweak.anyway}
          onConfirm={() => { setAsking(null); void turnOn(asking.id); }} onCancel={() => setAsking(null)} />
      )}
    </>
  );
}
