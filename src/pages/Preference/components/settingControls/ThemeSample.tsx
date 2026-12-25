import type { FC } from "react";
import { useTranslation } from "react-i18next";
import type { ValidatedThemeCss } from "@/commands";
import { type ThemeMode, themeSurfaceStyle } from "@/styles/customTheme";

export const ThemeSample: FC<{
  mode: ThemeMode;
  tokens: ValidatedThemeCss | null;
}> = ({ mode, tokens }) => {
  const { t } = useTranslation("preferences");
  const prefix = "schema.settings.appearance.customThemeCss.";
  return (
    <div className="atlas-shell" style={themeSurfaceStyle(mode, tokens, true)}>
      <div className="atlas-masthead flex items-center px-3">
        <span className="atlas-wordmark">{t(`${prefix}sampleHeading`)}</span>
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
  );
};
