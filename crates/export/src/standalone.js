/**
 * @fileoverview Offline virtual filesystem & ES module loader (`standalone.js`).
 *
 * Injected by `lythos_export::html::standalone` immediately after the `#lys-files` base64 JSON
 * member table so an exported single-file `.html` deck resolves `fetch()`, `XMLHttpRequest`,
 * media URLs, and nested ES module imports (`window.__lysImport`) directly from memory with no
 * local HTTP server and no network access.
 */
(function () {
  var table = null;
  try { table = JSON.parse(document.getElementById('lys-files').textContent); } catch (e) { return; }
  var blobs = {};
  function bytes(b64) {
    var s = atob(b64), a = new Uint8Array(s.length);
    for (var i = 0; i < s.length; i++) a[i] = s.charCodeAt(i);
    return a;
  }
  function key(u) {
    var p = String(u).split('#')[0].split('?')[0].replace(/^\.\//, '');
    try { p = decodeURIComponent(p); } catch (e) {}
    if (/^[a-z][a-z0-9+.-]*:/i.test(p) || p.charAt(0) === '/') {
      var base = location.href.split('#')[0].split('?')[0];
      if (p.indexOf(base.slice(0, base.lastIndexOf('/') + 1)) === 0) p = p.slice(base.lastIndexOf('/') + 1);
    }
    return Object.prototype.hasOwnProperty.call(table, p) ? p : null;
  }
  function url(u) {
    var k = key(u);
    if (k === null) return null;
    if (!blobs[k]) {
      var body = bytes(table[k].b);
      // Only the playable Blob gets the scene hooks. Insert in reverse line
      // order so both offsets refer to the untouched script in the table.
      if (k === 'app.js' && table[k].hooks) {
        var lines = new TextDecoder().decode(body).split('\n');
        table[k].hooks.slice().reverse().forEach(function (hook) { lines.splice(hook[0], 0, hook[1]); });
        body = lines.join('\n');
      }
      // An embedded page of the deck's own names its files too.
      if (table[k].t === 'text/html') body = named(new TextDecoder().decode(body), k.slice(0, k.lastIndexOf('/') + 1));
      // The name stays on the end, so code that asks what kind of file this is can still tell.
      blobs[k] = URL.createObjectURL(new Blob([body], { type: table[k].t })) + '#' + encodeURI(k);
    }
    return blobs[k];
  }
  function named(page, dir) {
    return page.replace(/(\s(?:src|href|poster)\s*=\s*)(["'])([^"'<>]+)\2/g, function (m, pre, q, path) {
      var b = url(dir + path);
      return b ? pre + q + b + q : m;
    });
  }
  function styled(css) {
    return css.replace(/url\(\s*(["']?)([^"')]+)\1\s*\)/g, function (m, q, path) {
      var b = url(path.trim());
      return b ? 'url("' + b + '")' : m;
    });
  }
  window.__lysHasMember = function (path) { return key(path) !== null; };
  window.__lysResolve = function (u) { return url(u) || u; };
  var f = window.fetch;
  window.fetch = function (u, o) { var b = typeof u === 'string' ? url(u) : null; return f.call(window, b || u, o); };
  var open = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (m, u) { var b = url(u); if (b) arguments[1] = b; return open.apply(this, arguments); };
  function patch(proto, name) {
    var d = Object.getOwnPropertyDescriptor(proto, name);
    if (!d || !d.set) return;
    Object.defineProperty(proto, name, { configurable: true, get: d.get, set: function (v) { d.set.call(this, url(v) || v); } });
  }
  patch(HTMLImageElement.prototype, 'src');
  patch(HTMLScriptElement.prototype, 'src');
  patch(HTMLLinkElement.prototype, 'href');
  var sa = Element.prototype.setAttribute;
  Element.prototype.setAttribute = function (n, v) {
    if ((n === 'src' || n === 'href') && typeof v === 'string') { var b = url(v); if (b) v = b; }
    return sa.call(this, n, v);
  };
  // Slides are written into the page as markup, which passes by all of the above: whatever
  // appears, a picture, a background, a figure, an embedded page or a link, is pointed at its file.
  var XLINK = 'http://www.w3.org/1999/xlink'; // XML namespace URI, not a network address
  function point(el) {
    ['src', 'href', 'poster', 'data'].forEach(function (n) {
      var v = el.getAttribute(n), b = v && url(v);
      if (b) sa.call(el, n, b);
    });
    var x = el.getAttributeNS(XLINK, 'href'), bx = x && url(x);
    if (bx) el.setAttributeNS(XLINK, 'href', bx);
    var st = el.getAttribute('style');
    if (st && st.indexOf('url(') >= 0) {
      var s = styled(st);
      if (s !== st) sa.call(el, 'style', s);
    }
    if (el.localName === 'style' && el.textContent.indexOf('url(') >= 0) {
      var t = styled(el.textContent);
      if (t !== el.textContent) el.textContent = t;
    }
  }
  function sweep(node) {
    if (node.nodeType === 3) node = node.parentNode;
    if (!node || node.nodeType !== 1 || node.localName === 'script') return;
    point(node);
    Array.prototype.forEach.call(node.querySelectorAll('[src],[href],[poster],[data],[style],style,image,use'), point);
  }
  new MutationObserver(function (list) {
    list.forEach(function (m) {
      if (m.type === 'attributes') point(m.target);
      else Array.prototype.forEach.call(m.addedNodes, sweep);
    });
  }).observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ['src', 'href', 'xlink:href', 'poster', 'data', 'style'] });

  // A deck made of ES modules: each module is rewritten to import the blob URLs of the modules it
  // names, dependencies first, so the graph runs without a server. Imports must not form a cycle.
  window.__lysImport = function (path) {
    var made = {}, busy = {};
    function norm(dir, spec) {
      var out = (dir + spec).split('/'), parts = [];
      for (var i = 0; i < out.length; i++) {
        if (out[i] === '..') parts.pop(); else if (out[i] !== '.' && out[i] !== '') parts.push(out[i]);
      }
      return parts.join('/');
    }
    function load(p) {
      if (made[p]) return made[p];
      if (!Object.prototype.hasOwnProperty.call(table, p)) throw new Error('missing module ' + p);
      if (busy[p]) throw new Error('modules import each other in a loop at ' + p);
      busy[p] = true;
      var dir = p.slice(0, p.lastIndexOf('/') + 1);
      var src = new TextDecoder().decode(bytes(table[p].b));
      src = src.replace(/(\bfrom\s*|\bimport\s*\(?\s*)(['"])(\.{1,2}\/[^'"\n]+)\2/g, function (m, pre, q, spec) {
        return pre + q + load(norm(dir, spec)) + q;
      });
      busy[p] = false;
      return (made[p] = URL.createObjectURL(new Blob([src], { type: 'text/javascript' })));
    }
    return import(load(norm('', path)));
  };
})();
