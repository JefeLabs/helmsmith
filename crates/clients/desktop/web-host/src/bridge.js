// What a document page is given to speak to the app: one thing, that it is ready. It cannot
// be replaced, changed or taken away by the page.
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
})();
