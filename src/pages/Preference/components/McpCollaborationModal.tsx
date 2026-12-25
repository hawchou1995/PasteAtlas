import { confirm } from "@tauri-apps/plugin-dialog";
import { Button, Checkbox, Input, Modal, Select, Typography } from "antd";
import type { FC } from "react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  createClipboardGroup,
  listClipboardGroups,
  type McpProposalReview,
  type McpReviewedItem,
  type McpShareSetup,
  mcpApplyMove,
  mcpFinishProposal,
  mcpPreviewItems,
  mcpPublishShare,
  mcpReadProposal,
  mcpRevokeShare,
  previewCategoryRules,
  updateClipboardGroup,
  updateSettings,
  type ValidatedThemeCss,
  validateThemeCss,
} from "@/commands";
import { settingsState } from "@/stores/settings";
import type { ClipboardGroupRecord } from "@/types/clipboard";
import {
  commitReviewedTheme,
  type ReviewedTheme,
} from "../services/reviewedTheme";
import { ThemeSample } from "./settingControls/ThemeSample";

interface Props {
  groups: ClipboardGroupRecord[];
  onClose: () => void;
  onChanged: () => void;
}

/** Explicit local grant and native review; agent cannot invoke desktop commands. */
const McpCollaborationModal: FC<Props> = ({ groups, onClose, onChanged }) => {
  const { t } = useTranslation("clipboard");
  const msg = (key: string) => t(`mcp.${key}`);
  const [selected, setSelected] = useState<string[]>([]);
  const [setup, setSetup] = useState<McpShareSetup>();
  const [review, setReview] = useState<McpProposalReview | null>(null);
  const proposal = review?.proposal;
  const [candidateGroup, setCandidateGroup] = useState<string>();
  const [candidates, setCandidates] = useState<McpReviewedItem[]>([]);
  const [checked, setChecked] = useState<string[]>([]);
  const chosen = candidates.filter(
    ({ item }) => checked.includes(item.id) && selected.includes(item.groupId),
  );
  const [sample, setSample] = useState("");
  const [preview, setPreview] = useState<string>();
  const [themeReview, setThemeReview] = useState<
    (ReviewedTheme & { tokens: ValidatedThemeCss }) | null
  >(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    try {
      await work();
    } catch {
      // Native command wrapper already reports an error; keep reviewed data visible.
      setStatus(msg("failed"));
    } finally {
      setBusy(false);
    }
  };

  const grant = () =>
    run(async () => {
      const expectedGroups = groups
        .filter((g) => selected.includes(g.id))
        .map((g) => ({ id: g.id, name: g.name }));
      const names = expectedGroups.map((g) => g.name);
      const exactItems = chosen
        .map(({ item }) => `[${msg(item.kind)}] ${item.text}`)
        .join("\n---\n");
      if (
        !(await confirm(
          `${msg("grantWarning")}\n${names.join("\n")}\n${exactItems}`,
          {
            kind: "warning",
            title: msg("title"),
          },
        ))
      )
        return;
      setSetup(await mcpPublishShare(expectedGroups, chosen));
      setReview(null);
      setStatus(msg("granted"));
    });
  const revoke = () =>
    run(async () => {
      await mcpRevokeShare();
      setSetup(undefined);
      setCandidates([]);
      setChecked([]);
      setReview(null);
      setStatus(msg("revoked"));
    });
  const refresh = () =>
    run(async () => {
      const next = await mcpReadProposal();
      setReview(next);
      setThemeReview(null);
      if (next?.proposal.action.kind === "theme") {
        const css = next.proposal.action.css;
        const before = settingsState.appearance.customThemeCss ?? "";
        const tokens = await validateThemeCss(css);
        setThemeReview({ before, css, tokens });
      }
      setPreview(undefined);
      setStatus(msg("review"));
    });

  const action = proposal?.action;
  const target =
    action && "groupId" in action
      ? groups.find((g) => g.id === action.groupId && !g.isHidden)
      : undefined;
  const canApply =
    action?.kind === "createGroup" ||
    (action?.kind === "theme" && themeReview?.css === action.css) ||
    ((action?.kind === "renameGroup" ||
      action?.kind === "categoryRule" ||
      action?.kind === "moveItems") &&
      !!target);
  const rule =
    action?.kind === "categoryRule"
      ? {
          enabled: true,
          groupId: action.groupId,
          name: action.name,
          pattern: action.pattern,
        }
      : undefined;

  const testRule = () =>
    run(async () => {
      if (!rule) return;
      const result = await previewCategoryRules([rule], sample);
      setPreview(result === 0 ? msg("match") : msg("noMatch"));
    });

  const dismiss = () =>
    run(async () => {
      if (!proposal) return;
      await mcpFinishProposal(proposal);
      setReview(null);
      setStatus(msg("dismissed"));
    });

  const apply = () =>
    run(async () => {
      if (!proposal || !action || !canApply) return;
      const detail =
        action.kind === "moveItems"
          ? (review?.items ?? [])
              .map(
                (item) =>
                  `${groups.find((g) => g.id === item.groupId)?.name ?? item.groupId} → ${target?.name ?? action.groupId}\n${item.text}`,
              )
              .join("\n---\n")
          : action.kind === "theme" && themeReview
            ? JSON.stringify(
                { after: action.css, before: themeReview.before },
                null,
                2,
              )
            : JSON.stringify(action, null, 2);
      // Native dialog is deliberately separate from any custom CSS preview.
      if (
        !(await confirm(
          `${msg("applyWarning")}\n${target?.name ?? ""}\n${detail}`,
          { kind: "warning", title: msg("title") },
        ))
      )
        return;
      // Ensure the current group still matches the owner's reviewed target.
      if (target) {
        const current = (await listClipboardGroups()).find(
          (g) => g.id === target.id,
        );
        if (
          !current ||
          current.updatedAt !== target.updatedAt ||
          current.isHidden
        ) {
          setStatus(msg("changed"));
          return;
        }
      }
      const rules = settingsState.clipboard.categoryRules ?? [];
      if (rule && rules.length >= 32) {
        setStatus(msg("ruleLimit"));
        return;
      }
      // Native transaction revalidates all moved items and consumes the exact proposal.
      if (action.kind === "moveItems") {
        await mcpApplyMove(proposal);
        setSetup(undefined);
        setReview(null);
        setStatus(msg("applied"));
        onChanged();
        return;
      }
      if (action.kind === "theme" && themeReview) {
        const applied = await commitReviewedTheme(
          themeReview,
          action.css,
          () => settingsState.appearance.customThemeCss ?? "",
          validateThemeCss,
          () => mcpFinishProposal(proposal),
          (css) => updateSettings({ appearance: { customThemeCss: css } }),
        );
        setThemeReview(null);
        setReview(null);
        setStatus(msg(applied ? "applied" : "changed"));
        if (applied) onChanged();
        return;
      }
      // Consumption compares the exact approved proposal, rechecks consent and removes it.
      await mcpFinishProposal(proposal);
      setReview(null);
      if (action.kind === "createGroup") {
        await createClipboardGroup({
          icon: "i-lets-icons:folder",
          isHidden: false,
          name: action.name,
        });
      } else if (action.kind === "renameGroup" && target) {
        await updateClipboardGroup(target.id, {
          icon: target.icon,
          isHidden: target.isHidden,
          name: action.name,
        });
      } else if (rule) {
        // Native settings validation compiles regex with its existing bounded Rust engine.
        await updateSettings({
          clipboard: { categoryRules: [...rules, rule] },
        });
      }
      setStatus(msg("applied"));
      onChanged();
    });

  const setupPrompt = setup
    ? `${msg("setupPrompt")}\n${JSON.stringify(
        {
          mcpServers: {
            "pasteatlas-collaboration": {
              args: setup.args,
              command: setup.command,
            },
          },
        },
        null,
        2,
      )}`
    : "";
  return (
    <Modal
      closable={!busy}
      footer={null}
      keyboard={!busy}
      mask={{ closable: !busy }}
      onCancel={onClose}
      open
      title={msg("title")}
      width={640}
    >
      <div className="flex flex-col gap-3">
        <Typography.Text type="secondary">{msg("description")}</Typography.Text>
        <Select
          disabled={busy}
          maxCount={32}
          mode="multiple"
          onChange={(ids) => {
            setSelected(ids);
            if (candidateGroup && !ids.includes(candidateGroup)) {
              setCandidateGroup(undefined);
              setCandidates([]);
              setChecked([]);
            }
          }}
          options={groups
            .filter((g) => !g.isHidden)
            .map((g) => ({ label: g.name, value: g.id }))}
          placeholder={msg("select")}
          value={selected}
        />
        {selected.length > 0 && (
          <div className="flex flex-col gap-2 rounded-2 border border-ant-border p-2">
            <Typography.Text type="secondary">
              {msg("candidateNotice")}
            </Typography.Text>
            <Select
              disabled={busy}
              onChange={(id) => {
                setCandidateGroup(id);
                setCandidates([]);
                setChecked([]);
              }}
              options={groups
                .filter((g) => selected.includes(g.id))
                .map((g) => ({ label: g.name, value: g.id }))}
              placeholder={msg("candidateGroup")}
              value={candidateGroup}
            />
            <Button
              disabled={busy || !candidateGroup}
              onClick={() =>
                run(async () => {
                  if (!candidateGroup) return;
                  setCandidates(await mcpPreviewItems(candidateGroup));
                  setChecked([]);
                })
              }
            >
              {msg("loadCandidates")}
            </Button>
            <div className="flex max-h-40 flex-col gap-2 overflow-auto">
              {candidates.map(({ item }) => (
                <Checkbox
                  checked={checked.includes(item.id)}
                  disabled={
                    busy || (!checked.includes(item.id) && checked.length >= 8)
                  }
                  key={item.id}
                  onChange={(e) =>
                    setChecked((current) =>
                      e.target.checked
                        ? [...current, item.id]
                        : current.filter((id) => id !== item.id),
                    )
                  }
                >
                  <span className="whitespace-pre-wrap break-all">
                    [{msg(item.kind)}] {item.text}
                  </span>
                </Checkbox>
              ))}
            </div>
            <Typography.Text>
              {msg("chosen")} {chosen.length}/8
            </Typography.Text>
          </div>
        )}
        <div className="flex flex-wrap gap-2">
          <Button disabled={busy} onClick={grant} type="primary">
            {msg("grant")}
          </Button>
          <Button danger disabled={busy} onClick={revoke}>
            {msg("revoke")}
          </Button>
          <Button disabled={busy} onClick={refresh}>
            {msg("refresh")}
          </Button>
        </div>
        {setup && (
          <>
            <Typography.Text>
              {msg("setup")} {new Date(setup.expiresAt).toLocaleTimeString()}
            </Typography.Text>
            <Typography.Text copyable={{ text: setupPrompt }}>
              {msg("copyPrompt")}
            </Typography.Text>
            <Input.TextArea
              autoSize={{ maxRows: 7, minRows: 3 }}
              readOnly
              value={setupPrompt}
            />
          </>
        )}
        {proposal && (
          <div className="flex flex-col gap-2 rounded-2 border border-ant-border p-3">
            <Typography.Text strong>{msg("review")}</Typography.Text>
            {target && <Typography.Text>{target.name}</Typography.Text>}
            {action?.kind === "moveItems" &&
              review?.items.map((item) => (
                <div
                  className="rounded-1 border border-ant-border p-2"
                  key={item.id}
                >
                  <Typography.Text strong>
                    {groups.find((g) => g.id === item.groupId)?.name ??
                      item.groupId}{" "}
                    → {target?.name}
                  </Typography.Text>
                  <p className="whitespace-pre-wrap break-all">{item.text}</p>
                </div>
              ))}
            <Input.TextArea
              autoSize={{ maxRows: 8, minRows: 3 }}
              readOnly
              value={JSON.stringify(action, null, 2)}
            />
            {action?.kind === "theme" && themeReview?.css === action.css && (
              <div className="grid grid-cols-2 gap-2">
                <ThemeSample mode="light" tokens={themeReview.tokens} />
                <ThemeSample mode="dark" tokens={themeReview.tokens} />
              </div>
            )}
            {rule && (
              <>
                <Input
                  maxLength={4096}
                  onChange={(e) => {
                    setSample(e.target.value);
                    setPreview(undefined);
                  }}
                  placeholder={msg("sample")}
                  value={sample}
                />
                <Button disabled={busy} onClick={testRule}>
                  {msg("test")}
                </Button>
                {preview && <Typography.Text>{preview}</Typography.Text>}
              </>
            )}
            {!canApply && (
              <Typography.Text type="secondary">{msg("inert")}</Typography.Text>
            )}
            <div className="flex gap-2">
              <Button
                disabled={busy || !canApply}
                onClick={apply}
                type="primary"
              >
                {msg("apply")}
              </Button>
              <Button disabled={busy} onClick={dismiss}>
                {msg("dismiss")}
              </Button>
            </div>
          </div>
        )}
        {status && <Typography.Text role="status">{status}</Typography.Text>}
      </div>
    </Modal>
  );
};

export default McpCollaborationModal;
