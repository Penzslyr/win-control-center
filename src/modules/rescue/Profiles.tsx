import { useRef, useState } from "react";
import { Button, PickDialog, Section, type PickItem } from "../../components/ui";
import { actionName } from "../../lib/format";
import { api, expectApplied } from "../../lib/ipc";
import { useApp } from "../../stores/app";
import { t, tweakText } from "../../strings/en";

export function Profiles() {
  const { busy, run, setNotice } = useApp();
  const file = useRef<HTMLInputElement>(null);
  const [asking, setAsking] = useState<{ items: PickItem[]; unknown: number } | null>(null);
  const text = t.profiles;

  const save = async () => {
    const path = await run(api.exportProfile);
    if (path) setNotice({ kind: "ok", text: text.saved(path) });
  };
  const read = async (chosen: File | undefined) => {
    if (!chosen) return;
    const result = await run(async () => {
      const profile = await api.readProfile(await chosen.text());
      return { profile, tweaks: await api.tweaks() };
    });
    if (!result) return;
    const items = result.tweaks
      .filter((i) => result.profile.ids.includes(i.id) && i.state === "off")
      .map((i) => ({ id: i.id, label: actionName(i), hint: tweakText(i.id)?.description, checked: i.reversibility === "FULL" }));
    const { unknown } = result.profile;
    if (items.length === 0) setNotice({ kind: "ok", text: unknown > 0 ? `${text.nothing} ${text.unknown(unknown)}` : text.nothing });
    else setAsking({ items, unknown });
  };
  const apply = async (ids: string[]) => {
    setAsking(null);
    if (await run(() => expectApplied(api.applyTweaks(ids, "profile")))) setNotice({ kind: "ok", text: t.tweak.applied(ids.length) });
  };

  return (
    <Section title={text.title} hint={text.body} actions={
      <>
        <Button disabled={busy} onClick={() => file.current?.click()}>{text.import}</Button>
        <Button disabled={busy} onClick={save}>{text.export}</Button>
      </>
    }>
      <input ref={file} type="file" accept=".json" hidden onChange={(e) => {
        void read(e.target.files?.[0]);
        // Allows choosing the same file again.
        e.target.value = "";
      }} />
      {asking && (
        <PickDialog title={text.pickTitle} body={asking.unknown > 0 ? `${text.pickBody} ${text.unknown(asking.unknown)}` : text.pickBody}
          items={asking.items} confirm={t.tweak.apply} onConfirm={apply} onCancel={() => setAsking(null)} />
      )}
    </Section>
  );
}
