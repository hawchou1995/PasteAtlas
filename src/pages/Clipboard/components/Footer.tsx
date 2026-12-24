import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useSnapshot } from "valtio";
import CustomIconButton from "@/components/CustomIconButton";
import KeyHint from "@/components/KeyHint";
import Popover from "@/components/Popover";
import { clipboardStatsState } from "@/stores/clipboardStats";
import ShortcutList from "./ShortcutList";

/**
 * 剪贴板窗口底部条：左侧统计当前过滤下的总条数（由 List 写入共享 store，
 * Rust 列表查询附带返回），右侧展示窗口快捷键提示。
 */
const Footer = () => {
  const { t } = useTranslation("clipboard");
  const { total } = useSnapshot(clipboardStatsState);

  // Popover 打开时强制收起 Tooltip，避免两层浮层叠加遮挡。
  const [popoverOpen, setPopoverOpen] = useState(false);

  const handleShortcutKeyPress = () => {
    setPopoverOpen((prev) => {
      return !prev;
    });
  };

  return (
    <div className="atlas-footer flex items-center justify-between gap-1 px-3 py-1">
      <span className="atlas-status flex items-center gap-1.5">
        <span className="atlas-signal" aria-hidden="true" />
        {t("footer.total", { count: total ?? 0 })}
      </span>

      <Popover
        content={<ShortcutList />}
        onOpenChange={setPopoverOpen}
        open={popoverOpen}
        title={t("footer.shortcuts")}
        tooltip={t("footer.shortcuts")}
        trigger="click"
      >
        <CustomIconButton
          icon={
            <KeyHint
              hintKey="K"
              iconName="i-lucide:keyboard"
              onKeyPress={handleShortcutKeyPress}
            />
          }
          size="small"
          type="text"
        />
      </Popover>
    </div>
  );
};

export default Footer;
