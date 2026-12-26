import { TweakToggles } from "../../components/TweakToggles";
import { List, PageHeader, Section } from "../../components/ui";
import type { TweakInfo } from "../../lib/bindings/TweakInfo";
import { useTweaks } from "../../lib/useTweaks";
import { t } from "../../strings/en";
import { UpdatePause } from "./UpdatePause";

const tracking = ["advertisingId", "tailoredExperiences", "languageList", "appLaunchTracking", "activityHistory", "recallSnapshots"];
const diagnostics = ["diagnosticData", "diagnosticDataOff", "feedbackRequests", "errorReporting", "inkingTyping", "onlineSpeech"];

function groupOf(item: TweakInfo): keyof typeof t.privacy {
  const name = item.id.replace("privacy.", "");
  if (name.startsWith("update.")) return "updates";
  if (tracking.includes(name)) return "tracking";
  return diagnostics.includes(name) ? "diagnostics" : "suggestions";
}

export function Privacy() {
  const { items, ...actions } = useTweaks("privacy");
  return (
    <>
      <PageHeader title={t.modules.privacy.name}>{t.modules.privacy.summary}</PageHeader>
      {!items && <p className="text-muted">{t.common.loading}</p>}
      {items && (Object.keys(t.privacy) as (keyof typeof t.privacy)[]).map((group) => (
        <Section key={group} title={t.privacy[group]} hint={group === "updates" ? t.updates.managed : undefined}>
          <List>
            {group === "updates" && <UpdatePause />}
            <TweakToggles items={items.filter((i) => groupOf(i) === group)} {...actions} />
          </List>
        </Section>
      ))}
    </>
  );
}
