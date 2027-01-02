// Ouvrir un lien au clavier : une étiquette par élément visible, puis ses lettres.
// Injecté à la demande seulement ; rien ne reste dans la page ensuite.
(() => {
  if (window.__op_liens) return window.__op_liens();
  const ALPHABET = 'fjdkslaghrueiwoncmv';
  const WHAT = 'a[href],button,input:not([type=hidden]),select,textarea,summary,[contenteditable=""],[contenteditable=true],[onclick],' +
    '[role=button],[role=link],[role=tab],[role=menuitem],[role=checkbox],[role=option],[role=switch],[role=radio],[role=combobox]';
  const found = [], seen = new Set();
  const top = (x, y) => { let e = document.elementFromPoint(x, y); while (e?.shadowRoot) { const i = e.shadowRoot.elementFromPoint(x, y); if (!i || i === e) break; e = i; } return e; };
  const inside = (e, o) => { for (; e; e = e.parentNode || e.host) if (e === o) return true; return false; };
  const look = root => {
    for (const e of root.querySelectorAll('*')) {
      if (e.shadowRoot) look(e.shadowRoot);
      if (!e.matches(WHAT) || e.disabled || e.getAttribute('aria-disabled') === 'true') continue;
      for (const r of e.getClientRects()) {
        const l = Math.max(r.left, 0), t = Math.max(r.top, 0), x = Math.min(r.right, innerWidth), y = Math.min(r.bottom, innerHeight);
        if (x - l < 4 || y - t < 4) continue;
        // Un élément caché par un autre ne compte pas.
        const at = [[(l + x) / 2, (t + y) / 2], [l + 3, t + 3]].map(p => top(...p)).find(h => h && (inside(h, e) || inside(e, h)));
        if (!at) continue;
        const key = Math.round(l / 6) + ':' + Math.round(t / 6);
        if (!seen.has(key)) { seen.add(key); found.push({ e, l, t }); }
        break;
      }
    }
  };
  look(document);
  if (!found.length) return 0;
  found.sort((a, b) => Math.round((a.t - b.t) / 12) || a.l - b.l);
  let size = 1;
  while (ALPHABET.length ** size < found.length) size++;
  const host = document.createElement('div'), root = host.attachShadow({ mode: 'closed' }), css = new CSSStyleSheet();
  css.replaceSync(':host{all:initial!important;position:fixed!important;inset:0!important;width:auto!important;height:auto!important;border:0!important;' +
    'background:none!important;overflow:visible!important;pointer-events:none!important;z-index:2147483647!important}' +
    'b{position:absolute;font:600 12px/16px "Segoe UI",sans-serif;padding:0 5px;border-radius:5px;background:#ffd75e;color:#1b1500;box-shadow:0 1px 3px #0008;text-transform:uppercase}' +
    'i{font-style:normal;opacity:.4}');
  root.adoptedStyleSheets = [css];
  found.forEach((f, n) => {
    f.code = '';
    for (let i = 0; i < size; i++) { f.code = ALPHABET[n % ALPHABET.length] + f.code; n = Math.floor(n / ALPHABET.length); }
    f.tag = document.createElement('b');
    f.tag.textContent = f.code;
    f.tag.style.left = Math.min(f.l, innerWidth - 30) + 'px';
    f.tag.style.top = Math.min(Math.max(f.t - 4, 0), innerHeight - 18) + 'px';
    root.append(f.tag);
  });
  document.documentElement.append(host);
  // Au-dessus même des fenêtres modales de la page.
  try { host.popover = 'manual'; host.showPopover(); } catch {}
  if (document.activeElement?.tagName === 'IFRAME') document.activeElement.blur();
  let typed = '';
  const stop = e => { e.preventDefault(); e.stopImmediatePropagation(); };
  const end = () => {
    delete window.__op_liens;
    host.remove();
    for (const [n, f] of on) removeEventListener(n, f, true);
  };
  const open = (e, apart) => {
    const link = e.closest?.('a[href]');
    if (apart && link && /^(https?|file):/.test(link.href)) return void window.open(link.href, '_blank', 'noopener');
    const text = e.matches('textarea,select,[contenteditable=""],[contenteditable=true]') ||
      e.matches('input') && !/^(button|submit|reset|checkbox|radio|image|file|color)$/.test(e.type);
    e.focus({ preventScroll: true });
    const r = e.getBoundingClientRect();
    const o = { bubbles: true, cancelable: true, composed: true, view: window, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 };
    for (const n of ['pointerdown', 'mousedown', 'pointerup', 'mouseup']) e.dispatchEvent(new (n[0] === 'p' ? PointerEvent : MouseEvent)(n, o));
    e.click();
    if (text) e.focus({ preventScroll: true });
  };
  const key = e => {
    if (!e.isTrusted || e.key === 'Shift') return;
    if (e.ctrlKey || e.altKey || e.metaKey) return end();
    stop(e);
    if (e.key === 'Escape') return end();
    if (e.key === 'Backspace') typed = typed.slice(0, -1);
    else {
      // Un clavier non latin garde les mêmes touches.
      const k = /^[a-z]$/i.test(e.key) ? e.key.toLowerCase() : /^Key[A-Z]$/.test(e.code) ? e.code[3].toLowerCase() : '';
      if (!k || !found.some(f => f.code.startsWith(typed + k))) return;
      typed += k;
    }
    for (const f of found) {
      const yes = f.code.startsWith(typed);
      f.tag.style.display = yes ? '' : 'none';
      const done = document.createElement('i');
      done.textContent = typed;
      f.tag.replaceChildren(done, f.code.slice(typed.length));
    }
    const hit = typed.length === size && found.find(f => f.code === typed);
    if (hit) { const apart = e.shiftKey; end(); open(hit.e, apart); }
  };
  const quiet = e => { if (e.isTrusted) stop(e); };
  const on = [['keydown', key], ['keypress', quiet], ['keyup', e => { if (e.key !== 'Shift') quiet(e); }], ['mousedown', e => e.isTrusted && end()],
    ['wheel', end], ['scroll', end], ['resize', end], 
    // Le clavier peut quitter la page et y revenir aussitôt : on ne ferme que s'il est vraiment parti.
    ['blur', e => e.target === window && setTimeout(() => window.__op_liens === end && !document.hasFocus() && end(), 80)]];
  for (const [n, f] of on) addEventListener(n, f, true);
  window.__op_liens = end;
  return found.length;
})()
