// Renderer-side model of the M0-04 `DbValue` wire type.
//
// Mirrors the connector `DbValue` type exactly: the Rust enum is
// `#[serde(tag = "kind", content = "value", rename_all = "snake_case")]`, so on
// the wire it is an adjacent-tagged object `{"kind": "<variant>", "value": ...}`
// (the discriminant key is `kind`, NOT `type`). Unit variants (`null`, float
// `nan`/infinities) carry no `value` field. These TS types are purely for
// presentation; the renderer treats every field as untrusted text.

import type { JsonValue } from "./jsonvalue";

export type FloatRepr =
  | { kind: "finite"; value: string }
  | { kind: "nan" }
  | { kind: "positive_infinity" }
  | { kind: "negative_infinity" };

export interface StreamRef {
  handle: string;
  mime: string | null;
}

export type BinaryContent =
  | { kind: "inline_base64"; value: string }
  | { kind: "streamed"; value: StreamRef };

export interface BinaryValue {
  byte_length: number;
  content: BinaryContent;
}

export interface DateValue {
  year: number;
  month: number;
  day: number;
}

export interface TimeValue {
  hour: number;
  minute: number;
  second: number;
  nano: number;
}

export interface NaiveTimestamp {
  date: DateValue;
  time: TimeValue;
}

export interface OffsetTimestamp {
  date: DateValue;
  time: TimeValue;
  offset_minutes: number;
}

export interface BsonValue {
  canonical_extended_json: string;
  native_type: string | null;
}

export interface TypeIdentity {
  engine: string;
  native_type: string;
}

export type DbValue =
  | { kind: "null" }
  | { kind: "boolean"; value: boolean }
  | { kind: "integer"; value: { digits: string; bits: number; signed: boolean } }
  | { kind: "decimal"; value: { digits: string; precision: number; scale: number } }
  | { kind: "float"; value: FloatRepr }
  | { kind: "text"; value: string }
  | { kind: "binary"; value: BinaryValue }
  | { kind: "date"; value: DateValue }
  | { kind: "time"; value: TimeValue }
  | { kind: "timestamp"; value: NaiveTimestamp }
  | { kind: "timestamp_tz"; value: OffsetTimestamp }
  | { kind: "json"; value: JsonValue }
  | { kind: "bson"; value: BsonValue }
  | { kind: "opaque"; value: { display: string; type_identity: TypeIdentity } };

function pad2(n: number): string {
  return n.toString().padStart(2, "0");
}

function pad4(n: number): string {
  return n.toString().padStart(4, "0");
}

function renderDatePart(d: DateValue): string {
  return `${pad4(d.year)}-${pad2(d.month)}-${pad2(d.day)}`;
}

function renderTimePart(t: TimeValue): string {
  const base = `${pad2(t.hour)}:${pad2(t.minute)}:${pad2(t.second)}`;
  return t.nano > 0 ? `${base}.${t.nano.toString().padStart(9, "0")}` : base;
}

function renderFloatRepr(f: FloatRepr): string {
  switch (f.kind) {
    case "finite":
      return f.value;
    case "nan":
      return "NaN";
    case "positive_infinity":
      return "Infinity";
    case "negative_infinity":
      return "-Infinity";
  }
}

/**
 * Render a single `DbValue` to a short, lossless-for-scalar display string.
 * Numbers and decimals are shown via their canonical decimal text (never
 * re-coerced through a JS number). Binary surfaces its byte length rather than
 * raw bytes.
 */
export function renderDbValue(v: DbValue): string {
  switch (v.kind) {
    case "null":
      return "NULL";
    case "boolean":
      return v.value ? "true" : "false";
    case "integer":
      return v.value.digits;
    case "decimal":
      return v.value.digits;
    case "float":
      return renderFloatRepr(v.value);
    case "text":
      return v.value;
    case "binary":
      return `binary<${v.value.byte_length}B>`;
    case "date":
      return renderDatePart(v.value);
    case "time":
      return renderTimePart(v.value);
    case "timestamp":
      return `${renderDatePart(v.value.date)}T${renderTimePart(v.value.time)}`;
    case "timestamp_tz": {
      const o = v.value;
      const sign = o.offset_minutes < 0 ? "-" : "+";
      const abs = Math.abs(o.offset_minutes);
      return `${renderDatePart(o.date)}T${renderTimePart(o.time)}${sign}${pad2(Math.floor(abs / 60))}:${pad2(abs % 60)}`;
    }
    case "json":
      return renderJson(v.value);
    case "bson":
      return v.value.canonical_extended_json;
    case "opaque":
      return v.value.display;
  }
}

/**
 * Render a `JsonValue` preserving integer/float as their canonical decimal text
 * (no `f64` coercion, no re-quoting of numbers). Produces compact JSON-like
 * text suitable for a cell preview.
 */
export function renderJson(v: JsonValue): string {
  switch (v.kind) {
    case "null":
      return "null";
    case "bool":
      return v.value ? "true" : "false";
    case "int":
      return v.value;
    case "float":
      return v.value;
    case "string":
      return JSON.stringify(v.value);
    case "array":
      return `[${v.value.map(renderJson).join(",")}]`;
    case "object": {
      const entries = Object.entries(v.value).map(
        ([k, val]) => `${JSON.stringify(k)}:${renderJson(val as JsonValue)}`,
      );
      return `{${entries.join(",")}}`;
    }
  }
}
