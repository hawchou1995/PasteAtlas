import { useEffect, useState } from "react";
import { useSnapshot } from "valtio";
import { type ValidatedThemeCss, validateThemeCss } from "@/commands";
import { settingsState } from "@/stores/settings";
import { type ThemeMode, themeSurfaceStyle } from "@/styles/customTheme";

const readMode = (): ThemeMode => {
  return document.documentElement.classList.contains("dark") ? "dark" : "light";
};

/** Apply validated declarations to the clipboard surface, never the document. */
export const useCustomThemeStyle = () => {
  const css = useSnapshot(settingsState).appearance.customThemeCss ?? "";
  const [mode, setMode] = useState<ThemeMode>(readMode);
  const [validated, setValidated] = useState<{
    source: string;
    tokens: ValidatedThemeCss;
  } | null>(null);

  useEffect(() => {
    if (!css) return;
    const observer = new MutationObserver(() => {
      setMode(readMode());
    });
    observer.observe(document.documentElement, {
      attributeFilter: ["class"],
      attributes: true,
    });
    setMode(readMode());
    return () => {
      observer.disconnect();
    };
  }, [css]);

  useEffect(() => {
    if (!css) return;
    let stale = false;
    const validate = async () => {
      try {
        const tokens = await validateThemeCss(css);
        if (!stale) setValidated({ source: css, tokens });
      } catch {
        // Invalid or obsolete settings must never reach the rendered surface.
        if (!stale) setValidated(null);
      }
    };
    void validate();
    return () => {
      stale = true;
    };
  }, [css]);

  return themeSurfaceStyle(
    mode,
    validated?.source === css ? validated.tokens : null,
  );
};
