// Undo and Redo, which the app's Edit menu (and its keys) ask of a page: the page decides.
// A `helmsmith-edit` event goes to the window first, its command in `detail`; a page with a
// history of its own cancels it for what it takes, and anything left is the text's own
// command, in the element with the keyboard.
Object.defineProperty(window, "__helmsmithEdit", {
  value: function (command) {
    var asked = new CustomEvent("helmsmith-edit", { cancelable: true, detail: command });
    if (window.dispatchEvent(asked)) document.execCommand(command);
  },
});
