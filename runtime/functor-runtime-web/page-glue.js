// Input, the webview overlay and the seams a host uses: what the CLI's page
// (index-functor-lang.html) and the site's player.html share. Each page keeps
// how its program arrives and its look.

import {
  functor_lang_inspector_trace,
  functor_lang_inspector_trace_gen,
  functor_lang_is_running,
  functor_lang_key_event,
  functor_lang_mouse_button,
  functor_lang_mouse_move,
  functor_lang_mouse_wheel,
  functor_lang_pick_source,
  functor_lang_state,
  functor_lang_touch_event,
  functor_lang_ui_key,
  functor_lang_ui_pointer,
  functor_lang_ui_pointer_leave,
  functor_lang_ui_wants_keyboard,
  functor_lang_ui_wants_pointer,
  functor_lang_uses_captured_mouse_input,
  functor_lang_viewer_detached,
  functor_lang_viewer_look,
  functor_lang_viewer_move,
  functor_lang_viewer_zoom,
  functor_lang_webview_click,
  functor_lang_webview_gen,
  functor_lang_webview_html,
  functor_lang_webview_input,
} from "./pkg/functor_runtime_web.js";

// Map a browser KeyboardEvent.code to the canonical key code expected by
// the game (functor_runtime_common::Key as i32). Keep in sync with that enum:
// A=1..Z=26, then the entries below. 0 = Unknown.
const keyCode = (code) => {
  // "KeyA".."KeyZ" -> 1..26 ('A' is char code 65).
  if (code.length === 4 && code.startsWith("Key")) {
    return code.charCodeAt(3) - 64;
  }
  // "Digit0".."Digit9" / "Numpad0".."Numpad9" -> Num0=34..Num9=43.
  if (code.startsWith("Digit") && code.length === 6) {
    return code.charCodeAt(5) - 48 + 34;
  }
  if (code.startsWith("Numpad") && code.length === 7) {
    return code.charCodeAt(6) - 48 + 34;
  }
  switch (code) {
    case "ArrowUp": return 27;
    case "ArrowDown": return 28;
    case "ArrowLeft": return 29;
    case "ArrowRight": return 30;
    case "Space": return 31;
    case "Enter": return 32;
    case "Escape": return 33;
    case "Tab": return 44;
    case "ShiftLeft": case "ShiftRight": return 45;
    case "ControlLeft": case "ControlRight": return 46;
    case "AltLeft": case "AltRight": return 47;
    case "Minus": return 60;
    case "Equal": return 61;
    case "BracketLeft": return 62;
    case "BracketRight": return 63;
    case "Backslash": return 64;
    case "Semicolon": return 65;
    case "Quote": return 66;
    case "Comma": return 67;
    case "Period": return 68;
    case "Slash": return 69;
    default: {
      // "F1".."F12" -> 48..59.
      const f = /^F([1-9]|1[0-2])$/.exec(code);
      return f ? 47 + Number(f[1]) : 0;
    }
  }
};
// Keys the game hears that keep their browser action too: Tab moves
// focus and the function keys reload, go full screen or open devtools.
const browserKey = (code) => code === "Tab" || /^F([1-9]|1[0-2])$/.test(code);

// Wire the page's keyboard, mouse, touch and game UI to the runtime. Expects
// #canvas, #webview, #mouselook and #capture-hint in the page.
//
// `mouseCapture`: the game may take the mouse (pointer lock).
// `pageScrolls`: a decorative embed in a scrolling page: a swipe or wheel over
// it scrolls that page and isn't the game's.
export const setupInput = ({ mouseCapture, pageScrolls = false }) => {
  const visiblePointer = window.__functorCursorPolicy === "visible";
  const mouseLook = document.getElementById("mouselook");
  const canvas = document.getElementById("canvas");
  const captureHint = document.getElementById("capture-hint");
  let captureHintTimer = 0;
  const showCaptureHint = (visible, html = "Press <kbd>Esc</kbd> to release mouse") => {
    window.clearTimeout(captureHintTimer);
    if (visible) captureHint.innerHTML = html;
    captureHint.classList.toggle("visible", visible);
    captureHint.setAttribute("aria-hidden", String(!visible));
    if (visible) {
      captureHintTimer = window.setTimeout(() => {
        captureHint.classList.remove("visible");
        captureHint.setAttribute("aria-hidden", "true");
      }, 2500);
    }
  };
  const gameOwnsCapturedMouse = () =>
    mouseCapture &&
    !visiblePointer &&
    functor_lang_is_running() &&
    functor_lang_uses_captured_mouse_input();
  const anyMouse = window.matchMedia("(any-hover: hover)");
  const syncGameMouseCaptureUi = () => {
    // A finger turns by dragging; a touch screen alone has no mouse to give.
    mouseLook.hidden = !gameOwnsCapturedMouse() || !anyMouse.matches;
    if (
      mouseLook.hidden &&
      document.pointerLockElement === canvas &&
      !debugCameraOwnsInput()
    ) {
      document.exitPointerLock();
    }
    setTimeout(syncGameMouseCaptureUi, 250);
  };
  // Keyboard. Ignore auto-repeat (the game tracks held state itself), and
  // swallow keys we handle so Space/arrows don't scroll the page.
  // While a Ui.textInput is focused (the runtime reports it after each
  // frame), keydowns route to the OVERLAY instead — the game's input
  // hook is suppressed (docs/ui-interaction.md U4; repeats pass
  // through so held backspace repeats). Modifier combos (Cmd+R,
  // Ctrl+…) and unconsumed keys (F5) keep their browser behavior.
  // `gameHeld` tracks the presses the GAME actually received, so a
  // release whose press was swallowed by a focused field never leaks
  // a phantom release edge.
  const gameHeld = new Set();
  const debugHeld = new Set();
  const debugKeys = new Set(["KeyW", "KeyA", "KeyS", "KeyD", "KeyQ", "KeyE"]);
  // Pointer lock can begin before the runtime applies the queued detach.
  // The scrubber claims shell ownership for that entire handshake so the
  // first captured event can never leak into the game/replay.
  const debugCameraOwnsInput = () =>
    functor_lang_viewer_detached() ||
    window.__scrub?.ownsDetachedInput?.() === true;
  const debugCameraCapturesKeys = () =>
    debugCameraOwnsInput() &&
    (document.pointerLockElement === canvas ||
      !functor_lang_viewer_detached());
  syncGameMouseCaptureUi();
  // The webview keyboard gate (native parity): while an Html.input in
  // the webview's shadow root is focused, keys are the BROWSER's —
  // they type into the real DOM field — and the game's input hook
  // hears none of it. Escape DEFOCUSES the field first (the
  // Ui.textInput rule); the release-side gameHeld discipline already
  // keeps a swallowed press from leaking a phantom release.
  const webviewActiveInput = () => {
    const shadow = document.getElementById("webview").shadowRoot;
    const active = shadow && shadow.activeElement;
    return active && active.hasAttribute("data-fn-input") ? active : null;
  };
  // What a click would have done, so keys reach the game.
  canvas.tabIndex = -1;
  canvas.style.outline = "none";
  const takeKeyboard = () => {
    window.focus();
    canvas.focus({ preventScroll: true });
  };
  window.addEventListener("keydown", (e) => {
    const code = keyCode(e.code);
    // Pointer-locked debug navigation is shell-owned even if an in-game
    // text field retained focus from before detaching. Other keys keep
    // their ordinary focused-field behavior.
    if (
      code !== 0 &&
      debugCameraCapturesKeys() &&
      debugKeys.has(e.code) &&
      !gameHeld.has(code)
    ) {
      e.preventDefault();
      if (!e.repeat) {
        debugHeld.add(e.code);
      }
      return;
    }
    const webviewInput = webviewActiveInput();
    if (webviewInput) {
      if (e.key === "Escape") {
        webviewInput.blur();
        e.preventDefault();
      }
      return;
    }
    if (functor_lang_ui_wants_keyboard()) {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (functor_lang_ui_key(e.key)) e.preventDefault();
      return;
    }
    if (code === 0) return;
    if (!browserKey(e.code)) e.preventDefault();
    if (!e.repeat) {
      functor_lang_key_event(code, true);
      gameHeld.add(code);
    }
  });
  window.addEventListener("keyup", (e) => {
    const code = keyCode(e.code);
    if (code === 0) return;
    if (debugHeld.delete(e.code)) {
      e.preventDefault();
      return;
    }
    if (gameHeld.delete(code)) functor_lang_key_event(code, false);
  });
  // A key released while the tab/window lacks focus may never emit a
  // keyup here. Synthesize releases for every press the game saw so both
  // its edge hook and the next sampled held-key snapshot recover.
  window.addEventListener("blur", () => {
    for (const code of gameHeld) functor_lang_key_event(code, false);
    gameHeld.clear();
    debugHeld.clear();
  });

  // Sample shell-owned debug movement independently of game time. These
  // keys never enter the model or replay; pointer unlock pauses movement
  // until the viewport is clicked to recapture.
  let debugWasActive = false;
  let lastDebugTick = performance.now();
  const debugTick = (now) => {
    const active = functor_lang_viewer_detached();
    if (!active && debugWasActive) {
      debugHeld.clear();
    }
    const axis = (positive, negative) =>
      (debugHeld.has(positive) ? 1 : 0) - (debugHeld.has(negative) ? 1 : 0);
    if (active && document.pointerLockElement === canvas) {
      const forward = axis("KeyW", "KeyS");
      const right = axis("KeyD", "KeyA");
      const vertical = axis("KeyE", "KeyQ");
      if (forward || right || vertical) {
        functor_lang_viewer_move(
          forward,
          right,
          vertical,
          Math.min((now - lastDebugTick) / 1000, 0.05),
        );
      }
    }
    debugWasActive = active;
    lastDebugTick = now;
    requestAnimationFrame(debugTick);
  };
  requestAnimationFrame(debugTick);

  // Mouse free-look. Pointer Lock is the browser equivalent of the
  // desktop runtime's GLFW cursor capture, giving movementX/Y relative
  // motion. Entered EXPLICITLY via the mouse-capture button (not on every
  // canvas click) so the cursor stays free for the time-travel scrubber;
  // Esc releases the lock (browser default). We accumulate movement into a
  // running position so the game's "delta = current - lastMouse" works the
  // same as on native.
  if (mouseCapture && !visiblePointer) {
    mouseLook.addEventListener("click", () => {
      if (gameOwnsCapturedMouse()) canvas.requestPointerLock();
    });
    // A click on the game does nothing until then, so say what would.
    canvas.addEventListener("click", () => {
      if (mouseLook.hidden || debugCameraOwnsInput()) return;
      if (document.pointerLockElement !== canvas) {
        showCaptureHint(true, "Press <b>🖱 mouse</b> to play with the mouse");
      }
    });
  }
  let ax = 0;
  let ay = 0;
  document.addEventListener("mousemove", (e) => {
    // Only drive the camera while in look mode (pointer locked); otherwise
    // moving the cursor to the scrubber must not rotate the view.
    if (document.pointerLockElement !== canvas) return;
    if (debugCameraOwnsInput()) {
      if (functor_lang_viewer_detached()) {
        functor_lang_viewer_look(e.movementX, e.movementY);
      }
      return;
    }
    if (!gameOwnsCapturedMouse()) return;
    ax += e.movementX;
    ay += e.movementY;
    functor_lang_mouse_move(ax, ay);
  });
  // Native visible-pointer games keep receiving absolute movement over
  // overlays. Capture at window scope so shadow-DOM webviews do too, then
  // translate the page point back into the canvas's CSS-pixel space.
  window.addEventListener("mousemove", (e) => {
    if (!visiblePointer || debugCameraOwnsInput()) return;
    const rect = canvas.getBoundingClientRect();
    // The wasm export takes integers. Floor rather than relying on the
    // JS→wasm truncation so a fractional point just above/left of the
    // canvas stays negative instead of snapping inside at zero.
    functor_lang_mouse_move(
      Math.floor(e.clientX - rect.left),
      Math.floor(e.clientY - rect.top)
    );
  }, { capture: true });

  // The error panel is for reading: it scrolls, and its text can be copied.
  const onErrorPanel = (e) => e.target.id === "functor-lang-error";
  const deliverGameWheel = (e) => {
    e.preventDefault();
    functor_lang_mouse_wheel(Math.sign(e.deltaY));
  };
  canvas.addEventListener("wheel", (e) => {
    if (
      document.pointerLockElement === canvas &&
      debugCameraOwnsInput()
    ) {
      e.preventDefault();
      if (functor_lang_viewer_detached()) {
        functor_lang_viewer_zoom(-Math.sign(e.deltaY));
      }
      return;
    }
    if (visiblePointer) return;
    if (!gameOwnsCapturedMouse() || document.pointerLockElement !== canvas) return;
    deliverGameWheel(e);
  });
  // Native visible-pointer games own wheel input everywhere in the
  // window, including over an interactive webview rectangle. Shadow-DOM
  // targets never bubble through the canvas, so capture at window scope.
  window.addEventListener("wheel", (e) => {
    if (!visiblePointer || pageScrolls || debugCameraOwnsInput() || onErrorPanel(e)) return;
    deliverGameWheel(e);
  }, { capture: true, passive: false });

  // Escape, focus loss, or a denied initial request can leave a detached
  // view intentionally preserved but unlocked. A left click on the
  // viewport recaptures it, mirroring native, and is consumed by the
  // shell rather than leaking into game/UI input.
  canvas.addEventListener("mousedown", (e) => {
    if (
      e.button !== 0 ||
      !functor_lang_viewer_detached() ||
      document.pointerLockElement === canvas
    ) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    takeKeyboard();
    canvas.requestPointerLock();
  });

  // Captured projects deliver mouse buttons only while pointer-locked.
  // Visible projects deliver absolute canvas buttons without locking,
  // with primary-widget arbitration matching native.
  // MouseEvent.button (0 left, 1 middle, 2 right) → the runtime's
  // canonical MouseButton discriminants (1 left, 2 right, 3 middle).
  const buttonCode = (button) =>
    button === 0 ? 1 : button === 2 ? 2 : button === 1 ? 3 : 0;
  const gameButtons = new Set();
  // A tap (finger or pen) moves and presses with no frame between, so whether
  // a widget wants it isn't known: the game and the widget both hear it.
  let tapping = false;
  window.addEventListener("pointerdown", (e) => {
    tapping = e.pointerType !== "mouse";
  }, { capture: true });
  // Match native visible-pointer ownership: only primary is arbitrated
  // with overlays. Right/middle remain game buttons even when a real DOM
  // webview descendant is the event target (and therefore bypasses the
  // canvas listener below).
  window.addEventListener("mousedown", (e) => {
    const code = buttonCode(e.button);
    if (
      !visiblePointer ||
      debugCameraOwnsInput() ||
      onErrorPanel(e) ||
      (code !== 2 && code !== 3)
    ) return;
    e.preventDefault();
    // The scrubber keeps its own focus.
    if (e.target === canvas || e.target.id === "webview") takeKeyboard();
    functor_lang_mouse_button(code, true);
    gameButtons.add(code);
  }, { capture: true });
  canvas.addEventListener("mousedown", (e) => {
    if (
      debugCameraOwnsInput() ||
      (!visiblePointer &&
        (!gameOwnsCapturedMouse() || document.pointerLockElement !== canvas))
    ) return;
    const code = buttonCode(e.button);
    if (code === 0) return;
    // The window capture listener above owns these in visible mode.
    if (visiblePointer && code !== 1) return;
    // Same previous-frame arbitration as native: a primary click on a
    // declarative UI widget isn't the game's.
    if (visiblePointer && code === 1 && !tapping && functor_lang_ui_wants_pointer()) return;
    e.preventDefault();
    takeKeyboard();
    functor_lang_mouse_button(code, true);
    gameButtons.add(code);
  });
  window.addEventListener("mouseup", (e) => {
    const code = buttonCode(e.button);
    // Deliver the release only if the game saw the press, so a button
    // pressed before locking (or on an overlay) can't leak a phantom up.
    if (code !== 0 && gameButtons.delete(code)) functor_lang_mouse_button(code, false);
  });
  // Right-click while aiming must fire, not open the context menu.
  canvas.addEventListener("contextmenu", (e) => {
    if (
      visiblePointer ||
      ((gameOwnsCapturedMouse() || debugCameraOwnsInput()) &&
        document.pointerLockElement === canvas)
    ) e.preventDefault();
  });
  // A shadow-DOM webview target also bypasses the canvas listener.
  window.addEventListener("contextmenu", (e) => {
    if (visiblePointer && !onErrorPanel(e)) e.preventDefault();
  }, { capture: true });
  // A button released outside the window (or after the lock drops) may
  // never emit a mouseup here — synthesize releases so the edge hook and
  // the next sampled snapshot both recover, mirroring `blur` for keys.
  const releaseGameButtons = () => {
    for (const code of gameButtons) functor_lang_mouse_button(code, false);
    gameButtons.clear();
  };
  window.addEventListener("blur", releaseGameButtons);

  // Touch contacts (mobile): forwarded into the sampled-input touch
  // domain with page-assigned small ordinals (browsers hand out
  // arbitrary Touch.identifiers). CSS pixels relative to the canvas,
  // like the visible-pointer path. No preventDefault: the canvas's
  // `touch-action: none` already stops scrolling/zooming, while the
  // browser's compatibility mouse events stay alive so `Ui.*` widgets
  // and mouse-driven games remain tappable on touch devices (a
  // touch-aware game simply ignores the synthesized mouse input).
  const touchOrdinals = new Map(); // Touch.identifier -> { ordinal, x, y }
  const touchEntry = (identifier) => {
    if (touchOrdinals.has(identifier)) return touchOrdinals.get(identifier);
    const used = new Set([...touchOrdinals.values()].map((e) => e.ordinal));
    let ordinal = 0;
    while (used.has(ordinal)) ordinal++;
    const entry = { ordinal, x: 0, y: 0 };
    touchOrdinals.set(identifier, entry);
    return entry;
  };
  // Phases mirror TouchPhase::from_i32: 0 begin, 1 move, 2 end, 3 cancel.
  const forwardTouches = (e, phase, release) => {
    if (debugCameraOwnsInput()) return;
    const rect = canvas.getBoundingClientRect();
    for (const touch of e.changedTouches) {
      // A finger the page let go of (a blur) counts again once it is lifted.
      if (phase !== 0 && !touchOrdinals.has(touch.identifier)) continue;
      const entry = touchEntry(touch.identifier);
      const x = touch.clientX - rect.left;
      const y = touch.clientY - rect.top;
      // The first finger's drag is the mouse of a game that captures it.
      // Doubled: a screen is narrower than the room a mouse has.
      if (phase === 1 && entry.ordinal === 0 && gameOwnsCapturedMouse()) {
        ax += 2 * (x - entry.x);
        ay += 2 * (y - entry.y);
        functor_lang_mouse_move(Math.round(ax), Math.round(ay));
      }
      entry.x = x;
      entry.y = y;
      functor_lang_touch_event(phase, entry.ordinal, entry.x, entry.y);
      if (release) touchOrdinals.delete(touch.identifier);
    }
  };
  if (pageScrolls) {
    canvas.style.touchAction = "pan-y";
    canvas.style.overscrollBehavior = "auto";
  } else {
    canvas.addEventListener("touchstart", (e) => forwardTouches(e, 0, false));
    canvas.addEventListener("touchmove", (e) => forwardTouches(e, 1, false));
    canvas.addEventListener("touchend", (e) => forwardTouches(e, 2, true));
    canvas.addEventListener("touchcancel", (e) => forwardTouches(e, 3, true));
  }
  // The touch twin of releaseGameButtons: a contact whose touchend the
  // page never sees (tab switch, system gesture, incoming call) must
  // not stay held forever — sweep every active contact as CANCELLED
  // (the platform stole it) and free its ordinal.
  const releaseTouches = () => {
    for (const entry of touchOrdinals.values()) {
      functor_lang_touch_event(3, entry.ordinal, entry.x, entry.y);
    }
    touchOrdinals.clear();
  };
  window.addEventListener("blur", releaseTouches);
  window.addEventListener("pagehide", releaseTouches);
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) releaseTouches();
  });

  // Interactive game UI (docs/ui-interaction.md U3): while the pointer
  // is FREE (not look mode), its canvas position + primary button drive
  // the game's `Ui.*` widgets. CSS px — the runtime scales by the
  // device pixel ratio. Pointer lock engaging counts as leaving.
  let uiButtonDown = false;
  const uiPointer = (e) => {
    if (document.pointerLockElement === canvas) return;
    functor_lang_ui_pointer(e.offsetX, e.offsetY, uiButtonDown);
  };
  canvas.addEventListener("mousemove", uiPointer);
  canvas.addEventListener("mousedown", (e) => {
    // The game's presses too: a click quicker than a frame can be on a widget,
    // and one beside a text field takes the keyboard from it.
    if (e.button !== 0) return;
    uiButtonDown = true;
    uiPointer(e);
  });
  canvas.addEventListener("mouseup", (e) => {
    if (e.button !== 0) return;
    uiButtonDown = false;
    uiPointer(e);
  });
  canvas.addEventListener("mouseleave", () => {
    uiButtonDown = false;
    functor_lang_ui_pointer_leave();
  });
  document.addEventListener("pointerlockchange", () => {
    const captured = document.pointerLockElement === canvas;
    showCaptureHint(captured);
    if (captured) functor_lang_ui_pointer_leave();
    else {
      releaseGameButtons();
      debugHeld.clear();
    }
  });
};

// Keep live nodes when only text, styling or controlled text values change.
// Validate the entire shape first so a fallback never sees a partial patch.
function patchWebview(root, html) {
  if (!html || !root.firstChild) return false;
  const template = document.createElement("template");
  template.innerHTML = html;
  const pending = [[root, template.content]];
  const edits = [];
  while (pending.length) {
    const [live, next] = pending.pop();
    if (live.nodeName !== next.nodeName || live.childNodes.length !== next.childNodes.length)
      return false;
    if (live.nodeType === Node.TEXT_NODE) {
      if (live.data !== next.data) edits.push(() => { live.data = next.data; });
    } else if (live.nodeType === Node.ELEMENT_NODE) {
      // Other form controls and custom elements carry additional mutable state.
      if (!live.matches("div, span, p, h1, h2, h3, ul, ol, li, b, strong, em, button, label, style, input")
          || live.namespaceURI !== next.namespaceURI || live.hasAttribute("is")) return false;
      const input = live.localName === "input";
      if (input && (live.type !== "text" || !live.hasAttribute("data-fn-input") ||
          !next.hasAttribute("value"))) return false;
      if (live.attributes.length !== next.attributes.length) return false;
      for (const { name, value } of next.attributes) {
        if (!live.hasAttribute(name)) return false;
        if (live.getAttribute(name) === value) continue;
        if (name !== "class" && name !== "style" && !(input && name === "value")) return false;
        edits.push(() => live.setAttribute(name, value));
      }
      // An echo must not reset the caret or disturb an in-progress edit.
      if (input && live.value !== next.value) edits.push(() => { live.value = next.value; });
    } else if (live !== root) {
      return false;
    }
    for (let i = 0; i < live.childNodes.length; i++)
      pending.push([live.childNodes[i], next.childNodes[i]]);
  }
  for (const edit of edits) edit();
  return true;
}

// The webview overlay: poll the runtime's revision each frame and update
// the DOM only on change (the timeline-events pattern — no per-rAF
// string copies over the wasm boundary). The tree renders inside a
// SHADOW ROOT so the game's <style> can't leak onto the host chrome
// (mouselook button, scrubber) — the native blitz document is likewise
// isolated. Interactions route back by walking up from the event
// target to the nearest handler-stamped element, mirroring the native
// shell's bubble-chain walk (closest() stays within the shadow tree).
export const setupWebview = () => {
  const shadow = document.getElementById("webview").attachShadow({ mode: "open" });
  // Only handler-carrying elements take pointer input; empty overlay
  // space stays click-through to the canvas.
  const baseCss =
    "<style>[data-fn-click], [data-fn-input] { pointer-events: auto; }</style>";
  let lastGen = -1;
  const poll = () => {
    const gen = functor_lang_webview_gen();
    if (gen !== lastGen) {
      lastGen = gen;
      const html = functor_lang_webview_html();
      const markup = html ? baseCss + html : "";
      if (patchWebview(shadow, markup)) {
        requestAnimationFrame(poll);
        return;
      }
      // Focus survival across re-renders (the native slot-restore rule):
      // swapping innerHTML destroys the focused <input> mid-typing, so
      // remember its data-fn-input slot + selection and re-focus the
      // matching element in the new tree. Selection is restored only
      // when the value round-tripped unchanged; a transforming update
      // resets the caret to the end (the documented Ui.textInput
      // semantics).
      const active = shadow.activeElement;
      const focusSlot = active && active.getAttribute("data-fn-input");
      const focusState = focusSlot != null && {
        value: active.value,
        start: active.selectionStart,
        end: active.selectionEnd,
      };
      shadow.innerHTML = markup;
      if (focusSlot != null) {
        const el = shadow.querySelector(`[data-fn-input="${focusSlot}"]`);
        if (el) {
          el.focus();
          if (el.setSelectionRange) {
            if (el.value === focusState.value) {
              el.setSelectionRange(focusState.start, focusState.end);
            } else {
              el.setSelectionRange(el.value.length, el.value.length);
            }
          }
        }
      }
    }
    requestAnimationFrame(poll);
  };
  requestAnimationFrame(poll);
  shadow.addEventListener("click", (e) => {
    const el = e.target.closest("[data-fn-click]");
    if (el) functor_lang_webview_click(Number(el.getAttribute("data-fn-click")));
  });
  shadow.addEventListener("input", (e) => {
    const el = e.target.closest("[data-fn-input]");
    if (el) functor_lang_webview_input(Number(el.getAttribute("data-fn-input")), e.target.value);
  });
};

// What a same-origin host can ask this page.
export const setupHostSeams = () => {
  // For a same-origin host: the game's state, as `GET /state` has it.
  window.__state = () => JSON.parse(functor_lang_state());
  // For a same-origin host (the sandbox): what a click at this page's
  // `clientX`/`clientY` is on, and the .fun code that drew it.
  window.__pick = (clientX, clientY) => {
    const canvas = document.getElementById("canvas");
    const { left, top, width, height } = canvas.getBoundingClientRect();
    // In buffer pixels: under ?fixed-time a resize stretches the picture.
    return JSON.parse(functor_lang_pick_source(
      (clientX - left) * canvas.width / width,
      (clientY - top) * canvas.height / height,
      canvas.width,
      canvas.height
    ));
  };
};

// Say so once when a game reads the captured mouse but its host turned capture
// off. `why`: the setting that did, and how to undo it.
export const warnMissingMouseCapture = (mouseCapture, why) => {
  if (mouseCapture || window.__functorCursorPolicy === "visible") return;
  const poll = () => {
    if (functor_lang_is_running() && functor_lang_uses_captured_mouse_input()) {
      console.warn(`[functor-lang] captured mouse hooks are inert because ${why}`);
      return;
    }
    // Keep watching after the initial program loads: a hot reload can
    // add one of these hooks. The return above makes this warn once.
    setTimeout(poll, 250);
  };
  poll();
};

// Relay a changed paused-scene inspector trace to the hosting frame, which
// shows its live values in the editor. The runtime bumps a generation counter
// only when the trace CONTENT changes (on pause, or when the paused frame
// changes); poll it once per frame.
export const setupInspectorRelay = (targetOrigin) => {
  let lastTraceGen = -1;
  const poll = () => {
    const traceGen = functor_lang_inspector_trace_gen();
    if (traceGen !== lastTraceGen) {
      lastTraceGen = traceGen;
      try {
        const trace = JSON.parse(functor_lang_inspector_trace());
        window.parent.postMessage({ type: "functor-inspector-trace", trace }, targetOrigin);
      } catch (e) {
        // A malformed doc (shouldn't happen) must not kill the poll loop.
      }
    }
    requestAnimationFrame(poll);
  };
  requestAnimationFrame(poll);
};
