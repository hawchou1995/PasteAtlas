import type { AppUpdateStatus } from "@/commands";

export async function resolveUpdateStatus(
  cached: AppUpdateStatus,
  readPending: boolean,
  check: () => Promise<AppUpdateStatus>,
): Promise<AppUpdateStatus> {
  return !cached.configured ||
    (readPending && !cached.manualCheckRequested && cached.update)
    ? cached
    : check();
}
