// Partagé entre l'installation et le bouton du bouclier.
const MAX = 1000;
const lire = async () => (await chrome.storage.local.get({sites: []})).sites;

async function appliquer(sites) {
  const old = (await chrome.declarativeNetRequest.getDynamicRules()).map(r => r.id);
  await chrome.declarativeNetRequest.updateDynamicRules({
    removeRuleIds: old,
    addRules: sites.length ? [{
      id: 1, priority: MAX, action: {type: 'allowAllRequests'},
      condition: {requestDomains: sites, resourceTypes: ['main_frame']},
    }] : [],
  });
  const motif = d => /^[\d.]+$|^\[/.test(d) ? [`*://${d}/*`] : [`*://${d}/*`, `*://*.${d}/*`];
  const libres = sites.flatMap(motif);
  const exclus = (await (await fetch('exclus.json')).json()).flatMap(motif);
  const base = {runAt: 'document_start', allFrames: true, persistAcrossSessions: true};
  const web = ['http://*/*', 'https://*/*'];
  await chrome.scripting.unregisterContentScripts();
  await chrome.scripting.registerContentScripts([
    {...base, id: 'generique', matches: web, css: ['generique.css'], excludeMatches: [...libres, ...exclus]},
    {...base, id: 'site', matches: web, js: ['site.js'], ...(libres.length && {excludeMatches: libres})},
    {...base, id: 'youtube', matches: ['*://*.youtube.com/*', '*://*.youtube-nocookie.com/*'], js: ['youtube.js'], world: 'MAIN',
      ...(libres.length && {excludeMatches: libres})},
  ]);
}
