# Settled divergences

Divergences an audit examined and kept. One entry each: what differs, why it
stays, and the date. Re-raise one only if its reason has stopped being true.

- **`Angle.scale` / `Time.scale` take the subject FIRST** (`(t, float) => t`),
  unlike `Vec3.scale` and the rest of the thread-last prelude. They back the
  unit operators (`45deg * 2.0`), and every declared `*` has that shape; the
  `.funi` doc comment says so. (2026-12-16)
