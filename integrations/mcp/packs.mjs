/** Data-only pack contract for MCP drafts. No installation or privileged I/O. */
export const PACK_FORMAT = "paste3000.pack.v1";
const MAX_PACK_BYTES = 64 * 1024;
const MAX_SAMPLE_BYTES = 16 * 1024;
const PERMISSIONS = Object.freeze({
  theme: "theme:preview",
  "category-rules": "rules:preview",
  "text-transform": "text:transform",
  workflow: "workflow:preview",
});
const COLORS = new Set(["background", "surface", "text", "accent", "border"]);
const OPERATIONS = new Set(["trim", "normalize-newlines", "uppercase", "lowercase", "collapse-spaces"]);
const ID = /^[a-z][a-z0-9-]*(?:\.[a-z0-9-]+)*$/;
const VERSION = /^(0|[1-9]\d{0,5})\.(0|[1-9]\d{0,5})\.(0|[1-9]\d{0,5})$/;
const HEX_COLOR = /^#(?:[a-f\d]{3}|[a-f\d]{4}|[a-f\d]{6}|[a-f\d]{8})$/i;

function invalid(message) {
  throw new TypeError(message);
}

/** Enforce exact plain JSON object fields; never read unknown fields or accessors. */
function record(value, fields, context) {
  if (value === null || typeof value !== "object" || Array.isArray(value)) invalid(context + " must be an object");
  const prototype = Object.getPrototypeOf(value);
  if (prototype !== Object.prototype && prototype !== null) invalid(context + " invalid object");
  const keys = Reflect.ownKeys(value);
  if (keys.length !== fields.length || keys.some((key) => {
    return typeof key !== "string" || !fields.includes(key);
  })) invalid(context + " unexpected or missing field");
  for (const key of keys) {
    const descriptor = Object.getOwnPropertyDescriptor(value, key);
    if (!descriptor.enumerable || !Object.hasOwn(descriptor, "value")) invalid(context + " invalid field");
  }
  return value;
}

function list(value, max, context) {
  if (!Array.isArray(value) || !value.length || value.length > max) invalid(context + " invalid list size");
  if (Reflect.ownKeys(value).length !== value.length + 1) invalid(context + " invalid list fields");
  const result = [];
  for (let index = 0; index < value.length; index++) {
    const descriptor = Object.getOwnPropertyDescriptor(value, String(index));
    if (!descriptor?.enumerable || !Object.hasOwn(descriptor, "value")) invalid(context + " invalid list item");
    result.push(descriptor.value);
  }
  return result;
}

function text(value, max, context, allowEmpty = false) {
  if (typeof value !== "string") invalid(context + " invalid text");
  if (Buffer.byteLength(value, "utf8") > max) invalid(context + " exceeds size limit");
  if ((!allowEmpty && !value.trim()) || value.includes("\0")) invalid(context + " invalid text");
  return value;
}

function version(value) {
  if (typeof value !== "string" || value.trim() !== value || !VERSION.test(value)) invalid("Invalid stable SemVer version");
  return value;
}

function compareVersions(left, right) {
  const a = version(left).split(".").map(Number);
  const b = version(right).split(".").map(Number);
  return a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
}

function operations(value) {
  return list(value, 16, "operations").map((operation) => {
    if (!OPERATIONS.has(operation)) invalid("Unsupported text operation");
    return operation;
  });
}

function themePayload(value) {
  const { mode, tokens } = record(value, ["mode", "tokens"], "theme");
  if (!["light", "dark", "both"].includes(mode)) invalid("Invalid theme mode");
  if (tokens === null || typeof tokens !== "object" || Array.isArray(tokens)) invalid("Invalid theme tokens");
  const keys = Reflect.ownKeys(tokens);
  if (!keys.length || keys.some((key) => { return !COLORS.has(key); })) invalid("Unknown theme token");
  record(tokens, keys, "theme tokens");
  const safe = {};
  for (const key of keys) {
    if (typeof tokens[key] !== "string" || tokens[key].trim() !== tokens[key] || !HEX_COLOR.test(tokens[key])) invalid("Invalid theme color");
    safe[key] = tokens[key];
  }
  return { mode, tokens: safe };
}

function rulePayload(value) {
  const { rules } = record(value, ["rules"], "rule payload");
  return { rules: list(rules, 32, "rules").map((raw) => {
    const { name, match, pattern, group } = record(raw, ["name", "match", "pattern", "group"], "rule");
    if (!["literal", "regex"].includes(match)) invalid("Invalid rule match");
    return { name: text(name, 128, "rule name"), match, pattern: text(pattern, 512, "rule pattern"),
      group: text(group, 128, "group label") };
  }) };
}

function workflowPayload(value) {
  const { steps } = record(value, ["steps"], "workflow");
  return { steps: list(steps, 16, "workflow steps").map((raw) => {
    const descriptor = raw && Object.getOwnPropertyDescriptor(raw, "kind");
    if (!descriptor || !Object.hasOwn(descriptor, "value")) invalid("Missing workflow step kind");
    if (descriptor.value === "text-transform") {
      return { kind: "text-transform", operations: operations(record(raw, ["kind", "operations"], "step").operations) };
    }
    if (descriptor.value === "prompt-template") {
      return { kind: "prompt-template", template: text(record(raw, ["kind", "template"], "step").template, 4096, "prompt template") };
    }
    return invalid("Unsupported workflow step kind");
  }) };
}

/** Validate JSON-derived pack drafts without granting permissions or executing payloads. */
export function validatePack(input, { appVersion } = {}) {
  let value = input;
  if (typeof value === "string") {
    text(value, MAX_PACK_BYTES, "pack");
    value = JSON.parse(value);
  }
  const { format, id, name, version: release, compatibility, kind, permissions, payload } = record(value,
    ["format", "id", "name", "version", "compatibility", "kind", "permissions", "payload"], "pack");
  if (format !== PACK_FORMAT) invalid("Unsupported pack format");
  if (!ID.test(text(id, 80, "pack id")) || id.trim() !== id) invalid("Invalid pack id");
  text(name, 128, "pack name");
  version(release);
  const { min, maxExclusive } = record(compatibility, ["min", "maxExclusive"], "compatibility");
  if (compareVersions(min, maxExclusive) >= 0) invalid("Invalid app compatibility range");
  if (appVersion !== undefined && (compareVersions(appVersion, min) < 0 || compareVersions(appVersion, maxExclusive) >= 0)) {
    invalid("Incompatible app version");
  }
  if (typeof kind !== "string" || !Object.hasOwn(PERMISSIONS, kind)) invalid("Unsupported pack kind");
  const declared = list(permissions, 1, "permissions");
  if (declared[0] !== PERMISSIONS[kind]) invalid("Pack permission does not match kind");
  let clean;
  switch (kind) {
    case "theme": clean = themePayload(payload); break;
    case "category-rules": clean = rulePayload(payload); break;
    case "text-transform": clean = { operations: operations(record(payload, ["operations"], "transform payload").operations) }; break;
    case "workflow": clean = workflowPayload(payload); break;
  }
  const result = { format, id, name, version: release, compatibility: { min, maxExclusive }, kind, permissions: declared, payload: clean };
  if (Buffer.byteLength(JSON.stringify(result), "utf8") > MAX_PACK_BYTES) invalid("Pack exceeds size limit");
  return result;
}

function transform(value, steps) {
  let output = value;
  for (const op of steps) {
    switch (op) {
      case "trim": output = output.trim(); break;
      case "normalize-newlines": output = output.replace(/\r\n?/g, "\n"); break;
      case "uppercase": output = output.toUpperCase(); break;
      case "lowercase": output = output.toLowerCase(); break;
      case "collapse-spaces": output = output.replace(/[ \t]+/g, " "); break;
    }
    text(output, MAX_SAMPLE_BYTES, "output", true);
  }
  return output;
}

/** Preview only the caller's bounded synthetic fixture. No clipboard or network access. */
export function dryRunPack(input, fixture = {}, options = {}) {
  const pack = validatePack(input, options);
  const base = { id: pack.id, version: pack.version, kind: pack.kind, reviewRequired: true, applied: false };
  if (pack.kind === "theme") {
    record(fixture, [], "theme fixture");
    return { ...base, preview: pack.payload };
  }
  const sample = text(record(fixture, ["text"], "synthetic fixture").text, MAX_SAMPLE_BYTES, "sample", true);
  if (pack.kind === "category-rules") {
    const matches = [], requiresNativeValidation = [];
    for (const [index, rule] of pack.payload.rules.entries()) {
      if (rule.match === "regex") requiresNativeValidation.push(index);
      else if (sample.includes(rule.pattern)) matches.push({ index, group: rule.group });
    }
    return { ...base, matches, requiresNativeValidation };
  }
  if (pack.kind === "text-transform") return { ...base, output: transform(sample, pack.payload.operations) };
  let output = sample;
  let promptStepsSkipped = 0;
  for (const step of pack.payload.steps) {
    if (step.kind === "text-transform") output = transform(output, step.operations);
    else promptStepsSkipped++;
  }
  return { ...base, output, promptStepsSkipped };
}

/** Prepare a review and rollback snapshot, never mutate a registry or apply anything. */
export function reviewPack(input, { installedPack, appVersion } = {}) {
  const candidate = validatePack(input, { appVersion });
  const prior = installedPack === undefined ? null : validatePack(installedPack);
  if (prior && prior.id !== candidate.id) invalid("Installed pack id mismatch");
  if (prior && prior.kind !== candidate.kind) invalid("Installed pack kind mismatch");
  if (prior && compareVersions(candidate.version, prior.version) <= 0) invalid("Update version must be greater than installed version");
  return { action: prior ? "update" : "install", candidate, rollbackPack: prior, reviewRequired: true, applied: false };
}