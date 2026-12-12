// Renderer-side model of the M0-04 `JsonValue` wire type.
//
// Mirrors the connector `JsonValue` type: the Rust enum is
// `#[serde(tag = "kind", content = "value", rename_all = "snake_case")]`, so the
// wire form is `{"kind": "<variant>", "value": ...}`. Integers and floats stay
// as canonical decimal strings (no `f64` coercion), matching the lossless
// numeric invariant. Object keys arrive sorted (Rust `BTreeMap`).

export type JsonValue =
  | { kind: "null" }
  | { kind: "bool"; value: boolean }
  | { kind: "int"; value: string }
  | { kind: "float"; value: string }
  | { kind: "string"; value: string }
  | { kind: "array"; value: JsonValue[] }
  | { kind: "object"; value: Record<string, JsonValue> };
