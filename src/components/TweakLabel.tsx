import type { TweakInfo } from "../lib/bindings/TweakInfo";
import { t, tweakText } from "../strings/en";
import { RiskBadge } from "./ui";

export function TweakLabel({ item }: { item: TweakInfo }) {
  return (
    <span className="flex flex-wrap items-center gap-x-2">
      <span className="font-medium">{tweakText(item.id)?.name ?? item.id}</span>
      <RiskBadge risk={item.risk} />
    </span>
  );
}

/** What the item does, followed by what to know before changing it. */
export function TweakHint({ item, extra }: { item: TweakInfo; extra?: string }) {
  const notes = [
    item.scope === "machine" && item.target.kind !== "service" && t.tweak.all,
    t.history.requires[item.requires],
    extra,
  ].filter(Boolean);
  return (
    <>
      <span className="block max-w-[60ch]">{[tweakText(item.id)?.description, t.tweak.keepsEffect[item.reversibility]].filter(Boolean).join(" ")}</span>
      {notes.length > 0 && <span className="block">{notes.join(" · ")}</span>}
    </>
  );
}
