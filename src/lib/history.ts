import type { History } from "./bindings/History";
import type { Operation } from "./bindings/Operation";

/** Mirrors `OpStatus::is_active` in the backend: our value may still be in place. */
export function isActive(op: Operation): boolean {
  return op.status === "pending" || op.status === "applied" || op.status === "conflict";
}

export function activeOperations(history: History | null): Operation[] {
  return history?.changes.flatMap((c) => c.operations.filter(isActive)) ?? [];
}
