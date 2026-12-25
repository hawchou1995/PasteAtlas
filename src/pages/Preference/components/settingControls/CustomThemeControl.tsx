import { Button, Input, Modal, Segmented, Space } from "antd";
import type { FC } from "react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  exportThemeCss,
  importThemeCss,
  updateSettings,
  type ValidatedThemeCss,
  validateThemeCss,
} from "@/commands";
import {
  exampleThemeCss,
  MAX_THEME_CSS_BYTES,
  type ThemeMode,
  themeSurfaceStyle,
} from "@/styles/customTheme";

interface Props {
  disabled: boolean;
  css: string;
}

/** Edits a bounded CSS draft and uses synthetic content for the preview. */
const CustomThemeControl: FC<Props> = ({ disabled, css }) => {
  const { t } = useTranslation("preferences");
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState("");
  const [mode, setMode] = useState<ThemeMode>("light");
  const [saving, setSaving] = useState(false);
  const [fileBusy, setFileBusy] = useState(false);
  const busy = saving || fileBusy;
  const [importError, setImportError] = useState(false);
  const [validation, setValidation] = useState<{
    source: string;
    tokens: ValidatedThemeCss | null;
  } | null>(null);
  const prefix = "schema.settings.appearance.customThemeCss.";
  const valid = validation?.source === draft ? validation.tokens : null;
  const pending = validation?.source !== draft;
  const oversized =
    new TextEncoder().encode(draft).length > MAX_THEME_CSS_BYTES;

  useEffect(() => {
    if (!open || oversized) return;
    let stale = false;
    const check = async () => {
      try {
        const tokens = await validateThemeCss(draft);
        if (!stale) setValidation({ source: draft, tokens });
      } catch {
        if (!stale) setValidation({ source: draft, tokens: null });
      }
    };
    const timer = setTimeout(() => {
      void check();
    }, 200);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [draft, open, oversized]);

  const changeDraft = (value: string) => {
    setImportError(false);
    setDraft(value);
  };

  const openEditor = () => {
    setValidation(null);
    setDraft(css);
    setImportError(false);
    setOpen(true);
  };

  const importCss = async () => {
    setFileBusy(true);
    setImportError(false);
    try {
      const content = await importThemeCss();
      if (content !== null) changeDraft(content);
    } catch {
      setImportError(true);
    } finally {
      setFileBusy(false);
    }
  };

  const exportCss = async () => {
    if (!valid || oversized || busy) return;
    setFileBusy(true);
    try {
      await exportThemeCss(draft);
    } catch {
      // Standard command feedback reports export failure.
    } finally {
      setFileBusy(false);
    }
  };

  const applyTheme = async () => {
    if (!valid || oversized || importError || busy) return;
    setSaving(true);
    try {
      await updateSettings({ appearance: { customThemeCss: draft } });
      setOpen(false);
    } catch {
      // Standard command error feedback keeps the current draft available.
    } finally {
      setSaving(false);
    }
  };

  return (
    <>
      <Button disabled={disabled} onClick={openEditor}>
        {t(`${prefix}edit`)}
      </Button>
      <Modal
        cancelButtonProps={{ disabled: busy }}
        confirmLoading={saving}
        destroyOnHidden
        okButtonProps={{ disabled: !valid || oversized || importError || busy }}
        okText={t(`${prefix}apply`)}
        onCancel={() => {
          if (busy) return;
          setOpen(false);
        }}
        onOk={applyTheme}
        open={open}
        title={t(`${prefix}title`)}
        width={680}
      >
        <div className="flex flex-col gap-3">
          <p className="m-0 text-ant-secondary">{t(`${prefix}help`)}</p>
          <Space wrap>
            <Button disabled={busy} onClick={importCss}>
              {t(`${prefix}import`)}
            </Button>
            <Button disabled={!valid || oversized || busy} onClick={exportCss}>
              {t(`${prefix}export`)}
            </Button>
            <Button
              disabled={busy}
              onClick={() => changeDraft(exampleThemeCss)}
            >
              {t(`${prefix}example`)}
            </Button>
            <Button disabled={busy} onClick={() => changeDraft("")}>
              {t(`${prefix}reset`)}
            </Button>
          </Space>
          <Input.TextArea
            aria-label={t(`${prefix}title`)}
            autoSize={{ maxRows: 12, minRows: 7 }}
            className="font-mono"
            disabled={busy}
            maxLength={MAX_THEME_CSS_BYTES}
            onChange={(event) => changeDraft(event.target.value)}
            placeholder={exampleThemeCss}
            spellCheck={false}
            value={draft}
          />
          <p aria-live="polite" className="m-0 text-ant-secondary">
            {t(
              prefix +
                (importError
                  ? "importError"
                  : oversized
                    ? "tooLarge"
                    : pending
                      ? "validating"
                      : valid
                        ? "valid"
                        : "invalid"),
            )}
          </p>
          <div className="flex items-center justify-between">
            <span className="font-medium">{t(`${prefix}preview`)}</span>
            <Segmented
              onChange={setMode}
              options={[
                { label: t(`${prefix}light`), value: "light" },
                { label: t(`${prefix}dark`), value: "dark" },
              ]}
              value={mode}
            />
          </div>
          <div
            className="atlas-shell"
            style={themeSurfaceStyle(mode, valid, true)}
          >
            <div className="atlas-masthead flex items-center px-3">
              <span className="atlas-wordmark">
                {t(`${prefix}sampleHeading`)}
              </span>
            </div>
            <div className="flex flex-col gap-2 p-3">
              <div className="atlas-card">{t(`${prefix}sample`)}</div>
              <div className="atlas-card" data-theme-preview-selected="true">
                {t(`${prefix}sampleSelected`)}
              </div>
            </div>
            <div className="atlas-footer flex items-center px-3">
              <span className="atlas-status flex items-center gap-1.5">
                <span aria-hidden="true" className="atlas-signal" />
                {t(`${prefix}sampleStatus`)}
              </span>
            </div>
          </div>
        </div>
      </Modal>
    </>
  );
};

export default CustomThemeControl;
