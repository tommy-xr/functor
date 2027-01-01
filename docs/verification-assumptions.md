# Verification assumptions

Cite the IDs a claim depends on, the program revision, and the input domain.
Add a numbered entry for any missing premise. Keep IDs stable across edits.
**Tested** means a regression test exercises the claim on specific inputs.
**Manual** means the claim needs source inspection or a premise supplied by
the caller. Neither establishes a universal result.

## Host and library

| ID | Assumption | Evidence |
| --- | --- | --- |
| H1 | The engine prelude exposes the declared external names. This checks names only. | Tested by `prelude_signatures_map_to_host_paths`. |
| H2 | External reads declare their dependencies with `impure[class]` and record the matching class at runtime. | Tested on sampled calls by `impure_headers_match_the_reads_each_builtin_notes`. |
| H3 | For a fixed frame snapshot, equal calls to the same impure reader return the same opaque value. | Manual. Require a frozen source for that class. H2 alone gives no stability guarantee. |
| H4 | Replaying the same sequence of effect requests supplies the recorded answers. | Tested by `same_program_under_fake_and_replay` and `replay_divergence_is_reported_at_the_op`. |
| H5 | `Random.step` returns a draw in [0, 1). | Manual. In `random_step`, shifting a 64-bit unsigned value right by 11 leaves at most 53 bits. Multiplication by 2⁻⁵³ gives at most 1 − 2⁻⁵³. |
| H6 | A successful `List.map` preserves length. | Manual. The evaluator's `Builtin::ListMap` pushes one result per input. A callback error aborts the call. |
| H7 | `Solid.volume` uses signed mesh volume. | Manual. `Mesh::volume` sums scalar triple products and divides by six. `planes_frames_and_edges` tests representative solids. |

For H3, key the value by reader, arguments and snapshot. Use a fresh value
after a physics step, UI change or file change, even within a frame. If the
source can change between calls, treat each read independently. H4 covers
recorded effects only. It cannot freeze a live file.

For H7, a nonnegative bound needs assumptions about mesh orientation and
numerical error. A failed mesh operation gives no volume bound.

## Interpreter

| ID | Assumption | Evidence |
| --- | --- | --- |
| I1 | Closures retain their lexical environment during evaluation. | Tested by `closures_capture_their_environment`. |
| I2 | With contract checks enabled, a saturated call checks its preconditions before the body. A failed precondition skips the body and postconditions. A postcondition can inspect the returned value. | Tested by `clauses_are_checked_once_when_the_call_is_saturated`, `a_failed_requires_skips_the_body_and_the_ensures` and `a_broken_ensures_adds_the_result`. |
| I3 | A completed exhaustive list property covers its supplied cases. An empty list passes vacuously. Generated samples can miss inputs. | Tested by `list_binders_are_exhaustive`, `an_empty_list_holds_vacuously` and `samples_find_interior_failures_deterministically`. |
| I4 | Property cases consume evaluator fuel. Recursion also has a depth limit. | Tested by `cases_are_charged_against_the_budget` and `recursion_meets_the_depth_cap_cleanly`. |

A bound observed under I3 and I4 applies to the cases run. It says nothing
about wall time or untested inputs. For example, checking trees up to depth
ten leaves the induction step for arbitrary depth open.

## Recheck the evidence

Run these from the repository root. The host tests live in
`functor_lang_prelude.rs`. The interpreter tests live in the three suites below.

```sh
cargo test -p functor_runtime_common --lib -- prelude_signatures_map_to_host_paths impure_headers_match_the_reads_each_builtin_notes same_program_under_fake_and_replay replay_divergence_is_reported_at_the_op planes_frames_and_edges
cargo test -p functor-lang --test contracts --test forall --test run
```
