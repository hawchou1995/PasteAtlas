import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { type AppUpdateStatus, getUpdateStatus } from "@/commands";

/** Read cached status only; the dedicated updater owns check, download and install. */
export default function AboutUpdateSummary({
  lastCheckedAt,
}: {
  lastCheckedAt: string | null;
}) {
  const { t, i18n } = useTranslation(["preferences", "update"]);
  const [status, setStatus] = useState<AppUpdateStatus | null>(null);
  useEffect(() => {
    let active = true;
    const refresh = () => {
      void getUpdateStatus().then(
        (result) => {
          if (active) setStatus(result);
        },
        () => {
          if (active) setStatus(null);
        },
      );
    };
    refresh();
    window.addEventListener("focus", refresh);
    return () => {
      active = false;
      window.removeEventListener("focus", refresh);
    };
  }, []);
  const checked = lastCheckedAt ? new Date(lastCheckedAt) : null;
  const date =
    checked && Number.isFinite(checked.getTime())
      ? checked.toLocaleString(i18n.language)
      : t("preferences:about.neverChecked");
  const state = !status
    ? t("preferences:about.statusUnknown")
    : !status.configured
      ? t("update:status.disabled")
      : status.update?.downloaded
        ? t("update:status.downloaded")
        : status.update
          ? t("preferences:about.updateAvailable", {
              version: status.update.version,
            })
          : t("preferences:about.channelReady");
  return (
    <>
      <div>
        {status &&
          t("preferences:about.currentVersion", {
            version: status.currentVersion,
          })}{" "}
        {state}
      </div>
      <div>{t("preferences:about.lastChecked", { date })}</div>
    </>
  );
}
