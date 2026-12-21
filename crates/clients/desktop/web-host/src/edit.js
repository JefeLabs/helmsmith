// What the app asks of a page: Undo and Redo from its Edit menu (and its keys), Copy and
// Select All from the page's right-click menu. The page decides. A `helmsmith-edit` event goes
// to the window first, its command in `detail`; a page with a history of its own cancels it
// for what it takes, and anything left is the text's own command, in the element with the
// keyboard.
Object.defineProperty(window, "__helmsmithEdit", {
  value: function (command) {
    var asked = new CustomEvent("helmsmith-edit", { cancelable: true, detail: command });
    if (window.dispatchEvent(asked)) document.execCommand(command);
  },
});

// The right-click menu is the app's: WebKit's own, which can send the selection out of the
// app, never opens, and the page asks for the app's where the click was. A page that draws a
// menu of its own sets `window.__helmsmithOwnMenu = true` as it starts, and is left to it. WebKit gives the page
// a right click only where the page is in front, so one on something of the app's own over
// the page never asks. Caught on the way down, so a page that stops the event cannot let
// WebKit's through.
window.addEventListener(
  "contextmenu",
  function (event) {
    if (window.__helmsmithOwnMenu === true) return;
    event.preventDefault();
    if (window.ipc) {
      window.ipc.postMessage(JSON.stringify({ kind: "menu", x: event.clientX, y: event.clientY }));
    }
  },
  true,
);
