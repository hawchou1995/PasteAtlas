import { Button, Modal, Spin } from "antd";
import type { PointerEvent } from "react";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type {
  ImageTextAnchor,
  ImageTextPayload,
  ImageTextRect,
  ImageTextSelection,
} from "@/commands";
import {
  closeImageSelection,
  recognizeImageSelection,
  selectImageText,
} from "@/commands";
import AssetImage from "@/components/AssetImage";
import type { LocalOcrProvider } from "@/types/settings";

type Range = { start: ImageTextAnchor; end: ImageTextAnchor };
type Mark = {
  style: "highlight" | "underline" | "wave";
  rects: ImageTextRect[];
};

function previewRects(data: ImageTextPayload, range: Range): ImageTextRect[] {
  let { start, end } = range;
  if (
    start.span > end.span ||
    (start.span === end.span && start.boundary > end.boundary)
  )
    [start, end] = [end, start];
  return data.spans.slice(start.span, end.span + 1).flatMap((span, index) => {
    const i = start.span + index;
    const a = i === start.span ? start.boundary : 0;
    const b = i === end.span ? end.boundary : span.graphemeCount;
    if (a >= b || span.graphemeCount <= 0) return [];
    return [
      {
        height: span.height,
        width: (span.width * (b - a)) / span.graphemeCount,
        x: span.x + (span.width * a) / span.graphemeCount,
        y: span.y,
      },
    ];
  });
}

function anchorAt(
  event: PointerEvent<SVGSVGElement>,
  data: ImageTextPayload,
  requireHit: boolean,
): ImageTextAnchor | null {
  const rect = event.currentTarget.getBoundingClientRect();
  if (!rect.width || !rect.height) return null;
  const x = ((event.clientX - rect.left) * data.width) / rect.width;
  const y = ((event.clientY - rect.top) * data.height) / rect.height;
  let best = -1;
  let distance = Number.POSITIVE_INFINITY;
  for (const [i, span] of data.spans.entries()) {
    const dx = Math.max(span.x - x, x - span.x - span.width, 0);
    const dy = Math.max(span.y - y, y - span.y - span.height, 0);
    const d = dx * dx + dy * dy;
    if (d < distance) {
      distance = d;
      best = i;
    }
  }
  const span = data.spans[best];
  if (!span || (requireHit && distance !== 0)) return null;
  const fraction = Math.max(0, Math.min(1, (x - span.x) / span.width));
  return { boundary: Math.round(fraction * span.graphemeCount), span: best };
}

function MarkShape({
  mark,
  rect,
}: {
  mark: Mark["style"];
  rect: ImageTextRect;
}) {
  const { x, y, width, height } = rect;
  if (mark === "highlight")
    return (
      <rect
        fill="#E8C746"
        height={height}
        opacity={0.42}
        width={width}
        x={x}
        y={y}
      />
    );
  const base = y + height - 1;
  if (mark === "underline")
    return (
      <line
        stroke="#D4A600"
        strokeWidth={2}
        vectorEffect="non-scaling-stroke"
        x1={x}
        x2={x + width}
        y1={base}
        y2={base}
      />
    );
  const count = Math.min(128, Math.max(1, Math.ceil(width / 5)));
  const points = Array.from(
    { length: count + 1 },
    (_, i) => `${x + (width * i) / count},${base + (i % 2 ? -2 : 1)}`,
  ).join(" ");
  return (
    <polyline
      fill="none"
      points={points}
      stroke="#D4A600"
      strokeWidth={1.5}
      vectorEffect="non-scaling-stroke"
    />
  );
}

export default function ImageTextDialog({
  id,
  contentHash,
  provider,
  close,
}: {
  id: string;
  contentHash: string;
  provider: LocalOcrProvider;
  close: () => void;
}) {
  const { t } = useTranslation("clipboard");
  const [data, setData] = useState<ImageTextPayload>();
  const [ready, setReady] = useState(false);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);
  const [zoom, setZoom] = useState(1);
  const [range, setRange] = useState<Range>();
  const [selection, setSelection] = useState<ImageTextSelection>();
  const [marks, setMarks] = useState<Mark[]>([]);
  const [copied, setCopied] = useState(false);
  const drag = useRef<ImageTextAnchor | undefined>(undefined);
  const live = useRef(0);
  const closeRef = useRef(close);
  closeRef.current = close;
  // biome-ignore lint/correctness/useExhaustiveDependencies: retry is an explicit reload generation.
  useEffect(() => {
    let active = true;
    let session: string | undefined;
    setData(undefined);
    setReady(false);
    setFailed(false);
    setRange(undefined);
    setSelection(undefined);
    setMarks([]);
    setCopied(false);
    void recognizeImageSelection(id, contentHash, provider)
      .then((result) => {
        session = result.sessionId;
        if (!active || result.id !== id || result.contentHash !== contentHash) {
          void closeImageSelection(session).catch(() => undefined);
          if (active) setFailed(true);
          return;
        }
        setData(result);
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    const onBlur = () => closeRef.current();
    window.addEventListener("blur", onBlur);
    return () => {
      active = false;
      live.current++;
      window.removeEventListener("blur", onBlur);
      if (session) void closeImageSelection(session).catch(() => undefined);
    };
  }, [id, contentHash, provider, retry]);

  const choose = async (next: Range, copy = false) => {
    if (!data || !ready) return;
    const token = ++live.current;
    setRange(next);
    setSelection(undefined);
    setCopied(false);
    try {
      const result = await selectImageText(
        data.sessionId,
        next.start,
        next.end,
        copy,
      );
      if (token !== live.current) return;
      setSelection(result);
      setCopied(copy);
    } catch {
      if (token === live.current) {
        setFailed(true);
        setData(undefined);
        setReady(false);
        setMarks([]);
        setRange(undefined);
        void closeImageSelection(data.sessionId).catch(() => undefined);
      }
    }
  };
  const annotate = (style: Mark["style"]) => {
    if (!selection?.rects.length) return;
    setMarks((current) =>
      current.reduce((n, m) => n + m.rects.length, 0) +
        selection.rects.length <=
      4000
        ? [...current, { rects: selection.rects, style }]
        : current,
    );
  };
  const rects =
    data && range ? (selection?.rects ?? previewRects(data, range)) : [];
  return (
    <Modal
      footer={null}
      onCancel={close}
      open
      style={{ maxWidth: 900, top: 16 }}
      title={t("ocr.imageSelection")}
      width="calc(100vw - 16px)"
    >
      {/* biome-ignore lint/a11y/noStaticElementInteractions: portal events must not select the parent clipboard card. */}
      <div
        className="flex flex-col gap-2"
        onClick={(e) => e.stopPropagation()}
        onDoubleClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (
            (e.ctrlKey || e.metaKey) &&
            e.key.toLowerCase() === "c" &&
            range &&
            selection?.text.trim()
          ) {
            e.preventDefault();
            void choose(range, true);
          } else if (e.key === "Escape") {
            e.preventDefault();
            close();
          }
        }}
        onMouseDown={(e) => e.stopPropagation()}
        role="presentation"
      >
        {failed ? (
          <div className="text-ant-secondary text-xs">
            <p>{t("ocr.imageSelectionFailed")}</p>
            <Button onClick={() => setRetry((n) => n + 1)}>
              {t("ocr.regenerate")}
            </Button>
          </div>
        ) : !data ? (
          <div className="flex items-center gap-2 py-4">
            <Spin size="small" />
            {t("ocr.running")}
          </div>
        ) : (
          <>
            <p className="text-ant-secondary text-xs">
              {t("ocr.imageSelectionHint", {
                precision: t(`ocr.geometry.${data.precision}`),
              })}
            </p>
            <div className="flex flex-wrap items-center gap-1">
              <Button
                disabled={zoom <= 1}
                onClick={() => setZoom((z) => Math.max(1, z - 0.5))}
                size="small"
              >
                {t("ocr.zoomOut")}
              </Button>
              <span className="text-xs tabular-nums">
                {Math.round(zoom * 100)}%
              </span>
              <Button
                disabled={zoom >= 4}
                onClick={() => setZoom((z) => Math.min(4, z + 0.5))}
                size="small"
              >
                {t("ocr.zoomIn")}
              </Button>
              <Button
                disabled={!ready}
                onClick={() => {
                  const i = data.spans.length - 1;
                  if (i >= 0)
                    void choose({
                      end: { boundary: data.spans[i].graphemeCount, span: i },
                      start: { boundary: 0, span: 0 },
                    });
                }}
                size="small"
              >
                {t("ocr.selectAll")}
              </Button>
            </div>
            <div
              className="overflow-auto border border-ant-border"
              style={{ maxHeight: "min(42vh, 420px)" }}
            >
              <div
                className="relative"
                style={{
                  aspectRatio: `${data.width}/${data.height}`,
                  width: `${zoom * 100}%`,
                }}
              >
                <AssetImage
                  alt={t("ocr.imageSelection")}
                  className="absolute inset-0 h-full w-full"
                  draggable={false}
                  onError={() => {
                    setFailed(true);
                    setReady(false);
                  }}
                  onLoad={(event) => {
                    const image = event.currentTarget;
                    if (
                      image.naturalWidth === data.width &&
                      image.naturalHeight === data.height
                    )
                      setReady(true);
                    else {
                      setFailed(true);
                      setReady(false);
                    }
                  }}
                  src={data.imagePath}
                />
                <svg
                  aria-label={t("ocr.imageSelection")}
                  className="absolute inset-0 h-full w-full cursor-text touch-none select-none"
                  onPointerCancel={() => {
                    drag.current = undefined;
                    setRange(undefined);
                    setSelection(undefined);
                  }}
                  onPointerDown={(event) => {
                    if (!ready || event.button !== 0) return;
                    const a = anchorAt(event, data, true);
                    if (!a) return;
                    event.preventDefault();
                    event.currentTarget.setPointerCapture(event.pointerId);
                    drag.current = a;
                    live.current++;
                    setRange({ end: a, start: a });
                    setSelection(undefined);
                    setCopied(false);
                  }}
                  onPointerMove={(event) => {
                    const a = drag.current;
                    if (!a) return;
                    const b = anchorAt(event, data, false);
                    if (b) setRange({ end: b, start: a });
                  }}
                  onPointerUp={(event) => {
                    const a = drag.current;
                    drag.current = undefined;
                    if (!a) return;
                    const b = anchorAt(event, data, false);
                    if (b) void choose({ end: b, start: a });
                  }}
                  role="img"
                  viewBox={`0 0 ${data.width} ${data.height}`}
                >
                  <title>{t("ocr.imageSelection")}</title>
                  {marks.flatMap((mark, i) =>
                    mark.rects.map((rect, j) => (
                      <MarkShape
                        // biome-ignore lint/suspicious/noArrayIndexKey: immutable, append-only mark groups and stateless SVG shapes.
                        key={`${i}:${j}`}
                        mark={mark.style}
                        rect={rect}
                      />
                    )),
                  )}
                  {rects.map((rect, i) => (
                    <rect
                      fill="#3181C6"
                      height={rect.height}
                      // biome-ignore lint/suspicious/noArrayIndexKey: ephemeral stateless selection rectangles are replaced as one group.
                      key={`${i}:${rect.x}:${rect.y}`}
                      opacity={0.42}
                      width={rect.width}
                      x={rect.x}
                      y={rect.y}
                    />
                  ))}
                </svg>
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-1">
              <Button
                disabled={!selection?.text.trim() || !range}
                onClick={() => {
                  if (range) void choose(range, true);
                }}
                size="small"
                type="primary"
              >
                {t("quickActions.copy")}
              </Button>
              <Button
                disabled={!selection?.rects.length}
                onClick={() => annotate("highlight")}
                size="small"
              >
                {t("ocr.highlight")}
              </Button>
              <Button
                disabled={!selection?.rects.length}
                onClick={() => annotate("underline")}
                size="small"
              >
                {t("ocr.underline")}
              </Button>
              <Button
                disabled={!selection?.rects.length}
                onClick={() => annotate("wave")}
                size="small"
              >
                {t("ocr.wave")}
              </Button>
              <Button
                disabled={!marks.length}
                onClick={() => setMarks((m) => m.slice(0, -1))}
                size="small"
              >
                {t("ocr.undoMark")}
              </Button>
              <Button
                disabled={!marks.length}
                onClick={() => setMarks([])}
                size="small"
              >
                {t("ocr.clearMarks")}
              </Button>
            </div>
            <p className="text-ant-secondary text-xs" role="status">
              {copied
                ? t("quickActions.copySuccess")
                : selection?.text
                  ? t("ocr.selectedCount", {
                      count: Array.from(selection.text).length,
                    })
                  : t("ocr.dragSelect")}
            </p>
          </>
        )}
      </div>
    </Modal>
  );
}
