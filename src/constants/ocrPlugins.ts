import type { LocalOcrProvider, OcrPluginId, OcrPluginState } from "@/types/settings";
import { isWin } from "@/utils/is";

type OcrPluginSettings = { readonly ocrPlugins?: Readonly<Record<OcrPluginId, OcrPluginState>> };
export const LOCAL_ADAPTERS: readonly LocalOcrProvider[] = [
  "native",
  "paddleX",
  "umiOcr",
];
export function localOcrEnabled(capture: OcrPluginSettings, provider: LocalOcrProvider) {
  return (provider !== "native" || isWin) &&
    (capture.ocrPlugins?.[provider] ?? "enabled") === "enabled";
}
export function localOcrProviders(capture: OcrPluginSettings) {
  return LOCAL_ADAPTERS.filter((provider) => localOcrEnabled(capture, provider));
}
export function pluginState(capture: OcrPluginSettings, plugin: OcrPluginId) {
  return capture.ocrPlugins?.[plugin] ??
    (LOCAL_ADAPTERS.includes(plugin as LocalOcrProvider) ? "enabled" : "removed");
}
