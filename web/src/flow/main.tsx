// The flow page's start: the designer draws a right-click menu of its own, so the app's is not asked for;
// the page's theme, its stylesheets, then the page.
(window as unknown as { __helmsmithOwnMenu?: boolean }).__helmsmithOwnMenu = true;

import "@helmsmith/flow-designer/styles.css";
import "../styles.css";
import "./flow.css";
import { createRoot } from "react-dom/client";
import { type Bridge, FlowPage } from "./FlowPage";

const root = document.getElementById("root");
if (!root) throw new Error("the page has no #root");
const bridge = (window as unknown as { __SMITH_BRIDGE__?: Bridge }).__SMITH_BRIDGE__;
if (!bridge) throw new Error("the page has no bridge to the app");
createRoot(root).render(<FlowPage bridge={bridge} />);
