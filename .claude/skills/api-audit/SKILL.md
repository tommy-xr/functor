---
name: api-audit
description: Audit the Functor Lang API surface (the engine prelude `.funi` modules and the standard library) for opportunities to simplify and coalesce — the same concept spelled differently across modules, diverging argument order, suffix variants that could be one function, parallel types, unused surface — and return a ranked list of proposals that each keep every capability. Use when asked to audit, simplify, unify, or review the consistency of the API or prelude, or to check one module against the rest before or after adding to it. Args: optional module names to scope the audit (e.g. `/api-audit Scene Sprite Instance`).
---

# API surface audit

The surface grows one PR at a time, and each addition is locally reasonable.
Divergence only shows when modules are read side by side, which no single PR
does. This skill is that side-by-side read. It produces **proposals**, not
changes: every proposal is a breaking change to games, so the user picks which
ones to act on.

The standard a proposal has to meet: **fewer things to learn, nothing you can no
longer do.** A proposal that removes a capability, or trades one spelling for
another with no reduction in what a game author has to remember, does not
qualify.

## 1. Inventory

```sh
node .claude/skills/api-audit/scripts/surface.mjs                    # everything
node .claude/skills/api-audit/scripts/surface.mjs --module Scene,Sprite
node .claude/skills/api-audit/scripts/surface.mjs --shared-only      # just the cross-module table
```

It reads the same embedded sources the API reference is generated from, so it
cannot drift from what ships. Output is two parts:

- **Per module**: every public item with its signature, prefixed by a usage
  count across `examples/`, `cli/templates/`, `site/examples/` and
  `functor-prelude/stdlib/`.
- **Names shared across modules**: each member name that two or more modules
  define, signatures side by side. `!=` marks names whose signatures differ in
  shape.

Two limits to keep in mind. The usage count is a text match on `Module.name`,
so calls through `open Module` and operator sugar (`45deg * 2.0` calls
`Angle.scale`) count as zero: **zero means check by hand, never "dead"**. And
`!=` is a filter, not a finding: `List.length` and `Vec3.length` differ because
they are different things.

The table only catches divergence that shares a *name*. The more valuable
findings share a *concept* under different names, and those come from reading
(step 2).

For a full audit, read the whole output (about 1,200 lines). For a scoped audit,
still run `--shared-only` unscoped: a module can only be judged against the
rest.

## 2. Look for these

Work through the lenses in order; the early ones find the most.

1. **One concept, several names.** Group modules that do the same job on
   different subjects (the scene-graph family `Scene` / `Sprite` / `Instance` /
   `Solid` / `Sketch`; the branded scalars `Angle` / `Time`; the builders
   `Config` / `Settings` / `Xr`; `Effect` / `Sub`; `Ui` / `Html`) and line up
   their verbs. Placing, scaling, tinting, fading, grouping and constructing
   should each have one spelling across a family.
2. **Argument order.** The prelude is thread-last: the subject is the LAST
   parameter so it pipes (`v |> Vec3.scale(2.0)`). Flag a function whose subject
   is elsewhere, and families whose non-subject arguments come in different
   orders (colour before size in one module, after in another).
3. **Suffix variants.** `fooThen`, `fooAt`, `fooXYZ`, `fooMsg`, `fooOf` next to
   `foo`: each is a second name for one operation. Ask whether one function with
   a richer argument, an option, or a composing modifier covers all of them.
4. **Parallel types.** Two types carrying the same data (a point record beside
   `Vec3.t`), or one concept that is a branded type in one module and a bare
   `float`/`string` in another. Also type-name casing that differs between
   modules.
5. **Modifier shape.** The same capability as a flag in one place
   (`(bool, t) => t`) and as a marker in another (`(t) => t`).
6. **Unused or single-use surface.** Low counts are candidates for folding into
   a neighbour, after the by-hand check above. An item used only by its own
   example is weaker evidence of need than one used by several games.
7. **Missing symmetry.** A family where most members have an operation and one
   does not. This lens *adds* surface, so only raise it when the gap makes
   authors learn an exception.

## 3. Check each candidate before reporting it

A candidate becomes a finding only after all four:

- **Read the doc comment** on both sides (`functor-prelude/prelude/<module>.funi`,
  `functor-lang/stdlib/`). A divergence the source explains is a decision, not
  an accident. Report it only if you can argue the stated reason no longer
  holds.
- **Check `settled.md`** in this skill's directory. It lists divergences that
  were already examined and kept, with the reason. Do not re-raise one unless
  its reason has changed, and say so if it has.
- **Prove nothing is lost.** Write the "after" call for every distinct way the
  "before" forms are used in the repo. If one use has no "after", the proposal
  either grows to cover it or is dropped.
- **Count the blast radius.** Call sites from the usage column, plus what the
  rename touches beyond games: the `.funi` signature, the registration in
  `functor_lang_prelude.rs` (both producers consume it), the `functor-lang`
  skill, templates, site docs and examples, and goldens for anything visible.

Then rate it. **Value** is how much an author stops having to remember: a
family-wide inconsistency outranks a one-off. **Cost** is the blast radius. A
high-count rename with small value is a real finding that belongs at the bottom
of the list, not left out.

## 4. Report

Lead with a one-paragraph read of the surface's overall state, then the findings
ranked by value over cost. Each finding:

```
### <n>. <the concept>, in one line
Today:    Scene.translate(v, s)   Sprite.move(x, y, s)       (256 / 102 uses)
Proposed: one offset verb for both modules
Keeps:    every current use has a direct equivalent
Why:      <what an author no longer has to remember>
Cost:     <call sites> + <.funi / prelude / skill / docs / goldens as applicable>
Risk:     <anything that could go wrong, or "none found">
```

End with two short lists: **kept on purpose** (candidates dropped because the
source or `settled.md` explains them) and **could not decide** (candidates where
the trade is a judgement call, stated as a question).

Do not start implementing. The report is the deliverable; the user chooses.

## 5. After the user decides

- **Rejected, or kept on purpose**: add a line to `settled.md` with the reason,
  so the next audit starts from it.
- **Accepted**: one concept per PR, per the repo's small-PR rule. There is no
  deprecation or renamed-name hint in the language, so a rename is a flag day:
  change the `.funi`, the registration, every call site and the `functor-lang`
  skill together. Old code then fails to check with the generic "module `X` has
  no `y`", so the PR body states the rewrite (`old(a, b)` → `new(a, b)`).
  Projects outside this repo break too; name any you know of. `npm run
  check:docs`, the prelude tests and `functor test` on the touched examples are
  the gate; visible changes also need `npm run test:golden`.
