// Crossfades are plain model data. Keep the two outgoing clips and their
// start times so pose can reconstruct an interruption using the caller's fade.
let start = (clip: string, tts: float) =>
  {
    current: clip,
    since: tts,
    prevClip: clip,
    prevSince: tts,
    olderClip: clip,
    olderSince: tts,
    fadeStart: tts,
    fades: 0.0,
  }

// Replaying the current clip keeps its playhead. Multiple requests at the
// same instant replace the target before it has gained any weight.
let play = (clip: string, tts: float, st) =>
  if clip == st.current then st
  else if st.fades > 0.0 && tts == st.since then { st with current: clip }
  else {
    current: clip,
    since: tts,
    prevClip: st.current,
    prevSince: st.since,
    olderClip: st.prevClip,
    olderSince: st.prevSince,
    fadeStart: tts,
    // At three transitions even the older clip may have been fading in.
    fades: Math.min(3.0, st.fades + 1.0),
  }

// Normally the outgoing clip keeps playing. On interruption both samples
// freeze at the playheads they had when the next transition began.
let outgoing = (st, fade: float, tts: float): Anim.t =>
  let age = st.fadeStart - st.prevSince in
  if st.fades < 2.0 || age >= fade then Anim.clip(st.prevClip, tts - st.prevSince)
  else
    let w = Math.smoothstep(0.0, fade, age) in
    let olderAge = st.prevSince - st.olderSince in
    let frozen = st.fades >= 3.0 && olderAge < fade in
    // Reconstruct only the newest pair on repeated interruptions.
    let olderTime = if frozen then olderAge else st.fadeStart - st.olderSince in
    let share = if frozen then Math.smoothstep(0.0, fade, olderAge) else 1.0 in
    // Very short intervals can leave both weights below the renderer's
    // rotation threshold. Normalize before converting to float32.
    let olderWeight = (1.0 - w) * share in
    let total = olderWeight + w in
    if total <= 0.0 then Anim.clip(st.olderClip, olderTime)
    else Anim.blend([
      (Anim.clip(st.olderClip, olderTime), olderWeight / total),
      (Anim.clip(st.prevClip, age), w / total),
    ])

let pose = (st, fade: float, tts: float): Anim.t =>
  let current = Anim.clip(st.current, tts - st.since) in
  let elapsed = tts - st.fadeStart in
  if st.fades == 0.0 || fade <= 0.0 || elapsed >= fade then current
  else
    let from = outgoing(st, fade, tts) in
    if elapsed <= 0.0 then from
    else
      let w = Math.smoothstep(0.0, fade, elapsed) in
      Anim.blend([(from, 1.0 - w), (current, w)])
