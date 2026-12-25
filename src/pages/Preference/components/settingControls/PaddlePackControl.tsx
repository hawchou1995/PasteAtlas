import { Button, Popconfirm, Space, Switch, Typography } from "antd";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getPaddleOcrStatus, installPaddleOcrPack, uninstallPaddleOcrPack, type PaddleOcrStatus } from "@/commands";
import type { OcrPluginState } from "@/types/settings";

interface Props {
  disabled: boolean;
  state: OcrPluginState;
  onToggle: (enabled: boolean) => Promise<unknown>;
}

/** No model probing at startup; this control is mounted only in Preferences. */
export default function PaddlePackControl({ disabled, state, onToggle }: Props) {
  const { t } = useTranslation("preferences");
  const prefix = "schema.settings.ocrPlugins.paddleV6.";
  const [status, setStatus] = useState<PaddleOcrStatus>();
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (disabled) return;
    let stale = false;
    void getPaddleOcrStatus().then((next) => {
      if (!stale) setStatus(next);
    }).catch(() => {});
    return () => { stale = true; };
  }, [disabled]);
  const installed = status?.installedPresets.includes("small") ?? false;
  const present = status?.presentPresets.includes("small") ?? false;
  const act = async (fn: () => Promise<unknown> = async () => {}) => {
    if (disabled || busy) return;
    setBusy(true);
    try { await fn(); } catch { /* Native command wrapper reports the failure. */ }
    finally {
      try { setStatus(await getPaddleOcrStatus()); }
      catch { setStatus(undefined); }
      setBusy(false);
    }
  };
  return <Space wrap size="small">
    <Typography.Text type={present && !installed ? "warning" : "secondary"}>
      {t(prefix + (!status ? "unknown" : installed ? "verified" : present ? "invalid" : "notInstalled"))}
    </Typography.Text>
    <Button size="small" disabled={disabled || busy} onClick={() => void act()}>
      {t(prefix + "refresh")}
    </Button>
    {installed && <Switch checked={state === "enabled"} disabled={disabled || busy} onChange={(checked) => void act(() => onToggle(checked))}/>}
    {!present && <Button size="small" disabled={disabled || busy || !status?.trusted} onClick={() => void act(installPaddleOcrPack)}>
      {t(prefix + "install")}
    </Button>}
    {present && <Popconfirm title={t(prefix + "removeConfirm")} onConfirm={() => act(() => uninstallPaddleOcrPack("small"))}>
      <Button size="small" danger disabled={disabled || busy}>{t(prefix + "remove")}</Button>
    </Popconfirm>}
  </Space>;
}
