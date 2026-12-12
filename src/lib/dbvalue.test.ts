import { describe, it, expect } from "vitest";
import { renderDbValue, type DbValue } from "./dbvalue";

// Discriminating: each variant is constructed in its exact wire form and must
// render to a distinct, variant-correct string. A mis-routed variant (e.g.
// integer rendered through the text path) produces a mismatched output.

describe("renderDbValue", () => {
  it("renders null distinctly", () => {
    const v: DbValue = { kind: "null" };
    expect(renderDbValue(v)).toBe("NULL");
  });

  it("renders integer from its decimal digits", () => {
    const v: DbValue = {
      kind: "integer",
      value: { digits: "9007199254740993", bits: 64, signed: true },
    };
    expect(renderDbValue(v)).toBe("9007199254740993");
  });

  it("renders a finite float from its decimal text (no f64 coercion)", () => {
    const v: DbValue = { kind: "float", value: { kind: "finite", value: "3.14159" } };
    expect(renderDbValue(v)).toBe("3.14159");
  });

  it("renders non-finite float tags", () => {
    const nan: DbValue = { kind: "float", value: { kind: "nan" } };
    const posInf: DbValue = { kind: "float", value: { kind: "positive_infinity" } };
    const negInf: DbValue = { kind: "float", value: { kind: "negative_infinity" } };
    expect(renderDbValue(nan)).toBe("NaN");
    expect(renderDbValue(posInf)).toBe("Infinity");
    expect(renderDbValue(negInf)).toBe("-Infinity");
  });

  it("renders text verbatim", () => {
    const v: DbValue = { kind: "text", value: "hello world" };
    expect(renderDbValue(v)).toBe("hello world");
  });

  it("renders binary by byte length, never raw bytes", () => {
    const v: DbValue = {
      kind: "binary",
      value: {
        byte_length: 5,
        content: { kind: "inline_base64", value: "aGVsbG8=" },
      },
    };
    expect(renderDbValue(v)).toBe("binary<5B>");
  });

  it("renders boolean distinctly from text", () => {
    const t: DbValue = { kind: "boolean", value: true };
    const f: DbValue = { kind: "boolean", value: false };
    expect(renderDbValue(t)).toBe("true");
    expect(renderDbValue(f)).toBe("false");
  });

  it("produces a unique rendering per tested variant", () => {
    const samples: DbValue[] = [
      { kind: "null" },
      { kind: "integer", value: { digits: "42", bits: 8, signed: false } },
      { kind: "float", value: { kind: "finite", value: "3.14" } },
      { kind: "text", value: "hello" },
      { kind: "binary", value: { byte_length: 1, content: { kind: "inline_base64", value: "AA==" } } },
      { kind: "boolean", value: true },
    ];
    const rendered = samples.map(renderDbValue);
    expect(new Set(rendered).size).toBe(rendered.length);
  });
});
