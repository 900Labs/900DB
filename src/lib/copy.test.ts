// @vitest-environment happy-dom
//
// Renderer-local clipboard helper proof (SPRINT-022). All browser APIs are
// mocked (happy-dom host): the async clipboard path, the textarea +
// execCommand fallback, and the both-fail honest-false path. The copied
// value is synthetic and the helper must never surface it anywhere but the
// clipboard call itself.

import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { copyText } from "./copy";

const SYNTHETIC_VALUE = "synthetic-cell-value-42";

interface ClipboardLike {
  writeText: (text: string) => Promise<void>;
}

const originalExecCommand = document.execCommand;

function setClipboard(clipboard: ClipboardLike | undefined): void {
  Object.defineProperty(navigator, "clipboard", {
    value: clipboard,
    configurable: true,
  });
}

function setExecCommand(impl: () => boolean): void {
  document.execCommand = impl;
}

describe("copyText", () => {
  beforeEach(() => {
    setClipboard(undefined);
    document.execCommand = originalExecCommand;
  });

  afterEach(() => {
    setClipboard(undefined);
    document.execCommand = originalExecCommand;
    document.body.innerHTML = "";
    vi.restoreAllMocks();
  });

  it("uses navigator.clipboard.writeText and returns true on success", async () => {
    const writeText = vi.fn<(text: string) => Promise<void>>((text) => {
      expect(text).toBe(SYNTHETIC_VALUE);
      return Promise.resolve();
    });
    setClipboard({ writeText });
    await expect(copyText(SYNTHETIC_VALUE)).resolves.toBe(true);
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText).toHaveBeenCalledWith(SYNTHETIC_VALUE);
  });

  it("falls back to textarea + execCommand when the clipboard API rejects", async () => {
    const writeText = vi.fn(() => Promise.reject(new Error("synthetic clipboard refusal")));
    setClipboard({ writeText });
    const exec = vi.fn(() => true);
    setExecCommand(exec);
    await expect(copyText(SYNTHETIC_VALUE)).resolves.toBe(true);
    expect(exec).toHaveBeenCalledTimes(1);
    expect(document.querySelector("textarea")).toBeNull();
  });

  it("falls back to execCommand when the clipboard API is absent", async () => {
    setClipboard(undefined);
    const exec = vi.fn(() => true);
    setExecCommand(exec);
    await expect(copyText(SYNTHETIC_VALUE)).resolves.toBe(true);
    expect(exec).toHaveBeenCalledTimes(1);
  });

  it("returns false when both the clipboard API and execCommand fail", async () => {
    const writeText = vi.fn(() => Promise.reject(new Error("synthetic clipboard refusal")));
    setClipboard({ writeText });
    const exec = vi.fn(() => false);
    setExecCommand(exec);
    await expect(copyText(SYNTHETIC_VALUE)).resolves.toBe(false);
    expect(exec).toHaveBeenCalledTimes(1);
  });

  it("returns false when the clipboard API is absent and execCommand throws", async () => {
    setClipboard(undefined);
    const exec = vi.fn(() => {
      throw new Error("synthetic execCommand failure");
    });
    setExecCommand(exec);
    await expect(copyText(SYNTHETIC_VALUE)).resolves.toBe(false);
    // The off-screen fallback textarea must not survive the failed copy.
    expect(document.querySelector("textarea")).toBeNull();
  });

  it("the fallback copies the exact value and cleans up the temporary textarea", async () => {
    setClipboard(undefined);
    let selectedValue = "";
    setExecCommand(() => {
      const el = document.querySelector<HTMLTextAreaElement>("textarea");
      selectedValue = el?.value ?? "";
      return true;
    });
    await expect(copyText(SYNTHETIC_VALUE)).resolves.toBe(true);
    expect(selectedValue).toBe(SYNTHETIC_VALUE);
    expect(document.querySelector("textarea")).toBeNull();
  });
});
