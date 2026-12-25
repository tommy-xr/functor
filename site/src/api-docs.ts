// Progressive enhancement for the prerendered API reference: the markup for
// every module and declaration is baked into docs/index.html at build time by
// site/build.mjs, so the page is complete without JavaScript (and readable by
// any plain HTTP fetch). This script only adds the live search/filter.

// Every element below is part of the API-reference page's own markup
// (site/docs/index.html);
// a missing one is a build-time authoring bug, and asserting rather than
// guarding keeps the original behaviour (a TypeError on the first use).
const moduleNav = document.querySelector("#api-module-nav")!;
const referenceRoot = document.querySelector("#api-reference")!;
const search = document.querySelector<HTMLInputElement>("#api-search")!;
const results = document.querySelector("#api-results")!;

const filterReference = (): void => {
  const query = search.value.trim().toLowerCase();
  let visibleItems = 0;
  let visibleModules = 0;
  // Modules still showing per group ("engine" / "stdlib") and per category
  // (group-qualified, e.g. "stdlib:Input"), so a heading and its nav block
  // disappear along with the last module under it.
  const perGroup = new Map<string, number>();
  const perCategory = new Map<string, number>();

  for (const section of referenceRoot.querySelectorAll<HTMLElement>(".api-module")) {
    // Named by the search: show all of it. Only mentioned in its introduction:
    // show that, with just the declarations that match themselves.
    const moduleMatches = query && section.dataset.search!.includes(query);
    const mentioned = query && section.dataset.docs!.includes(query);
    let moduleItems = 0;
    for (const item of section.querySelectorAll<HTMLElement>(".api-item")) {
      const visible = !query || moduleMatches || item.dataset.search!.includes(query);
      item.hidden = !visible;
      if (visible) moduleItems += 1;
    }
    const shown = moduleItems > 0 || Boolean(mentioned);
    section.hidden = !shown;
    const navLink = moduleNav.querySelector<HTMLElement>(
      `[data-module="${section.id.slice(4)}"]`
    );
    if (navLink) navLink.hidden = !shown;
    if (shown) {
      visibleModules += 1;
      visibleItems += moduleItems;
      const group = section.dataset.group ?? "engine";
      perGroup.set(group, (perGroup.get(group) ?? 0) + 1);
      const category = section.dataset.category ?? "";
      perCategory.set(category, (perCategory.get(category) ?? 0) + 1);
    }
  }

  for (const element of document.querySelectorAll<HTMLElement>(
    ".api-group-divider, .api-nav-group"
  )) {
    element.hidden = (perGroup.get(element.dataset.group ?? "engine") ?? 0) === 0;
  }

  for (const element of document.querySelectorAll<HTMLElement>(
    ".api-category-divider, .api-nav-category"
  )) {
    element.hidden = (perCategory.get(element.dataset.category ?? "") ?? 0) === 0;
  }

  results.textContent = query
    ? `${visibleItems} ${visibleItems === 1 ? "declaration" : "declarations"} in ${visibleModules} ${visibleModules === 1 ? "module" : "modules"}`
    : "";
};

search.addEventListener("input", filterReference);
document.addEventListener("keydown", (event) => {
  if (
    event.key === "/" &&
    document.activeElement !== search &&
    !["INPUT", "TEXTAREA"].includes(document.activeElement?.tagName ?? "")
  ) {
    event.preventDefault();
    search.focus();
  }
  if (event.key === "Escape" && document.activeElement === search) {
    search.value = "";
    filterReference();
    search.blur();
  }
});
