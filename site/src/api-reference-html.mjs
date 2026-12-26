// Render the generated API reference to static HTML at build time.
//
// The reference used to be built in the browser from the bundled JSON, which
// meant a plain (no-JS) GET of /docs/ returned only the page shell — invisible
// to the LLM agents Functor is meant to be readable by. This module is the
// single renderer: `build.mjs` calls it to bake the real markup into
// `dist/docs/index.html`, and `src/api-docs.ts` only enhances that markup
// (search/filter). The emitted class names, ids and `data-*` attributes are
// what the client script and `styles.css` expect.

const escapeText = (value) =>
  String(value).replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);

const escapeAttr = (value) => escapeText(value).replace(/"/g, "&quot;");

export const slug = (name) => `api-${name.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`;

// Inline Markdown: `` `code` ``, **bold** and *italic*. Bold can hold code, and
// a `*` inside code is just a star, so code spans step aside while the stars
// are read. A bare ``` `` ``` is literal backticks, not an empty code span.
const inlineProse = (prose) => {
  const spans = [];
  return escapeText(prose)
    .replace(/`([^`\n]+)`/g, (_, code) => `\0${spans.push(code) - 1}\0`)
    .replace(/\*\*(\S(?:.*?\S)?)\*\*/g, "<strong>$1</strong>")
    .replace(/\*([^\s*](?:[^*]*[^\s*])?)\*/g, "<em>$1</em>")
    .replace(/\0(\d+)\0/g, (_, index) => `<code>${spans[index]}</code>`);
};

const codeBlock = (lines) => `<pre><code>${escapeText(lines.join("\n"))}</code></pre>`;

// The Markdown the `.funi` docs use: paragraphs, `-` lists, and code that is
// either fenced or indented by four spaces.
const prose = (text) => {
  const lines = text.split("\n");
  const out = [];
  while (lines.length > 0) {
    const line = lines.shift();
    if (line.trim() === "") continue;
    if (line.startsWith("```")) {
      const end = lines.findIndex((next) => next.startsWith("```"));
      if (end < 0) throw new Error(`unclosed code fence in API docs: ${text}`);
      out.push(codeBlock(lines.splice(0, end)));
      lines.shift(); // the closing fence
      continue;
    }
    // The rest of this block: up to a blank line or whatever starts another.
    const rest = (starts) => {
      const end = lines.findIndex((next) => next.trim() === "" || starts.test(next));
      return lines.splice(0, end < 0 ? lines.length : end);
    };
    if (line.startsWith("    ")) {
      out.push(codeBlock([line, ...rest(/^ {0,3}\S/)].map((code) => code.slice(4))));
    } else if (line.startsWith("- ")) {
      const entries = [line, ...rest(/^```/)].join("\n").slice(2).split("\n- ");
      const items = entries.map((entry) => `<li>${inlineProse(entry.replace(/\s+/g, " "))}</li>`);
      out.push(`<ul>${items.join("")}</ul>`);
    } else {
      out.push(`<p>${inlineProse([line, ...rest(/^(- |```)/)].join(" "))}</p>`);
    }
  }
  return out.join("\n");
};

// What a search finds: the words as read, without fences, backticks or stars
// for emphasis.
const searchable = (text) =>
  escapeAttr(
    text
      .replace(/^```.*$/gm, "")
      .replace(/`|\*\*/g, "")
      .replace(/\*([^\s*](?:[^*]*[^\s*])?)\*/g, "$1")
      .replace(/\s+/g, " ")
      .toLowerCase(),
  );

const item = (entry) => {
  const id = slug(entry.qualified_name);
  const search = `${entry.qualified_name} ${entry.name} ${entry.kind} ${entry.declaration} ${entry.docs}`;
  return [
    `<article class="api-item" id="${escapeAttr(id)}" data-search="${searchable(search)}">`,
    `<h3><a href="#${escapeAttr(id)}" title="Link to ${escapeAttr(entry.qualified_name)}">${escapeText(entry.qualified_name)}</a>` +
      `<span class="api-kind api-kind-${escapeAttr(entry.kind)}">${escapeText(entry.kind)}</span></h3>`,
    `<pre class="api-declaration"><code>${escapeText(entry.declaration)}</code></pre>`,
    prose(entry.docs),
    `</article>`,
  ].join("\n");
};

// A category label repeats across groups (both halves have an "Input"), so
// everything the filter keys on is the group-qualified pair, not the label.
const categoryKey = (module) => `${module.group ?? "engine"}:${module.category ?? ""}`;

const module_ = (module) => {
  const id = slug(module.name);
  const entries = `${module.items.length} ${module.items.length === 1 ? "entry" : "entries"}`;
  return [
    `<section class="api-module" id="${escapeAttr(id)}" data-group="${escapeAttr(module.group ?? "engine")}" data-category="${escapeAttr(categoryKey(module))}" data-search="${searchable(`${module.name} ${module.category ?? ""}`)}" data-docs="${searchable(module.docs)}">`,
    `<h2><span>${escapeText(module.name)}</span><span class="api-module-count">${entries}</span></h2>`,
    prose(module.docs),
    `<div class="api-items">`,
    module.items.map(item).join("\n"),
    `</div>`,
    `</section>`,
  ].join("\n");
};

const GROUP_LABELS = { engine: "Engine", stdlib: "Standard library" };

const navLink = (module) =>
  `<a href="#${escapeAttr(slug(module.name))}" data-module="${escapeAttr(module.name.toLowerCase())}">${escapeText(module.name)}</a>`;

// The nav is grouped so the two halves of the API — what the game runner
// provides, and what the language itself ships — are visibly distinct, and
// each group is subdivided by category so a 37-module list reads as a handful
// of topics. Both levels are single elements so the search filter can hide a
// whole empty category, and a whole empty group.
const navGroups = (modules) => {
  const groups = [];
  for (const module of modules) {
    const group = module.group ?? "engine";
    if (groups.at(-1)?.group !== group) groups.push({ group, categories: [] });
    const categories = groups.at(-1).categories;
    const key = categoryKey(module);
    if (categories.at(-1)?.key !== key)
      categories.push({ key, label: module.category ?? "", modules: [] });
    categories.at(-1).modules.push(module);
  }
  return groups
    .map((entry) =>
      [
        `<div class="api-nav-group" data-group="${escapeAttr(entry.group)}">`,
        `<div class="api-nav-group-label">${escapeText(GROUP_LABELS[entry.group] ?? entry.group)}</div>`,
        entry.categories
          .map((category) =>
            [
              `<div class="api-nav-category" data-group="${escapeAttr(entry.group)}" data-category="${escapeAttr(category.key)}">`,
              `<div class="api-nav-category-label">${escapeText(category.label)}</div>`,
              category.modules.map(navLink).join("\n"),
              `</div>`,
            ].join("\n"),
          )
          .join("\n"),
        `</div>`,
      ].join("\n"),
    )
    .join("\n");
};

const GROUP_BLURBS = {
  engine: "Provided by the game runner — available to a hosted <code>.fun</code> game.",
  stdlib:
    "Ships with the language — available in every Functor Lang program, runner or not.",
};

// A labelled divider announces each group in the scrolling reference. It is
// presentational (the headings that structure the page are the module ones),
// and api-docs.ts hides it when the filter empties its group.
const divider = (group) =>
  [
    `<div class="api-group-divider" data-group="${escapeAttr(group)}">`,
    `<h2>${escapeText(GROUP_LABELS[group] ?? group)}</h2>`,
    `<p>${GROUP_BLURBS[group] ?? ""}</p>`,
    `</div>`,
  ].join("\n");

// Inside a group, each category announces itself the same way — one level
// quieter, and hidden by the filter when its last module goes.
const categoryHeading = (module) =>
  [
    `<div class="api-category-divider" data-group="${escapeAttr(module.group ?? "engine")}" data-category="${escapeAttr(categoryKey(module))}">`,
    `<h2>${escapeText(module.category ?? "")}</h2>`,
    `</div>`,
  ].join("\n");

const sections = (modules) => {
  const out = [];
  let group;
  let category;
  for (const module of modules) {
    const moduleGroup = module.group ?? "engine";
    if (moduleGroup !== group) {
      group = moduleGroup;
      out.push(divider(group));
    }
    // The key carries the group, so a group change always opens a category too.
    if (categoryKey(module) !== category) {
      category = categoryKey(module);
      out.push(categoryHeading(module));
    }
    out.push(module_(module));
  }
  return out.join("\n");
};

/** The static markup for the reference page: module nav, sections, and counts. */
export const renderApiReference = (reference) => ({
  nav: navGroups(reference.modules),
  sections: sections(reference.modules),
  moduleCount: reference.modules.length,
  itemCount: reference.modules.reduce((total, module) => total + module.items.length, 0),
});
