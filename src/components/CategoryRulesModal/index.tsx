import { Button, Input, Modal, Select, Switch } from "antd";
import type { FC } from "react";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { previewCategoryRules, updateSettings } from "@/commands";
import { settingsState } from "@/stores/settings";
import type { ClipboardGroupRecord } from "@/types/clipboard";
import type { CategoryRule } from "@/types/settings";

const MAX_RULES = 32;

interface DraftRule extends CategoryRule {
  key: number;
}

const toRules = (draft: DraftRule[]): CategoryRule[] => {
  return draft.map(({ key: _key, ...rule }) => rule);
};

/** Ordered local rules. The preview uses a user-entered sample, never the OS clipboard. */
const CategoryRulesModal: FC<{
  groups: ClipboardGroupRecord[];
  initialGroupId?: string;
  onClose: () => void;
}> = (props) => {
  const { groups, initialGroupId, onClose } = props;
  const { t } = useTranslation(["clipboard", "common"]);
  const [draft, setDraft] = useState<DraftRule[]>(() =>
    (settingsState.clipboard.categoryRules ?? []).map((rule, key) => ({
      ...rule,
      key,
    })),
  );
  const nextKey = useRef(draft.length);
  const [sample, setSample] = useState("");
  const [match, setMatch] = useState<number | null | undefined>();
  const [busy, setBusy] = useState(false);
  const groupOptions = groups.map((group) => ({
    label: group.name,
    value: group.id,
  }));
  const valid =
    draft.length <= MAX_RULES &&
    draft.every(
      (rule) =>
        rule.name.trim() &&
        rule.pattern.trim() &&
        groups.some((group) => group.id === rule.groupId),
    );

  const changeDraft = (next: DraftRule[]) => {
    setDraft(next);
    setMatch(undefined);
  };
  const editRule = (index: number, patch: Partial<CategoryRule>) => {
    changeDraft(
      draft.map((entry, i) => (i === index ? { ...entry, ...patch } : entry)),
    );
  };
  const moveRule = (index: number, direction: number) => {
    const next = [...draft];
    const target = index + direction;
    if (target < 0 || target >= next.length) return;
    [next[index], next[target]] = [next[target], next[index]];
    changeDraft(next);
  };
  const preview = async () => {
    setBusy(true);
    setMatch(undefined);
    try {
      setMatch(await previewCategoryRules(toRules(draft), sample));
    } catch {
      // The command wrapper shows a localized error.
    } finally {
      setBusy(false);
    }
  };
  const save = async () => {
    setBusy(true);
    try {
      await updateSettings({ clipboard: { categoryRules: toRules(draft) } });
      onClose();
    } catch {
      // Keep the draft open so invalid rules can be corrected.
    } finally {
      setBusy(false);
    }
  };

  const addRule = () => {
    const target =
      groups.find((group) => group.id === initialGroupId) ?? groups[0];
    if (!target || draft.length >= MAX_RULES) return;

    changeDraft([
      ...draft,
      {
        enabled: true,
        groupId: target.id,
        key: nextKey.current++,
        name: "",
        pattern: "",
      },
    ]);
  };

  return (
    <Modal
      cancelButtonProps={{ disabled: busy }}
      cancelText={t("common:actions.cancel")}
      classNames={{ body: "max-h-[65vh] overflow-auto" }}
      closable={!busy}
      confirmLoading={busy}
      keyboard={!busy}
      mask={{ closable: false }}
      okButtonProps={{ disabled: !valid || busy }}
      okText={t("common:actions.save")}
      onCancel={onClose}
      onOk={save}
      open
      title={t("clipboard:categoryRules.title")}
      width={620}
    >
      <div className="flex flex-col gap-3">
        <span className="text-ant-secondary text-sm">
          {t("clipboard:categoryRules.description")}
        </span>
        <div className="flex max-h-72 flex-col gap-2 overflow-auto">
          {draft.map((rule, index) => (
            <div
              className="flex flex-col gap-1 rounded-2 border border-ant-border p-2"
              key={rule.key}
            >
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-ant-secondary">#{index + 1}</span>
                <Input
                  aria-label={t("clipboard:categoryRules.name")}
                  className="min-w-20 flex-1"
                  disabled={busy}
                  maxLength={32}
                  onChange={(event) =>
                    editRule(index, { name: event.target.value })
                  }
                  placeholder={t("clipboard:categoryRules.name")}
                  value={rule.name}
                />
                <Select
                  aria-label={t("clipboard:categoryRules.target")}
                  className="min-w-28 max-w-full"
                  disabled={busy}
                  onChange={(groupId: string) => editRule(index, { groupId })}
                  options={groupOptions}
                  placeholder={t("clipboard:categoryRules.target")}
                  status={
                    groups.some((group) => group.id === rule.groupId)
                      ? undefined
                      : "error"
                  }
                  value={
                    groups.some((group) => group.id === rule.groupId)
                      ? rule.groupId
                      : undefined
                  }
                />
                <Switch
                  aria-label={t("clipboard:categoryRules.enabled")}
                  checked={rule.enabled}
                  disabled={busy}
                  onChange={(enabled) => editRule(index, { enabled })}
                />
              </div>
              <Input
                aria-label={t("clipboard:categoryRules.pattern")}
                disabled={busy}
                maxLength={512}
                onChange={(event) =>
                  editRule(index, { pattern: event.target.value })
                }
                placeholder={t("clipboard:categoryRules.pattern")}
                value={rule.pattern}
              />
              <div className="flex justify-end gap-1">
                <Button
                  disabled={busy || index === 0}
                  onClick={() => moveRule(index, -1)}
                  size="small"
                >
                  {t("clipboard:categoryRules.up")}
                </Button>
                <Button
                  disabled={busy || index === draft.length - 1}
                  onClick={() => moveRule(index, 1)}
                  size="small"
                >
                  {t("clipboard:categoryRules.down")}
                </Button>
                <Button
                  danger
                  disabled={busy}
                  onClick={() =>
                    changeDraft(draft.filter((_, i) => i !== index))
                  }
                  size="small"
                >
                  {t("common:actions.delete")}
                </Button>
              </div>
            </div>
          ))}
        </div>
        <Button
          disabled={busy || draft.length >= MAX_RULES || groups.length === 0}
          onClick={addRule}
        >
          {t("common:actions.add")}
        </Button>
        {groups.length === 0 && (
          <span className="text-ant-secondary text-sm">
            {t("clipboard:categoryRules.noGroups")}
          </span>
        )}
        <Input.TextArea
          aria-label={t("clipboard:categoryRules.sample")}
          disabled={busy}
          maxLength={16384}
          onChange={(event) => {
            setSample(event.target.value);
            setMatch(undefined);
          }}
          placeholder={t("clipboard:categoryRules.sample")}
          rows={2}
          value={sample}
        />
        <div className="flex items-center gap-2">
          <Button disabled={busy || !valid || !sample} onClick={preview}>
            {t("clipboard:categoryRules.preview")}
          </Button>
          {match !== undefined && (
            <span className="text-ant-secondary">
              {match === null
                ? t("clipboard:categoryRules.noMatch")
                : t("clipboard:categoryRules.matched", {
                    name: draft[match]?.name,
                  })}
            </span>
          )}
        </div>
      </div>
    </Modal>
  );
};

export default CategoryRulesModal;
