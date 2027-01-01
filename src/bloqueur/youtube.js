// Retire les annonces de la description de la vidéo avant que le lecteur ne la lise.
(() => {
  const CLES = ['adPlacements', 'adSlots', 'playerAds', 'adBreakHeartbeatParams'];
  const nettoie = o => {
    if (o && typeof o === 'object') {
      for (const k of CLES) if (k in o) delete o[k];
      if (o.playerResponse) nettoie(o.playerResponse);
      if (Array.isArray(o)) for (const x of o) if (x?.playerResponse) nettoie(x.playerResponse);
    }
    return o;
  };
  const parse = JSON.parse;
  JSON.parse = function (...a) { return nettoie(parse.apply(this, a)); };
  const json = Response.prototype.json;
  Response.prototype.json = function () { return json.call(this).then(nettoie); };
  let v;
  Object.defineProperty(window, 'ytInitialPlayerResponse', {
    configurable: true, get: () => v, set: x => { v = nettoie(x); },
  });
})();
