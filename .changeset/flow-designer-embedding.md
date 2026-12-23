---
"@helmsmith/flow-designer": minor
---

What an embedding app needs. `singleFlow` shows one flow kept by its host, with no flows list, no import or export, no server buttons and no way into a subflow. `initialLayouts` and `onLayoutChange` keep canvas positions with the host instead of localStorage. `FlowPreview` draws a flow read-only, and the subflow inset now uses it. `LayoutMap` and `FlowLayout` are exported as types. The `npx` app passes none of these and is unchanged. The library build now leaves React's compiler runtime to the host's React (`react/compiler-runtime`): before, it bundled a copy that required `react` as it ran, which no browser host could give, so React 19 is now the peer.
