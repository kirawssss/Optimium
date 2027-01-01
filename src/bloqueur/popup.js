(async () => {
  const $ = id => document.getElementById(id);
  const q = new URLSearchParams(location.search), accent = q.get('accent');
  const [aucun, bloque, coupe, regles] = (q.get('t') ||
    'No site open\nAds and trackers blocked\nBlocker off on this site\nRules applied on this page:').split('\n');
  if (q.get('lang')) document.documentElement.lang = q.get('lang');
  if (/^[0-9a-f]{6}$/i.test(accent)) document.documentElement.style.setProperty('--accent', '#' + accent);
  const [tab] = await chrome.tabs.query({active: true, currentWindow: true});
  const web = /^https?:/.test(tab?.url || '');
  const site = web ? new URL(tab.url).hostname.replace(/^www\./, '') : '';
  const couvre = d => site === d || site.endsWith('.' + d);
  let sites = await lire();
  const montre = () => {
    const on = web && !sites.some(couvre);
    $('actif').checked = on;
    $('actif').disabled = !web;
    $('site').textContent = site || aucun;
    $('etat').textContent = !web ? '' : on ? bloque : coupe;
  };
  montre();
  $('actif').onchange = async e => {
    sites = e.target.checked ? sites.filter(d => !couvre(d)) : [...sites, site];
    montre();
    await chrome.storage.local.set({sites});
    await appliquer(sites);
    chrome.tabs.reload(tab.id);
  };
  if (web) {
    const r = await chrome.declarativeNetRequest.getMatchedRules({tabId: tab.id}).catch(() => null);
    const n = r?.rulesMatchedInfo.filter(x => x.rule.rulesetId === 'listes').length;
    if (n !== undefined) $('compte').textContent = `${regles} ${n}`;
  }
})();
