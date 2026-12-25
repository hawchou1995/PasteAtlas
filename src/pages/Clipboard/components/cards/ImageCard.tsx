import { Button, Input, Modal, Select } from "antd";
import type { CSSProperties, FC } from "react";
import { lazy, Suspense, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSnapshot } from "valtio";
import {
  copyAiResult,
  recognizeClipboardImage,
  saveOcrLayout,
} from "@/commands";
import AssetImage from "@/components/AssetImage";
import { settingsState } from "@/stores/settings";
import type { ClipboardItem } from "@/types/clipboard";
import { getMessageApi } from "@/utils/feedback";
import { cloudOcrProviders, localOcrProviders } from "@/constants/ocrPlugins";
import type { CloudOcrProvider, LocalOcrProvider } from "@/types/settings";
import { ocrMarkdown, ocrTsv } from "./ocrExport";

const ImageTextDialog = lazy(() => import("./ImageTextDialog"));
const CloudOcrDialog = lazy(() => import("./CloudOcrDialog"));
const ImageCard: FC<ClipboardItem> = (props) => {
  const { imageThumbnailPath, id, isSensitive } = props;
  const { clipboard } = useSnapshot(settingsState);
  const { t } = useTranslation("clipboard");
  const [result, setResult] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const style: CSSProperties = {
    maxHeight: clipboard.display.imageMaxHeight,
  };
  const [preferred, setPreferred] = useState<LocalOcrProvider>();
  const [resultProvider, setResultProvider] = useState<LocalOcrProvider>();
  const [cloudOpen, setCloudOpen] = useState(false);
  const [imageSelectionOpen, setImageSelectionOpen] = useState(false);
  const [cloudResultProvider, setCloudResultProvider] = useState<CloudOcrProvider>();
  const fileImage = props.kind === "files";
  const [file] = props.fileEntries ?? [];
  const supportedFile =
    props.fileEntries?.length === 1 &&
    file?.exists &&
    !file.isDir &&
    /\.(png|apng|jpe?g|bmp|tiff?)$/i.test(file.path);
  const providers = localOcrProviders(clipboard.capture).filter(
    (provider) => !fileImage || provider === "native",
  );
  const provider = preferred && providers.includes(preferred)
    ? preferred
    : providers.includes(clipboard.capture.ocrProvider)
      ? clipboard.capture.ocrProvider
      : providers[0];
  const imageSelectionProvider = providers.find((p) => p === provider && (p === "native" || p === "paddleV6"))
    ?? providers.find((p) => p === "paddleV6" || p === "native");
  const clouds = cloudOcrProviders(clipboard.capture);
  const cloudEnabled = !fileImage && clipboard.capture.image && clipboard.capture.imageOcr && !isSensitive && clouds.length > 0;
  const enabled =
    (fileImage ? clipboard.capture.files : clipboard.capture.image) &&
    clipboard.capture.imageOcr &&
    (!fileImage || supportedFile) && providers.length > 0 &&
    !isSensitive;

  // biome-ignore lint/correctness/useExhaustiveDependencies: cancel the viewer on any source or eligibility change.
  useEffect(() => { setImageSelectionOpen(false); }, [enabled, imageSelectionProvider, id, props.contentHash]);

  const handleRecognize = async (regenerate = false) => {
    if (busy || !enabled) return;
    setBusy(true);
    try {
      const next = await recognizeClipboardImage(id, regenerate, provider);
      setResult(next);
      setResultProvider(provider);
      setCloudResultProvider(undefined);
    } catch {
      // Command wrapper reports unavailable engine / busy / limits.
    } finally {
      setBusy(false);
    }
  };
  const handleCopy = async (markdown: boolean) => {
    if (result === null || (!enabled && !cloudEnabled)) return;
    try {
      await copyAiResult(markdown ? ocrMarkdown(result) : ocrTsv(result));
    } catch {
      // Native wrapper reports copy errors.
    }
  };
  const handleSaveLayout = async () => {
    if (busy || (!enabled && !cloudEnabled)) return;
    setBusy(true);
    try {
      if (await saveOcrLayout(id, resultProvider, cloudResultProvider))
        getMessageApi().success(t("ocr.layoutSaved"));
    } catch {
      // Native command reports recognition and export errors.
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <AssetImage
        className="self-start"
        src={imageThumbnailPath}
        style={style}
      />
      {enabled ? (
        <button
          className="self-start border-0 bg-transparent px-1 text-ant-primary text-xs"
          disabled={busy}
          onClick={(event) => {
            event.stopPropagation();
            void handleRecognize();
          }}
          onDoubleClick={(event) => event.stopPropagation()}
          onMouseDown={(event) => event.stopPropagation()}
          type="button"
        >
          {busy ? t("ocr.running") : t(fileImage ? "ocr.fileOpen" : "ocr.open")}
        </button>
      ) : null}
      {!fileImage && enabled && imageSelectionProvider ? (
        <button className="self-start border-0 bg-transparent px-1 text-ant-primary text-xs" type="button" disabled={busy}
          onClick={(event) => { event.stopPropagation(); setImageSelectionOpen(true); }}
          onDoubleClick={(event) => event.stopPropagation()} onMouseDown={(event) => event.stopPropagation()}>
          {t("ocr.imageSelection")}
        </button>
      ) : null}
      {!fileImage && enabled && imageSelectionProvider && imageSelectionOpen ? (
        <Suspense fallback={null}>
          <ImageTextDialog key={`${id}:${props.contentHash}:${imageSelectionProvider}`} id={id} contentHash={props.contentHash} provider={imageSelectionProvider} close={() => setImageSelectionOpen(false)} />
        </Suspense>
      ) : null}
      {cloudEnabled ? (
        <button className="self-start border-0 bg-transparent px-1 text-ant-primary text-xs" type="button"
          onClick={(event)=>{event.stopPropagation();setCloudOpen(true);}}
          onDoubleClick={(event)=>event.stopPropagation()} onMouseDown={(event)=>event.stopPropagation()}>
          {t("ocr.cloudTitle")}
        </button>
      ) : null}
      {cloudEnabled && cloudOpen ? (
        <Suspense fallback={null}>
          <CloudOcrDialog id={id} providers={clouds} close={()=>setCloudOpen(false)}
            onResult={(text, cloud)=>{setResult(text);setResultProvider(undefined);setCloudResultProvider(cloud);setCloudOpen(false);}} />
        </Suspense>
      ) : null}
      {(enabled || cloudEnabled) && result !== null && !cloudOpen ? (
        <Modal
          closable={!busy}
          footer={null}
          keyboard={!busy}
          mask={{ closable: !busy }}
          onCancel={() => setResult(null)}
          open
          title={t("ocr.title")}
        >
          {/* biome-ignore lint/a11y/noStaticElementInteractions: prevent portal events reaching the selectable parent card. */}
          <div
            className="flex flex-col gap-2"
            onClick={(event) => event.stopPropagation()}
            onDoubleClick={(event) => event.stopPropagation()}
            onMouseDown={(event) => event.stopPropagation()}
            role="presentation"
          >
            <p className="text-ant-secondary text-xs">{t(cloudResultProvider ? "ocr.cloudWarning" : fileImage ? "ocr.fileWarning" : "ocr.warning")}</p>
            <div className="flex flex-wrap items-center gap-2">
              <Select<LocalOcrProvider>
                className="min-w-36"
                disabled={busy}
                value={provider}
                options={providers.map((value) => ({ value, label: t(`ocr.providers.${value}`) }))}
                onChange={setPreferred}
                aria-label={t("ocr.engine")}
              />
              <Button loading={busy} disabled={!enabled || !provider} onClick={() => void handleRecognize(true)}>
                {t("ocr.regenerate")}
              </Button>
              {cloudEnabled ? <Button disabled={busy} onClick={()=>setCloudOpen(true)}>{t("ocr.cloudTitle")}</Button> : null}
            </div>
            {cloudResultProvider || resultProvider ? <p className="text-ant-secondary text-xs">{t("ocr.resultEngine", { name: cloudResultProvider ? t(`ocr.cloudProviders.${cloudResultProvider}`) : t(`ocr.providers.${resultProvider}`) })}</p> : null}
            <Input.TextArea
              aria-label={t("ocr.title")}
              autoSize={{ maxRows: 12, minRows: 4 }}
              readOnly
              value={result}
            />
            <p className="text-ant-secondary text-xs">{t(cloudResultProvider ? "ocr.cloudLayoutHint" : "ocr.layoutHint")}</p>
            <div className="flex flex-wrap gap-2">
              <Button disabled={busy} onClick={() => void handleCopy(false)}>
                {t("ocr.copyTsv")}
              </Button>
              <Button disabled={busy} onClick={() => void handleCopy(true)}>
                {t("ocr.copyMarkdown")}
              </Button>
              <Button loading={busy} onClick={() => void handleSaveLayout()}>
                {t("ocr.saveLayout")}
              </Button>{" "}
            </div>
          </div>
        </Modal>
      ) : null}
    </>
  );
};
export default ImageCard;
