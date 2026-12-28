// Point an iframe at a player page. An iframe that already shows one is put back
// in the page first: navigating it in place would add a step to the browser's
// history, so Back would go to the previous player instead of the previous page.
export const openFrame = (iframe: HTMLIFrameElement, src: string): void => {
  const parent = iframe.hasAttribute("src") ? iframe.parentNode : null;
  if (!parent) {
    iframe.src = src;
    return;
  }
  const next = iframe.nextSibling;
  const focused = document.activeElement === iframe; // removal drops it
  iframe.remove();
  iframe.src = src;
  parent.insertBefore(iframe, next);
  if (focused) iframe.focus();
};
