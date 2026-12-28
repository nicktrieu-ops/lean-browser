(() => {
  if (window !== top) return;
  const done = new Set([location.origin]);
  let timer;
  const connect = (link) => {
    if (!/^https?:$/.test(link.protocol) || done.has(link.origin) || done.size > 50) return;
    done.add(link.origin);
    const hint = document.createElement("link");
    hint.rel = "preconnect";
    hint.href = link.origin;
    document.head?.append(hint);
  };
  const linkOf = (e) => e.isTrusted && e.composedPath().find((el) => el.localName === "a" && el.href);
  addEventListener("pointerover", (e) => {
    clearTimeout(timer);
    const link = e.pointerType === "mouse" && linkOf(e);
    // Not for links that the pointer only passes.
    if (link) timer = setTimeout(connect, 65, link);
  }, { capture: true, passive: true });
  addEventListener("pointerdown", (e) => {
    const link = linkOf(e);
    if (link) connect(link);
  }, { capture: true, passive: true });
})();
