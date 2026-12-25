import {
  mockConvertFileSrc,
  mockIPC,
  mockWindows,
} from "@tauri-apps/api/mocks";
import { ConfigProvider, theme } from "antd";
import { useState } from "react";
import { createRoot } from "react-dom/client";
import "../../src/i18n";
import i18n from "../../src/i18n";
import { industrialToken } from "../../src/styles/industrialTheme";
import "virtual:uno.css";
import "../../src/styles/global.scss";

import type { ImageTextPayload } from "../../src/commands";

const defaultSpans = [
  {
    graphemeCount: 3,
    height: 32,
    separator: "",
    text: "ABC",
    width: 150,
    x: 40,
    y: 30,
  },
  {
    graphemeCount: 3,
    height: 32,
    separator: "\n",
    text: "\u4e2d\u6587\u7532",
    width: 150,
    x: 40,
    y: 100,
  },
];
const hostGeometry = (window as Window & {
  hostImageSelectionGeometry?: Pick<ImageTextPayload, "width" | "height" | "precision" | "spans">;
}).hostImageSelectionGeometry;
const spans = hostGeometry?.spans ?? defaultSpans;
const fixture = {
  closed: 0,
  copy: "",
  expired: false,
  sessions: 0,
  unexpected: [] as string[],
};
Object.assign(window, { imageSelectionFixture: fixture });
// The OS plugin is populated by the native host before app module evaluation.
Object.assign(window, {
  __TAURI_OS_PLUGIN_INTERNALS__: { platform: "windows" },
});
mockWindows("clipboard");
mockConvertFileSrc("windows");
mockIPC(
  (command, args) => {
    if (command === "get_settings") return {};
    if (command === "recognize_image_selection") {
      fixture.sessions++;
      fixture.expired = false;
      return {
        contentHash: "synthetic-hash",
        height: hostGeometry?.height ?? 240,
        id: "sample",
        imagePath: "synthetic.png",
        precision: hostGeometry?.precision ?? "line",
        sessionId: `fixture-${fixture.sessions}`,
        spans,
        width: hostGeometry?.width ?? 600,
      };
    }
    if (command === "close_image_selection") {
      fixture.closed++;
      return;
    }
    if (command === "select_image_text") {
      if (fixture.expired) throw new Error("fixture source expired");
      const params = args as {
        sessionId: string;
        start: { span: number; boundary: number };
        end: { span: number; boundary: number };
        copy: boolean;
      };
      if (params.sessionId !== `fixture-${fixture.sessions}`)
        throw new Error("stale fixture session");
      let { start, end } = params;
      if (
        start.span > end.span ||
        (start.span === end.span && start.boundary > end.boundary)
      )
        [start, end] = [end, start];
      let text = "";
      const rects = [];
      for (let i = start.span; i <= end.span; i++) {
        const span = spans[i];
        const a = i === start.span ? start.boundary : 0;
        const b = i === end.span ? end.boundary : span.graphemeCount;
        if (i !== start.span) text += span.separator;
        text += Array.from(new Intl.Segmenter(undefined, {granularity:"grapheme"}).segment(span.text), part => part.segment).slice(a, b).join("");
        if (b > a)
          rects.push({
            height: span.height,
            width: (span.width * (b - a)) / span.graphemeCount,
            x: span.x + (span.width * a) / span.graphemeCount,
            y: span.y,
          });
      }
      if (params.copy) fixture.copy = text;
      return { rects, text };
    }
    fixture.unexpected.push(command);
    return {};
  },
  { shouldMockEvents: true },
);
await i18n.changeLanguage("en-US");
const { default: ImageTextDialog } = await import(
  "../../src/pages/Clipboard/components/cards/ImageTextDialog"
);
const dark = new URLSearchParams(location.search).get("theme") === "dark";
if (dark) document.documentElement.classList.add("dark");
function Fixture() {
  const [open, setOpen] = useState(false);
  return (
    <ConfigProvider
      theme={{
        algorithm: dark ? theme.darkAlgorithm : theme.defaultAlgorithm,
        cssVar: true,
        token: industrialToken(dark ? "dark" : "light"),
      }}
    >
      <button onClick={() => setOpen(true)} type="button">
        Open fixture
      </button>
      {open ? (
        <ImageTextDialog
          close={() => setOpen(false)}
          contentHash="synthetic-hash"
          id="sample"
          provider={hostGeometry ? "paddleV6" : "native"}
        />
      ) : null}
    </ConfigProvider>
  );
}
const root = document.getElementById("root");
if (!root) throw new Error("Fixture root missing");
createRoot(root).render(<Fixture />);
