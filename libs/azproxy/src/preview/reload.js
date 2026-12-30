// The tab of `azproxy preview` asks which version the preview has now. A new one loads the page again. When the folder cannot be packed, a bar
// shows why, and the page stays the last one that worked.
(() => {
  const turn = document.currentScript.dataset.turn;
  let bar = null;
  const show = (trouble) => {
    if (!trouble) {
      if (bar) bar.remove();
      bar = null;
      return;
    }
    if (!bar) {
      bar = document.createElement("div");
      bar.setAttribute("role", "alert");
      bar.style.cssText = "position:fixed;left:0;right:0;bottom:0;z-index:2147483647;padding:12px 16px;background:#7a1010;color:#fff;font:14px/1.4 system-ui,sans-serif;white-space:pre-wrap;max-height:50vh;overflow:auto";
      document.body.append(bar);
    }
    if (bar.textContent !== trouble) bar.textContent = trouble;
  };
  const ask = async () => {
    try {
      const said = await (await fetch("/_azl/preview", { cache: "no-store" })).json();
      if (String(said.turn) !== turn) {
        location.reload();
        return;
      }
      show(said.trouble);
    } catch {
      show("azproxy preview does not answer. Start it again to go on.");
    }
    setTimeout(ask, 500);
  };
  ask();
})();
