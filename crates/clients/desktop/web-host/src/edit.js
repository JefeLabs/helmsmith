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
// app, never opens.
// Caught on the way down, so a page that stops the event cannot let WebKit's through.
window.addEventListener(
  "contextmenu",
  function (event) {
    event.preventDefault();
  },
  true,
);
