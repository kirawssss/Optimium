# Optimium

Navigateur web léger pour Windows, écrit en Rust. L'interface est native (Direct2D), les pages sont affichées par WebView2, le moteur déjà présent dans Windows 11.

- Extensions Chrome non empaquetées, à déposer dans `donnees/extensions`
- Bloqueur de publicités intégré (EasyList, EasyPrivacy, Liste FR)
- Onglets détachables, historique, favoris, restauration des onglets
- Mise en veille des onglets inactifs
- Mises à jour automatiques
- Thème, couleur, moteur de recherche et autres réglages dans `donnees/reglages.json`

## Installer

Télécharger `Optimium.exe` depuis la [dernière version](https://github.com/kirawssss/Optimium/releases/latest) et le placer dans un dossier à lui : les données sont enregistrées à côté, dans `donnees`.

## Compiler

```
cargo build --release
```

## Limites connues

- Les extensions qui reposent sur `chrome.userScripts` (Tampermonkey) ou sur un panneau latéral ne fonctionnent pas complètement.
- Pour une extension, chaque onglet est vu comme une fenêtre séparée.
