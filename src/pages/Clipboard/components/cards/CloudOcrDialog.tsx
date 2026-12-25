import { Button, Input, Modal, Select } from "antd";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { recognizeCloudOcr } from "@/commands";
import type { CloudOcrCredentials, CloudOcrProvider } from "@/types/settings";

interface Props {
  id: string;
  providers: CloudOcrProvider[];
  close: () => void;
  onResult: (text: string, provider: CloudOcrProvider) => void;
}
export default function CloudOcrDialog({ id, providers, close, onResult }: Props) {
  const { t } = useTranslation("clipboard");
  const [selected, setSelected] = useState<CloudOcrProvider>(providers[0]);
  const [first, setFirst] = useState("");
  const [second, setSecond] = useState("");
  const [token, setToken] = useState("");
  const [busy,setBusy] = useState(false);
  const provider = providers.includes(selected) ? selected : providers[0];
  const twoPart = provider !== "baiduAccurate";
  const sts = provider === "tencentAccurate" || provider === "alibabaGeneral";
  const clear = () => { setFirst(""); setSecond(""); setToken(""); };
  const firstLabel = provider === "googleVision" ? "Project ID"
    : provider === "azureRead" ? "Azure resource name"
    : provider === "tencentAccurate" ? "SecretId"
    : provider === "alibabaGeneral" ? "AccessKey ID" : "Access Token";
  const secondLabel = provider === "googleVision" ? "OAuth Access Token"
    : provider === "azureRead" ? "Subscription Key"
    : provider === "tencentAccurate" ? "SecretKey" : "AccessKey Secret";
  const run = async () => {
    if (busy || !provider || !first.trim() || (twoPart && !second.trim())) return;
    const optionalToken = token.trim() || undefined;
    let creds: CloudOcrCredentials;
    switch (provider) {
      case "baiduAccurate": creds={type:"baiduAccessToken",token:first.trim()}; break;
      case "googleVision": creds={type:"googleAccessToken",project:first.trim(),token:second.trim()}; break;
      case "azureRead": creds={type:"azureSubscriptionKey",resource:first.trim(),key:second.trim()}; break;
      case "tencentAccurate": creds={type:"tencentSecret",secretId:first.trim(),secretKey:second.trim(),sessionToken:optionalToken}; break;
      case "alibabaGeneral": creds={type:"alibabaSecret",accessKeyId:first.trim(),accessKeySecret:second.trim(),securityToken:optionalToken}; break;
    }
    setBusy(true);
    clear();
    try { onResult(await recognizeCloudOcr(id,provider,creds), provider); }
    catch { /* Native response remains generic; credentials are never logged. */ }
    finally { setBusy(false); clear(); }
  };
  return (
    <Modal open title={t("ocr.cloudTitle")} footer={null} closable={!busy} keyboard={!busy}
      mask={{closable:!busy}} onCancel={()=>{if(!busy){clear();close();}}}>
      {/* biome-ignore lint/a11y/noStaticElementInteractions: keep modal events out of the selectable card. */}
      <div className="flex flex-col gap-3" role="presentation"
        onClick={(e)=>e.stopPropagation()} onDoubleClick={(e)=>e.stopPropagation()}
        onMouseDown={(e)=>e.stopPropagation()}>
        <p className="text-ant-secondary text-xs">{t("ocr.cloudWarning")}</p>
        <Select<CloudOcrProvider> disabled={busy} value={provider} onChange={(p)=>{clear();setSelected(p);}}
          options={providers.map((value)=>({value,label:t(`ocr.cloudProviders.${value}`)}))}
          aria-label={t("ocr.engine")} />
        <Input.Password disabled={busy} autoComplete="off" placeholder={firstLabel} aria-label={firstLabel}
          value={first} onChange={(e)=>setFirst(e.target.value)} />
        {twoPart ? <Input.Password disabled={busy} autoComplete="off" placeholder={secondLabel}
          aria-label={secondLabel} value={second} onChange={(e)=>setSecond(e.target.value)} /> : null}
        {sts ? <Input.Password disabled={busy} autoComplete="off" placeholder="STS token (optional)"
          aria-label="STS token (optional)" value={token} onChange={(e)=>setToken(e.target.value)} /> : null}
        <Button type="primary" loading={busy} disabled={!provider||!first.trim()||(twoPart&&!second.trim())}
          onClick={()=>void run()}>{t("ocr.cloudRecognize")}</Button>
      </div>
    </Modal>
  );
}
