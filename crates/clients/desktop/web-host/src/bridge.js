// What a document page is given to speak to the app: one thing, that it is ready. It cannot
// be replaced, changed or taken away by the page. And what it says by itself: that it took the
// pointer or the keyboard, which the app does not see, so that its tab becomes the active one.
// Heard on the way down, so a page that stops the event cannot keep it from the app.
(function () {
  "use strict";
  var bridge = Object.freeze({
    ready: function () {
      window.ipc.postMessage('{"kind":"ready"}');
    },
  });
  Object.defineProperty(window, "__SMITH_BRIDGE__", {
    value: bridge,
    writable: false,
    configurable: false,
    enumerable: false,
  });
  var activated = function () {
    window.ipc.postMessage('{"kind":"activated"}');
  };
  window.addEventListener("pointerdown", activated, true);
  window.addEventListener("focusin", activated, true);
})();
