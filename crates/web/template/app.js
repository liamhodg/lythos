// Loads the module graph (Lythos swaps __lysImport when it exports one file). lythos-hook
(window.__lysImport || ((p) => import('./' + p)))('main.js').catch((e) => {
  const pre = document.createElement('pre');
  pre.style.cssText = 'position:fixed;inset:0;margin:0;padding:24px;overflow:auto;background:#fff;color:#b3301a;z-index:99;font:13px monospace;white-space:pre-wrap';
  pre.textContent = String((e && e.stack) || e);
  document.body.appendChild(pre);
  throw e;
});
