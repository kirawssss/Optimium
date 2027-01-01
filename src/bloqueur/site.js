// Masque les emplacements publicitaires propres au site visité.
(async () => {
  const h = location.hostname.split('.');
  const noms = h.slice(0, -1).flatMap((_, i) => {
    const p = h.slice(i);
    return [p.join('.'), ...[1, 2].filter(n => p.length > n).map(n => p.slice(0, -n).join('.') + '.*')];
  });
  const code = s => { let x = 5381; for (const c of s) x = (Math.imul(x, 33) ^ c.charCodeAt(0)) >>> 0; return x % 256; };
  const sel = new Set();
  const parts = new Map(noms.map(n => [code(n), null]));
  await Promise.all([...parts.keys()].map(async k => {
    const t = await (await fetch(chrome.runtime.getURL(`sites/${k}.json`))).json();
    for (const n of noms) for (const s of t[n] || []) sel.add(s);
  }));
  if (!sel.size) return;
  const css = new CSSStyleSheet();
  css.replaceSync([...sel].map(s => s + '{display:none!important}').join('\n'));
  document.adoptedStyleSheets.push(css);
})().catch(() => {});
