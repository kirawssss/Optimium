(() => {
  let d = document, x = PX / devicePixelRatio, y = PY / devicePixelRatio, e;
  for (;;) {
    e = d.elementFromPoint(x, y);
    while (e?.shadowRoot) {
      const i = e.shadowRoot.elementFromPoint(x, y);
      if (!i || i === e) break;
      e = i;
    }
    if (!e) return 'auto';
    if (!/^I?FRAME$/i.test(e.tagName)) break;
    let n = null;
    try { n = e.contentDocument } catch {}
    if (!n) return '?';
    const r = e.getBoundingClientRect();
    x -= r.left + e.clientLeft;
    y -= r.top + e.clientTop;
    d = n;
  }
  const c = d.defaultView.getComputedStyle(e).cursor.split(',').pop().trim();
  return c === 'auto' && e.matches('textarea,input:not([type=button],[type=submit],[type=checkbox],[type=radio],[type=range],[type=file],[type=image],[type=reset],[type=color])') ? 'text' : c;
})()
