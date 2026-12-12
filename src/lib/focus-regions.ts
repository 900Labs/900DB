// Landmark focus-region helper for the F6/Shift+F6 focus cycle.
//
// Region order matches the application landmark taxonomy in App.svelte:
// banner (MenuBar) -> navigation (BrowseSidebar) -> main (QueryPanel). The
// cycle wraps. Each region's first focusable element receives focus; if none is
// focusable, the region container itself becomes the focus target (it is
// tabindex=-1 in the markup so it can host programmatic focus).

export interface FocusRegion {
  id: string;
  selector: string;
}

export const FOCUS_REGIONS: readonly FocusRegion[] = [
  { id: "banner", selector: "[data-region='banner']" },
  { id: "navigation", selector: "[data-region='navigation']" },
  { id: "main", selector: "[data-region='main']" },
];

const FOCUSABLE_SELECTOR = [
  "a[href]",
  "button:not([disabled])",
  "textarea",
  "select",
  "input",
  "[tabindex]:not([tabindex='-1'])",
  "[data-focusable='true']",
].join(",");

export function focusFirstIn(regionEl: HTMLElement | null): boolean {
  if (regionEl === null) return false;
  const focusable = Array.from(regionEl.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR))
    .find((el) => !el.matches(":disabled, [tabindex='-1']") && !el.closest("[hidden], [inert]"));
  if (focusable) {
    focusable.focus();
    return true;
  }
  if (typeof regionEl.focus === "function") {
    regionEl.focus();
    return regionEl === document.activeElement;
  }
  return false;
}

export function regionElements(
  root: Document | HTMLElement = document,
): HTMLElement[] {
  return FOCUS_REGIONS.map((r) =>
    root.querySelector<HTMLElement>(r.selector),
  ).filter((el): el is HTMLElement => el !== null);
}

export function activeRegionIndex(
  regions: HTMLElement[],
): number {
  const active = document.activeElement;
  if (active === null) return -1;
  for (let i = 0; i < regions.length; i++) {
    if (regions[i].contains(active)) return i;
  }
  return -1;
}

export interface CycleResult {
  region: HTMLElement | null;
  index: number;
}

export function cycleFocus(direction: 1 | -1 = 1): CycleResult {
  const regions = regionElements();
  if (regions.length === 0) return { region: null, index: -1 };
  const current = activeRegionIndex(regions);
  let next: number;
  if (current === -1) {
    next = direction === 1 ? 0 : regions.length - 1;
  } else {
    next = (current + direction + regions.length) % regions.length;
  }
  const target = regions[next];
  focusFirstIn(target);
  return { region: target, index: next };
}