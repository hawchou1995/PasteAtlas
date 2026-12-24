import { save } from "@tauri-apps/plugin-dialog";
import { Button, Input, Modal, Select, Spin } from "antd";
import type { FC } from "react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  type AiAction,
  copyAiResult,
  exportMcpHandoff,
  previewAiInput,
  runAiAction,
  setClipboardWindowAutoHideSuspended,
} from "@/commands";
import { getMessageApi } from "@/utils/feedback";

const ACTIONS: AiAction[] = [
  "summarize",
  "translateZh",
  "translateEn",
  "polish",
  "custom",
];
let lastEndpoint = "http://127.0.0.1:3425/v1";
let lastModel = "";

interface AiActionsModalProps {
  itemId: string;
  onClose: () => void;
}

/** The user's selected text is previewed before either network submission or local export. */
const AiActionsModal: FC<AiActionsModalProps> = (props) => {
  const { itemId, onClose } = props;
  const { t } = useTranslation("ai");
  const [text, setText] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [endpoint, setEndpoint] = useState(lastEndpoint);
  const [model, setModel] = useState(lastModel);
  const [apiKey, setApiKey] = useState("");
  const [action, setAction] = useState<AiAction>("summarize");
  const [prompt, setPrompt] = useState("");
  const [result, setResult] = useState("");

  useEffect(() => {
    let active = true;
    const load = async () => {
      try {
        const value = await previewAiInput(itemId);
        if (active) setText(value);
      } catch {
        // The command wrapper reports the error; no text is authorized.
      } finally {
        if (active) setLoading(false);
      }
    };
    void load();
    return () => {
      active = false;
    };
  }, [itemId]);

  const handleRun = async () => {
    if (text === null || busy) return;
    setBusy(true);
    setResult("");
    lastEndpoint = endpoint;
    lastModel = model;
    try {
      const response = await runAiAction(itemId, text, {
        action,
        apiKey,
        endpoint,
        model,
        prompt,
      });
      setResult(response);
    } catch {
      // No provider error body or credentials are retained by the app.
    } finally {
      setBusy(false);
    }
  };

  const handleExport = async () => {
    if (text === null || busy) return;
    setBusy(true);
    try {
      await setClipboardWindowAutoHideSuspended(true);
      const path = await save({
        defaultPath: "pasteatlas.pasteatlas-mcp.json",
        filters: [{ extensions: ["json"], name: "PasteAtlas MCP JSON" }],
        title: t("export"),
      });
      if (!path) return;
      await exportMcpHandoff(itemId, text, path);
      getMessageApi().success(t("exported"));
    } catch {
      // Native command errors are surfaced by the wrapper.
    } finally {
      try {
        await setClipboardWindowAutoHideSuspended(false);
      } finally {
        setBusy(false);
      }
    }
  };

  const handleCopy = async () => {
    try {
      await copyAiResult(result);
      getMessageApi().success(t("copied"));
    } catch {
      // No automatic paste or history change.
    }
  };

  const options = ACTIONS.map((value) => {
    return { label: t(`actions.${value}`), value };
  });

  return (
    <Modal
      closable={!busy}
      destroyOnHidden
      footer={null}
      keyboard={!busy}
      mask={{ closable: false }}
      onCancel={onClose}
      open
      title={t("title")}
      width="calc(100% - 24px)"
    >
      <div className="flex max-h-[67vh] flex-col gap-3 overflow-y-auto">
        <p className="m-0 text-ant-secondary text-xs">{t("privacy")}</p>
        {loading ? <Spin /> : null}
        {text !== null ? (
          <>
            <label className="text-xs" htmlFor="ai-source">
              {t("source")}
              <Input.TextArea
                autoSize={{ maxRows: 4, minRows: 2 }}
                id="ai-source"
                readOnly
                value={text}
              />
            </label>
            <label className="text-xs" htmlFor="ai-endpoint">
              {t("endpoint")}
              <Input
                disabled={busy}
                id="ai-endpoint"
                maxLength={512}
                onChange={(e) => {
                  setEndpoint(e.target.value);
                }}
                value={endpoint}
              />
            </label>
            <label className="text-xs" htmlFor="ai-model">
              {t("model")}
              <Input
                disabled={busy}
                id="ai-model"
                maxLength={128}
                onChange={(e) => {
                  setModel(e.target.value);
                }}
                placeholder={t("modelPlaceholder")}
                value={model}
              />
            </label>
            <label className="text-xs" htmlFor="ai-apiKey">
              {t("apiKey")}
              <Input.Password
                autoComplete="off"
                disabled={busy}
                id="ai-apiKey"
                maxLength={2048}
                onChange={(e) => {
                  setApiKey(e.target.value);
                }}
                value={apiKey}
              />
            </label>
            <Select
              aria-label={t("operation")}
              disabled={busy}
              onChange={setAction}
              options={options}
              value={action}
            />
            {action === "custom" ? (
              <Input.TextArea
                aria-label={t("instruction")}
                autoSize={{ maxRows: 3, minRows: 2 }}
                disabled={busy}
                maxLength={1024}
                onChange={(e) => {
                  setPrompt(e.target.value);
                }}
                placeholder={t("instruction")}
                value={prompt}
              />
            ) : null}
            <Button
              disabled={
                !model.trim() ||
                !endpoint.trim() ||
                (action === "custom" && !prompt.trim())
              }
              loading={busy}
              onClick={handleRun}
              type="primary"
            >
              {t("send")}
            </Button>
            {result ? (
              <>
                <label className="text-xs" htmlFor="ai-result">
                  {t("result")}
                  <Input.TextArea
                    autoSize={{ maxRows: 6, minRows: 3 }}
                    id="ai-result"
                    readOnly
                    value={result}
                  />
                </label>
                <Button onClick={handleCopy}>{t("copy")}</Button>
              </>
            ) : null}
            <div className="border-ant-border border-t pt-2">
              <p className="mb-2 text-ant-secondary text-xs">
                {t("handoffNotice")}
              </p>
              <Button block disabled={busy} onClick={handleExport}>
                {t("export")}
              </Button>
            </div>
          </>
        ) : !loading ? (
          <p className="text-ant-secondary">{t("unavailable")}</p>
        ) : null}
      </div>
    </Modal>
  );
};

export default AiActionsModal;
