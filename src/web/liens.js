// Ouvrir des liens au clavier : une étiquette par élément visible, puis ses lettres.
// Injecté seulement quand le mode est actif ; il reste en place jusqu'à `off`, et rien ne demeure ensuite.
(() => {
  if (window.__op_liens) return window.__op_liens.on();
  const ALPHABET = 'fjdkslaghrueiwoncmv';
  const WHAT = 'a[href],button,input:not([type=hidden]),select,textarea,summary,[contenteditable=""],[contenteditable=true],[onclick],' +
    '[role=button],[role=link],[role=tab],[role=menuitem],[role=checkbox],[role=option],[role=switch],[role=radio],[role=combobox]';
  const host = document.createElement('div'), root = host.attachShadow({ mode: 'closed' }), css = new CSSStyleSheet();
  css.replaceSync(':host{all:initial!important;position:fixed!important;inset:0!important;width:auto!important;height:auto!important;border:0!important;' +
    'background:none!important;overflow:visible!important;pointer-events:none!important;z-index:2147483647!important}' +
    'b{position:absolute;font:600 12px/16px "Segoe UI",sans-serif;padding:0 5px;border-radius:5px;background:#ffd75e;color:#1b1500;box-shadow:0 1px 3px #0008;text-transform:uppercase}' +
    'i{font-style:normal;opacity:.4}:host([hidden]) b{display:none!important}');
  root.adoptedStyleSheets = [css];

  // `tags` garde l'étiquette de chaque élément : elle ne change pas pendant qu'on la lit.
  let tags = new Map(), size = 1, typed = '', field = null, shown = document.hasFocus();
  let timer = 0, due = 0, cost = 0, layers = -1, page = location.href;

  const top = (x, y) => { let e = document.elementFromPoint(x, y); while (e?.shadowRoot) { const i = e.shadowRoot.elementFromPoint(x, y); if (!i || i === e) break; e = i; } return e; };
  const inside = (e, o) => { for (; e; e = e.parentNode || e.host) if (e === o) return true; return false; };
  const active = () => { let e = document.activeElement; while (e?.shadowRoot?.activeElement) e = e.shadowRoot.activeElement; return e; };
  const writes = e => !!e?.matches && (e.isContentEditable || e.matches('textarea,select') ||
    e.matches('input') && !/^(button|submit|reset|checkbox|radio|image|file|color)$/.test(e.type));

  const look = (from, seen, found) => {
    for (const e of from.querySelectorAll('*')) {
      if (e.shadowRoot) look(e.shadowRoot, seen, found);
      if (!e.matches(WHAT) || e.disabled || e.getAttribute('aria-disabled') === 'true') continue;
      for (const r of e.getClientRects()) {
        const l = Math.max(r.left, 0), t = Math.max(r.top, 0), x = Math.min(r.right, innerWidth), y = Math.min(r.bottom, innerHeight);
        if (x - l < 4 || y - t < 4) continue;
        // Un élément caché par un autre ne compte pas.
        if (![[(l + x) / 2, (t + y) / 2], [l + 3, t + 3]].some(p => { const h = top(...p); return h && (inside(h, e) || inside(e, h)); })) continue;
        const key = Math.round(l / 6) + ':' + Math.round(t / 6);
        if (!seen.has(key)) { seen.add(key); found.push({ e, l, t }); }
        break;
      }
    }
  };
  const code = n => { let c = ''; for (let i = 0; i < size; i++) { c = ALPHABET[n % ALPHABET.length] + c; n = Math.floor(n / ALPHABET.length); } return c; };
  const raise = () => {
    if (!host.isConnected) document.documentElement.append(host);
    // Au-dessus même des fenêtres modales de la page, y compris celles ouvertes après nous.
    try { host.popover = 'manual'; if (host.matches(':popover-open')) host.hidePopover(); host.showPopover(); } catch {}
  };
  const paint = () => {
    for (const g of tags.values()) {
      g.tag.style.display = g.code.startsWith(typed) ? '' : 'none';
      if (g.typed === typed) continue;
      g.typed = typed;
      const done = document.createElement('i');
      done.textContent = typed;
      g.tag.replaceChildren(done, g.code.slice(typed.length));
    }
  };
  const scan = () => {
    timer = 0;
    // Jamais pendant une saisie : les lettres visées doivent rester les mêmes.
    if (!shown || field || typed) return;
    const t0 = performance.now(), found = [];
    look(document, new Set(), found);
    found.sort((a, b) => Math.round((a.t - b.t) / 12) || a.l - b.l);
    if (page !== location.href) { page = location.href; tags.forEach(g => g.tag.remove()); tags.clear(); size = 1; }
    if (ALPHABET.length ** size < found.length) {
      while (ALPHABET.length ** size < found.length) size++;
      tags.forEach(g => g.tag.remove());
      tags.clear();
    }
    const kept = new Map();
    for (const f of found) if (tags.has(f.e)) kept.set(f.e, tags.get(f.e));
    for (const [e, g] of tags) if (!kept.has(e)) g.tag.remove();
    const used = new Set([...kept.values()].map(g => g.code));
    let n = 0;
    for (const f of found) {
      let g = kept.get(f.e);
      if (!g) {
        let c;
        do c = code(n++); while (used.has(c));
        g = { code: c, tag: document.createElement('b'), typed: '' };
        g.tag.textContent = c;
        kept.set(f.e, g);
        root.append(g.tag);
      }
      g.tag.style.left = Math.min(f.l, innerWidth - 30) + 'px';
      g.tag.style.top = Math.min(Math.max(f.t - 4, 0), innerHeight - 18) + 'px';
    }
    tags = kept;
    const now = document.querySelectorAll('dialog:modal,:popover-open').length + (document.fullscreenElement ? 1000 : 0);
    if (!host.isConnected || now !== layers) {
      raise();
      layers = document.querySelectorAll('dialog:modal,:popover-open').length + (document.fullscreenElement ? 1000 : 0);
    }
    paint();
    host.hidden = false;
    cost = performance.now() - t0;
  };
  // Une page très animée ne prend qu'une petite part du temps : plus le repérage est long, plus il est rare.
  const soon = (ms, light) => {
    if (!shown || field) return;
    const at = performance.now() + (light ? Math.max(ms, cost * 10) : ms);
    if (timer && due <= at) return;
    clearTimeout(timer);
    due = at;
    timer = setTimeout(scan, at - performance.now());
  };
  const calm = ms => { clearTimeout(timer); timer = 0; soon(ms); };
  const pause = () => { typed = ''; host.hidden = true; clearTimeout(timer); timer = 0; };
  // Dans un champ choisi par l'utilisateur, les lettres vont au champ ; les étiquettes reviennent en le quittant.
  const settle = () => setTimeout(() => {
    const e = active();
    if (writes(e)) { field = e; pause(); } else if (field) { field = null; soon(0); }
  });

  const open = (e, apart) => {
    const link = e.closest?.('a[href]');
    if (apart && link && /^(https?|file):/.test(link.href)) return void window.open(link.href, '_blank', 'noopener');
    e.focus({ preventScroll: true });
    const r = e.getBoundingClientRect();
    const o = { bubbles: true, cancelable: true, composed: true, view: window, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 };
    for (const n of ['pointerdown', 'mousedown', 'pointerup', 'mouseup']) e.dispatchEvent(new (n[0] === 'p' ? PointerEvent : MouseEvent)(n, o));
    e.click();
    if (writes(e)) { e.focus({ preventScroll: true }); settle(); }
  };

  const eaten = new Set();
  const eat = e => { eaten.add(e.code); e.preventDefault(); e.stopImmediatePropagation(); };
  const key = e => {
    if (!e.isTrusted || e.isComposing || e.ctrlKey || e.altKey || e.metaKey) return;
    if (field) {
      if (e.key === 'Escape') { eat(e); const f = field; field = null; f.blur(); soon(0); }
      // Une recherche validée est finie ; dans un texte long, Entrée va juste à la ligne.
      else if (e.key === 'Enter' && field.matches('input,select')) setTimeout(() => { field = null; soon(150); });
      else if (e.key === 'Tab') settle();
      return;
    }
    if (e.key === 'Tab') settle();
    if (e.key === 'Backspace' || e.key === 'Escape' && typed) {
      eat(e);
      typed = e.key === 'Escape' ? '' : typed.slice(0, -1);
      paint();
      if (!typed) soon(200);
      return;
    }
    // Un clavier non latin garde les mêmes touches.
    const k = /^[a-z]$/i.test(e.key) ? e.key.toLowerCase() : e.key.length === 1 && e.key > '\x7f' && /^Key[A-Z]$/.test(e.code) ? e.code[3].toLowerCase() : '';
    // Flèches, Espace, Entrée, Échap : la page défile et réagit comme d'habitude.
    if (!k) return;
    eat(e);
    if (e.repeat || host.hidden || ![...tags.values()].some(g => g.code.startsWith(typed + k))) return;
    typed += k;
    const hit = typed.length === size && [...tags].find(([, g]) => g.code === typed);
    if (!hit) return paint();
    typed = '';
    paint();
    if (hit[0].isConnected) open(hit[0], e.shiftKey);
    // Le menu ou la page qui vient de s'ouvrir reçoit ses étiquettes tout de suite, puis une fois en place.
    soon(40);
    setTimeout(() => soon(0), 350);
  };
  const quiet = e => { if (e.isTrusted && eaten.has(e.code)) { e.preventDefault(); e.stopImmediatePropagation(); if (e.type === 'keyup') eaten.delete(e.code); } };
  const scrolled = e => {
    if (e.type === 'scroll' && e.target !== document) return soon(150, true);
    if (!typed) host.hidden = true;
    calm(90);
  };
  const on = [['keydown', key], ['keypress', quiet], ['keyup', quiet], ['mousedown', e => { if (e.isTrusted) settle(); }],
    ['scroll', scrolled], ['resize', scrolled], ['transitionend', () => soon(60, true)], ['load', () => soon(60, true)],
    ['focusout', () => { if (field) settle(); }],
    ['focus', e => { if (e.target === window) { shown = true; soon(0); } }],
    // Le clavier peut quitter la page et y revenir aussitôt : on ne cache que s'il est vraiment parti.
    ['blur', e => { if (e.target === window) setTimeout(() => { if (!document.hasFocus()) { shown = false; pause(); } }, 80); }]];
  for (const [n, f] of on) addEventListener(n, f, { capture: true, passive: n === 'scroll' });
  const watch = new MutationObserver(() => soon(250, true));
  watch.observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'style', 'hidden', 'open', 'href', 'disabled', 'aria-expanded', 'aria-hidden'] });

  window.__op_liens = {
    on() { if (document.hasFocus()) { shown = true; soon(0); } return tags.size; },
    off() {
      clearTimeout(timer);
      shown = false;
      watch.disconnect();
      for (const [n, f] of on) removeEventListener(n, f, true);
      host.remove();
      delete window.__op_liens;
    },
  };
  if (document.activeElement?.tagName === 'IFRAME') document.activeElement.blur();
  scan();
  return tags.size;
})()
