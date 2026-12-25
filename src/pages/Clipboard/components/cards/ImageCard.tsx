import { Button, Input, Modal } from "antd";
import type { CSSProperties, FC } from "react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useSnapshot } from "valtio";
import {
  copyAiResult,
  recognizeClipboardImage,
  saveOcrLayout,
  setClipboardWindowAutoHideSuspended,
} from "@/commands";
import AssetImage from "@/components/AssetImage";
import { settingsState } from "@/stores/settings";
import type { ClipboardItem } from "@/types/clipboard";
import { getMessageApi } from "@/utils/feedback";
import { isMac } from "@/utils/is";
import { ocrMarkdown, ocrTsv } from "./ocrExport";

const ImageCard: FC<ClipboardItem> = (props) => {
  const { imageThumbnailPath, id, isSensitive } = props;
  const { clipboard } = useSnapshot(settingsState);
  const { t } = useTranslation("clipboard");
  const [result, setResult] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const style: CSSProperties = {
    maxHeight: clipboard.display.imageMaxHeight,
  };
  const customOcr = clipboard.capture.ocrProvider !== "native";
  const enabled =
    clipboard.capture.imageOcr && (!isMac || customOcr) && !isSensitive;

  const handleRecognize = async () => {
    if (busy || !enabled) return;
    setBusy(true);
    try {
      if (customOcr) await setClipboardWindowAutoHideSuspended(true);
      setResult(await recognizeClipboardImage(id));
    } catch {
      // Command wrapper reports unavailable engine / busy / limits.
    } finally {
      try {
        if (customOcr) await setClipboardWindowAutoHideSuspended(false);
      } finally {
        setBusy(false);
      }
    }
  };
  const handleCopy = async (markdown: boolean) => {
    if (result === null || !enabled) return;
    try {
      await copyAiResult(markdown ? ocrMarkdown(result) : ocrTsv(result));
    } catch {
      // Native wrapper reports copy errors.
    }
  };
  const handleSaveLayout = async () => {
    if (busy || !enabled) return;
    setBusy(true);
    try {
      await setClipboardWindowAutoHideSuspended(true);
      if (await saveOcrLayout(id))
        getMessageApi().success(t("ocr.layoutSaved"));
    } catch {
      // Native command reports recognition and export errors.
    } finally {
      try {
        await setClipboardWindowAutoHideSuspended(false);
      } finally {
        setBusy(false);
      }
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
          {busy ? t("ocr.running") : t("ocr.open")}
        </button>
      ) : null}
      {enabled && result !== null ? (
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
            <p className="text-ant-secondary text-xs">{t("ocr.warning")}</p>
            <Input.TextArea
              autoSize={{ maxRows: 12, minRows: 4 }}
              readOnly
              value={result}
            />
            <p className="text-ant-secondary text-xs">{t("ocr.layoutHint")}</p>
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
