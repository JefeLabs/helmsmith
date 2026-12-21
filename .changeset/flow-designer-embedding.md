---
"@helmsmith/flow-designer": minor
---

What an embedding app needs. `singleFlow` shows one flow kept by its host, with no flows list, no import or export, no server buttons and no way into a subflow. `initialLayouts` and `onLayoutChange` keep canvas positions with the host instead of localStorage. `FlowPreview` draws a flow read-only, and the subflow inset now uses it. `LayoutMap` and `FlowLayout` are exported as types. The `npx` app passes none of these and is unchanged.
