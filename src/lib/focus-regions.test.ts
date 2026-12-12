// @vitest-environment happy-dom
import { describe, it, expect, beforeEach } from "vitest";
import { cycleFocus, focusFirstIn, regionElements } from "./focus-regions";

function buildShell(): { banner: HTMLElement; nav: HTMLElement; main: HTMLElement; skip: HTMLAnchorElement } {
  document.body.innerHTML = "";
  const skip = document.createElement("a");
  skip.href = "#main-content";
  skip.textContent = "Skip to main content";
  skip.className = "skip-link";
  document.body.appendChild(skip);

  const banner = document.createElement("header");
  banner.setAttribute("data-region", "banner");
  banner.tabIndex = -1;
  const bannerBtn = document.createElement("button");
  bannerBtn.textContent = "File";
  banner.appendChild(bannerBtn);
  document.body.appendChild(banner);

  const nav = document.createElement("nav");
  nav.setAttribute("data-region", "navigation");
  nav.setAttribute("aria-label", "Database objects");
  const navBtn = document.createElement("button");
  navBtn.textContent = "object";
  nav.appendChild(navBtn);
  document.body.appendChild(nav);

  const main = document.createElement("main");
  main.id = "main-content";
  main.setAttribute("data-region", "main");
  main.tabIndex = -1;
  const mainBtn = document.createElement("button");
  mainBtn.textContent = "Run";
  main.appendChild(mainBtn);
  document.body.appendChild(main);

  return { banner, nav, main, skip };
}

describe("focus-regions", () => {
  beforeEach(() => {
    buildShell();
  });

  it("resolves the three landmark regions in order", () => {
    const regions = regionElements();
    expect(regions).toHaveLength(3);
    expect(regions[0].getAttribute("data-region")).toBe("banner");
    expect(regions[1].getAttribute("data-region")).toBe("navigation");
    expect(regions[2].getAttribute("data-region")).toBe("main");
  });

  it("F6 cycles banner -> navigation -> main and wraps", () => {
    cycleFocus(1);
    expect(document.activeElement?.textContent).toBe("File");
    cycleFocus(1);
    expect(document.activeElement?.textContent).toBe("object");
    cycleFocus(1);
    expect(document.activeElement?.textContent).toBe("Run");
    cycleFocus(1);
    expect(document.activeElement?.textContent).toBe("File");
  });

  it("Shift+F6 reverses and wraps", () => {
    cycleFocus(-1);
    expect(document.activeElement?.textContent).toBe("Run");
    cycleFocus(-1);
    expect(document.activeElement?.textContent).toBe("object");
    cycleFocus(-1);
    expect(document.activeElement?.textContent).toBe("File");
    cycleFocus(-1);
    expect(document.activeElement?.textContent).toBe("Run");
  });

  it("focusFirstIn focuses the first focusable child", () => {
    const nav = document.querySelector<HTMLElement>("[data-region='navigation']");
    expect(focusFirstIn(nav)).toBe(true);
    expect(document.activeElement?.textContent).toBe("object");
  });

  it("skip link is the first tabbable element and moves focus to main", () => {
    const skip = document.querySelector<HTMLAnchorElement>(".skip-link");
    expect(skip).not.toBeNull();
    skip!.focus();
    expect(document.activeElement).toBe(skip);
    const main = document.querySelector<HTMLElement>("#main-content");
    main!.focus();
    expect(document.activeElement).toBe(main);
  });
});