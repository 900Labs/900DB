import { describe, it, expect } from "vitest";
import {
  COPY_VALUE_MAX_BYTES,
  RAW_BINARY_DENIED,
  TOO_LARGE_DENIED,
  copyDisplayText,
  copyRawText,
  copyTypedText,
} from "./copy-forms";
import { renderDbValue, type DbValue } from "./dbvalue";

// Discriminating synthetic matrix (SPRINT-029): every form is derived from
// the exact wire `DbValue`; a forked or re-formatted form mismatches.

const INTEGER: DbValue = { kind: "integer", value: { digits: "9007199254740993", bits: 64, signed: true } };
const REAL: DbValue = { kind: "float", value: { kind: "finite", value: "3.14159" } };
const TEXT_WITH_NEWLINES: DbValue = { kind: "text", value: "line one\nline two\r\n\ttabbed" };
const NULL: DbValue = { kind: "null" };
const BLOB: DbValue = {
  kind: "binary",
  value: { byte_length: 5, content: { kind: "inline_base64", value: "aGVsbG8=" } },
};

describe("copyDisplayText", () => {
  it("is exactly the rendered presentation form (edit.copy behavior, unchanged)", () => {
    for (const v of [INTEGER, REAL, TEXT_WITH_NEWLINES, NULL, BLOB]) {
      const outcome = copyDisplayText(v);
      expect(outcome.ok).toBe(true);
      if (outcome.ok) expect(outcome.text).toBe(renderDbValue(v));
    }
  });

  it("labels NULL and binary the way the grid does", () => {
    expect(copyDisplayText(NULL)).toEqual({ ok: true, text: "NULL" });
    expect(copyDisplayText(BLOB)).toEqual({ ok: true, text: "binary<5B>" });
  });

  it("never denies (the display form is deliberately uncapped)", () => {
    const huge: DbValue = { kind: "text", value: "x".repeat(COPY_VALUE_MAX_BYTES + 1) };
    expect(copyDisplayText(huge).ok).toBe(true);
  });
});

describe("copyRawText", () => {
  it("integer and real copy their canonical engine text", () => {
    expect(copyRawText(INTEGER)).toEqual({ ok: true, text: "9007199254740993" });
    expect(copyRawText(REAL)).toEqual({ ok: true, text: "3.14159" });
  });

  it("text copies as-is, newlines and tabs preserved", () => {
    expect(copyRawText(TEXT_WITH_NEWLINES)).toEqual({
      ok: true,
      text: "line one\nline two\r\n\ttabbed",
    });
  });

  it("NULL copies as the documented empty string (not the display 'NULL')", () => {
    expect(copyRawText(NULL)).toEqual({ ok: true, text: "" });
  });

  it("binary is DENIED with the honest reason and no content echo", () => {
    const outcome = copyRawText(BLOB);
    expect(outcome.ok).toBe(false);
    if (!outcome.ok) {
      expect(outcome.reason).toBe(RAW_BINARY_DENIED);
      expect(outcome.reason).not.toContain("aGVsbG8=");
    }
  });

  it("oversized text is denied with the bounded honest message", () => {
    const huge: DbValue = { kind: "text", value: "x".repeat(COPY_VALUE_MAX_BYTES + 1) };
    const outcome = copyRawText(huge);
    expect(outcome.ok).toBe(false);
    if (!outcome.ok) expect(outcome.reason).toBe(TOO_LARGE_DENIED);
  });

  it("text at exactly the ceiling still copies (bound is exclusive)", () => {
    const atCeiling: DbValue = { kind: "text", value: "x".repeat(COPY_VALUE_MAX_BYTES) };
    expect(copyRawText(atCeiling).ok).toBe(true);
  });
});

describe("copyTypedText", () => {
  it("emits the lossless tagged wire shape", () => {
    expect(JSON.parse(unpack(copyTypedText(INTEGER)))).toEqual(INTEGER);
    expect(unpack(copyTypedText(NULL))).toBe('{"kind":"null"}');
  });

  it("INCLUDES binary in its typed form", () => {
    const outcome = copyTypedText(BLOB);
    expect(outcome.ok).toBe(true);
    expect(JSON.parse(unpack(outcome))).toEqual(BLOB);
  });

  it("every matrix value round-trips losslessly through JSON.parse", () => {
    for (const v of [INTEGER, REAL, TEXT_WITH_NEWLINES, NULL, BLOB]) {
      expect(JSON.parse(unpack(copyTypedText(v)))).toEqual(v);
    }
  });

  it("denies when the serialized form exceeds the cell text ceiling", () => {
    const huge: DbValue = { kind: "text", value: "x".repeat(COPY_VALUE_MAX_BYTES) };
    const outcome = copyTypedText(huge);
    expect(outcome.ok).toBe(false);
    if (!outcome.ok) expect(outcome.reason).toBe(TOO_LARGE_DENIED);
  });
});

function unpack(outcome: { ok: true; text: string } | { ok: false; reason: string }): string {
  if (!outcome.ok) throw new Error("expected an allowed copy outcome");
  return outcome.text;
}
