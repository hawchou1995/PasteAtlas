import {
  Alert,
  Button,
  Checkbox,
  Input,
  Modal,
  Select,
  Typography,
} from "antd";
import type { FC } from "react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  type CloudSyncLocation,
  cloudSyncExport,
  cloudSyncImport,
  listClipboardGroups,
  type McpReviewedItem,
  mcpPreviewItems,
} from "@/commands";
import type { ClipboardGroupRecord } from "@/types/clipboard";

interface Props {
  onClose: () => void;
}

/** Deliberate one-shot selected-text snapshot; credentials never enter persisted settings. */
const CloudSyncModal: FC<Props> = ({ onClose }) => {
  const { i18n } = useTranslation();
  const zh = i18n.language.startsWith("zh");
  const t = (cn: string, en: string) => (zh ? cn : en);
  const [provider, setProvider] = useState<"local" | "webDav" | "s3" | "drive">(
    "local",
  );
  const [groups, setGroups] = useState<ClipboardGroupRecord[]>([]);
  const [group, setGroup] = useState<string>();
  const [candidates, setCandidates] = useState<McpReviewedItem[]>([]);
  const [checked, setChecked] = useState<string[]>([]);
  const [passphrase, setPassphrase] = useState("");
  const [repeatPassphrase, setRepeatPassphrase] = useState("");
  const [url, setUrl] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [presignedUrl, setPresignedUrl] = useState("");
  const [snapshotId, setSnapshotId] = useState("");
  const [accessToken, setAccessToken] = useState("");
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);
  const chosen = candidates.filter(({ item }) => checked.includes(item.id));
  const clearSecrets = () => {
    setPassphrase("");
    setRepeatPassphrase("");
    setPassword("");
    setUsername("");
    setPresignedUrl("");
    setAccessToken("");
  };
  const run = async (work: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setStatus("");
    try {
      await work();
    } catch {
      setStatus(
        t(
          "操作未完成；请检查设置或口令。",
          "Operation not completed. Check settings or passphrase.",
        ),
      );
    } finally {
      setBusy(false);
    }
  };
  const location = (): CloudSyncLocation => {
    switch (provider) {
      case "local":
        return { kind: "local" };
      case "webDav":
        return { kind: "webDav", request: { password, url, username } };
      case "s3":
        return { kind: "s3", request: { url: presignedUrl } };
      case "drive":
        return { kind: "drive", request: { accessToken, snapshotId } };
    }
  };
  const passphraseBytes = new TextEncoder().encode(passphrase).length;
  const ready =
    passphraseBytes >= 12 &&
    passphraseBytes <= 128 &&
    (provider === "local" ||
      (provider === "webDav" && Boolean(url && username && password)) ||
      (provider === "s3" && Boolean(presignedUrl)) ||
      (provider === "drive" && Boolean(snapshotId && accessToken)));

  const upload = () =>
    run(async () => {
      try {
        if (await cloudSyncExport(chosen, passphrase, location())) {
          setStatus(t("已加密并保存快照。", "Encrypted snapshot saved."));
          setChecked([]);
        }
      } finally {
        clearSecrets();
      }
    });
  const restore = () =>
    run(async () => {
      try {
        const result = await cloudSyncImport(passphrase, location(), group);
        if (result) {
          setStatus(
            result.approved
              ? t(
                  `已新增 ${result.appended} 条，跳过重复 ${result.skipped} 条。`,
                  `Added ${result.appended}; skipped ${result.skipped} duplicates.`,
                )
              : t(
                  "已解密，仅预览，未导入。",
                  "Decrypted preview; not imported.",
                ),
          );
        }
      } finally {
        clearSecrets();
      }
    });

  return (
    <Modal
      closable={!busy}
      footer={null}
      keyboard={!busy}
      mask={{ closable: !busy }}
      onCancel={onClose}
      open
      title={t("加密云同步 · 快照", "Encrypted sync · snapshots")}
      width={620}
    >
      <div className="flex flex-col gap-3">
        <Alert
          description={t(
            "仅手动选中最多 8 条普通文本（每条 512 字节），本机加密后传送。还原经确认后仅追加，跳过重复项，不覆盖或删除历史。口令和服务凭据不保存。",
            "Select up to eight plain-text items (512 bytes each). Encryption happens locally. Restore shows an explicit append-only review, skips duplicates and never overwrites or deletes history. Credentials are not saved.",
          )}
          showIcon
          title={t("默认关闭自动同步", "No automatic sync")}
          type="warning"
        />
        <Select
          aria-label={t("同步提供商", "Sync provider")}
          disabled={busy}
          onChange={(value) => {
            if (
              value !== "local" &&
              value !== "webDav" &&
              value !== "s3" &&
              value !== "drive"
            )
              return;
            clearSecrets();
            setProvider(value);
          }}
          options={[
            {
              label: t(
                "本地加密文件 / 网盘客户端",
                "Encrypted file / cloud drive client",
              ),
              value: "local",
            },
            { label: "WebDAV (HTTPS)", value: "webDav" },
            { label: "AWS S3 (presigned URL)", value: "s3" },
            { label: "Google Drive (appDataFolder)", value: "drive" },
            {
              disabled: true,
              label: t(
                "百度网盘（直连授权待实现）",
                "Baidu Netdisk (direct authorization pending)",
              ),
              value: "baidu",
            },
          ]}
          value={provider}
        />
        {provider === "webDav" && (
          <div className="flex flex-col gap-2">
            <Typography.Text type="secondary">
              {t(
                "填写新快照的完整 HTTPS 文件地址。使用专用应用密码，不使用浏览器登录状态；已有文件不会覆盖。",
                "Enter a complete HTTPS object URL. Use a dedicated app password, not browser session credentials. Existing files are not overwritten.",
              )}
            </Typography.Text>
            <Input
              aria-label={t("WebDAV 快照地址", "WebDAV object URL")}
              autoComplete="off"
              disabled={busy}
              maxLength={2048}
              onChange={(event) => setUrl(event.target.value)}
              placeholder="https://…/paste3000-<UUID>.paste3000sync"
              value={url}
            />
            <Button
              disabled={busy}
              onClick={() => {
                const id = crypto.randomUUID();
                try {
                  const endpoint = new URL(url);
                  if (
                    endpoint.protocol !== "https:" ||
                    !endpoint.pathname.endsWith("/")
                  )
                    throw new Error("invalid folder URL");
                  if (
                    endpoint.username ||
                    endpoint.password ||
                    endpoint.search ||
                    endpoint.hash
                  )
                    throw new Error("folder URL must not contain credentials");
                  endpoint.pathname += `paste3000-${id}.paste3000sync`;
                  setUrl(endpoint.toString());
                } catch {
                  setStatus(
                    t(
                      "请先填写以 / 结尾的 HTTPS 目录地址。",
                      "Enter an HTTPS folder URL ending in / first.",
                    ),
                  );
                }
              }}
            >
              {t(
                "为目录生成新快照文件名",
                "Generate unique object name for folder",
              )}
            </Button>
            <Input
              aria-label={t("WebDAV 用户名", "WebDAV username")}
              autoComplete="off"
              disabled={busy}
              maxLength={256}
              onChange={(event) => setUsername(event.target.value)}
              placeholder={t("WebDAV 用户名", "WebDAV username")}
              value={username}
            />
            <Input.Password
              aria-label={t("WebDAV 应用密码", "WebDAV app password")}
              autoComplete="new-password"
              disabled={busy}
              maxLength={1024}
              onChange={(event) => setPassword(event.target.value)}
              placeholder={t("专用应用密码", "Dedicated app password")}
              value={password}
            />
          </div>
        )}
        {provider === "s3" && (
          <div className="flex flex-col gap-2">
            <Typography.Text type="secondary">
              {t(
                "使用本人生成的、15 分钟以内的 AWS S3 单对象预签名 HTTPS URL。上传 URL 必须签署 If-None-Match: *；下载 URL 单独生成。文件名为 paste3000-<UUID>.paste3000sync。",
                "Use your own AWS S3 object-scoped HTTPS presigned URL (max 15 minutes). Upload must sign If-None-Match: *; use a separate download URL. Name: paste3000-<UUID>.paste3000sync.",
              )}
            </Typography.Text>
            <Input.Password
              aria-label={t("S3 预签名地址", "S3 presigned URL")}
              autoComplete="new-password"
              disabled={busy}
              maxLength={8192}
              onChange={(event) => setPresignedUrl(event.target.value)}
              placeholder={t("S3 预签名 HTTPS 地址", "S3 presigned HTTPS URL")}
              value={presignedUrl}
            />
          </div>
        )}
        {provider === "drive" && (
          <div className="flex flex-col gap-2">
            <Typography.Text type="secondary">
              {t(
                "需要本人注册的 Google OAuth 客户端及仅限 drive.appdata 的短期令牌。当前不提供登录/令牌续期；两端使用同一应用及快照 ID。",
                "Requires your own registered Google OAuth client and a short-lived drive.appdata-only token. Login and token refresh are not implemented; use the same app and snapshot ID on both devices.",
              )}
            </Typography.Text>
            <Input
              aria-label={t("快照 ID", "Snapshot ID")}
              autoComplete="off"
              disabled={busy}
              maxLength={36}
              onChange={(event) => setSnapshotId(event.target.value)}
              placeholder="UUID"
              value={snapshotId}
            />
            <Button
              disabled={busy}
              onClick={() => setSnapshotId(crypto.randomUUID())}
            >
              {t("生成新快照 ID", "Generate snapshot ID")}
            </Button>
            <Input.Password
              aria-label={t(
                "Google Drive 受限短期令牌",
                "Google Drive scoped access token",
              )}
              autoComplete="new-password"
              disabled={busy}
              maxLength={2048}
              onChange={(event) => setAccessToken(event.target.value)}
              placeholder={t(
                "drive.appdata 短期令牌",
                "drive.appdata access token",
              )}
              value={accessToken}
            />
          </div>
        )}
        <Input.Password
          aria-label={t("独立加密口令", "Separate encryption passphrase")}
          autoComplete="new-password"
          disabled={busy}
          maxLength={128}
          onChange={(event) => setPassphrase(event.target.value)}
          placeholder={t(
            "独立加密口令（至少 12 字节）",
            "Separate passphrase (minimum 12 UTF-8 bytes)",
          )}
          value={passphrase}
        />
        <Input.Password
          aria-label={t("确认保存口令", "Confirm passphrase for upload")}
          autoComplete="new-password"
          disabled={busy}
          maxLength={128}
          onChange={(event) => setRepeatPassphrase(event.target.value)}
          placeholder={t(
            "再次输入加密口令（仅上传时需要）",
            "Repeat encryption passphrase (upload only)",
          )}
          value={repeatPassphrase}
        />
        <div className="flex flex-col gap-2 rounded-2 border border-ant-border p-2">
          <Typography.Text strong>
            {t("选择待同步文本", "Review text to sync")}
          </Typography.Text>
          <Button
            disabled={busy}
            onClick={() =>
              run(async () => setGroups(await listClipboardGroups()))
            }
          >
            {t("加载分组", "Load groups")}
          </Button>
          <Select
            allowClear
            aria-label={t("同步分组", "Sync group")}
            disabled={busy}
            onChange={(value) => {
              setGroup(value);
              setCandidates([]);
              setChecked([]);
            }}
            options={groups
              .filter((g) => !g.isHidden)
              .map((g) => ({ label: g.name, value: g.id }))}
            placeholder={t("选择分组", "Choose group")}
            value={group}
          />
          <Button
            disabled={busy || !group}
            onClick={() =>
              run(async () => {
                if (!group) return;
                setCandidates(
                  (await mcpPreviewItems(group)).filter(
                    ({ item }) => item.kind === "text",
                  ),
                );
                setChecked([]);
              })
            }
          >
            {t("预览当前安全文本", "Review eligible text")}
          </Button>
          <div className="flex max-h-40 flex-col gap-2 overflow-auto">
            {candidates.map(({ item }) => (
              <Checkbox
                checked={checked.includes(item.id)}
                disabled={
                  busy || (!checked.includes(item.id) && checked.length >= 8)
                }
                key={item.id}
                onChange={(event) =>
                  setChecked((current) =>
                    event.target.checked
                      ? [...current, item.id]
                      : current.filter((id) => id !== item.id),
                  )
                }
              >
                <span className="whitespace-pre-wrap break-all">
                  {item.text}
                </span>
              </Checkbox>
            ))}
          </div>
          <Typography.Text type="secondary">{chosen.length}/8</Typography.Text>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button
            disabled={
              busy ||
              !ready ||
              chosen.length === 0 ||
              passphrase !== repeatPassphrase
            }
            onClick={upload}
            type="primary"
          >
            {t("加密后保存", "Encrypt and save")}
          </Button>
          <Button disabled={busy || !ready} onClick={restore}>
            {t("读取并确认导入", "Read and review import")}
          </Button>
        </div>
        {status && <Typography.Text role="status">{status}</Typography.Text>}
        <Typography.Text type="secondary">
          {t(
            "百度网盘尚无直连授权，可通过官方客户端传输加密文件。S3/Google Drive 直连需本人提供限定授权。",
            "Baidu Netdisk direct authorization is not available yet. Transfer encrypted files through your official cloud drive client instead. Direct S3/Drive adapters need user-provided scoped authorization.",
          )}
        </Typography.Text>
      </div>
    </Modal>
  );
};

export default CloudSyncModal;
