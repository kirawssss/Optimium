// Ne sert qu'à l'installation et aux mises à jour : ensuite, aucun processus ne reste actif.
importScripts('commun.js');
chrome.runtime.onInstalled.addListener(() => lire().then(appliquer));
