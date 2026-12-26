import type { PowerPlan } from "./bindings/PowerPlan";

/** Names for display. Plans that share a name get the start of their ID added. */
export function planLabels(plans: PowerPlan[]): Map<string, string> {
  return new Map(plans.map((plan) => {
    const isUnique = plans.filter((p) => p.name === plan.name).length === 1;
    return [plan.id, isUnique ? plan.name : `${plan.name} (${plan.id.slice(0, 4)})`];
  }));
}
