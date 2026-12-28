// Resolve offline assets and module imports from the embedded #lys-files table.
(function () {
  var table = null;
  try { table = JSON.parse(document.getElementById('lys-files').textContent); } catch (e) { return; }
  var blobs = Object.create(null);
  function bytes(b64) {
    var s = atob(b64), a = new Uint8Array(s.length);
    for (var i = 0; i < s.length; i++) a[i] = s.charCodeAt(i);
    return a;
  }
  function norm(dir, spec) {
    var out = (dir + spec).split('/'), parts = [];
    for (var i = 0; i < out.length; i++) {
      if (out[i] === '..') parts.pop(); else if (out[i] !== '.' && out[i] !== '') parts.push(out[i]);
    }
    return parts.join('/');
  }
  function key(u, dir) {
    var p = String(u).split('#')[0].split('?')[0];
    if (!p || p.startsWith('//')) return null;
    if (/^[a-z][a-z0-9+.-]*:/i.test(p)) {
      var base = location.href.slice(0, location.href.lastIndexOf('/') + 1);
      if (!p.startsWith(base)) return null;
      p = p.slice(base.length);
      dir = '';
    }
    try { p = decodeURIComponent(p); } catch (e) {}
    p = norm(p.startsWith('/') ? '' : dir || '', p);
    return Object.prototype.hasOwnProperty.call(table, p) ? p : null;
  }
  function url(u, dir) {
    var k = key(u, dir);
    if (k === null) return null;
    if (!(k in blobs)) {
      var body = bytes(table[k].b);
      var folder = k.slice(0, k.lastIndexOf('/') + 1);
      // Stop recursive CSS imports and nested document cycles.
      blobs[k] = 'data:,';
      // Patch only the playback copy, in reverse order to preserve insertion offsets.
      if (k === 'app.js' && table[k].hooks) {
        var lines = new TextDecoder().decode(body).split('\n');
        table[k].hooks.slice().reverse().forEach(function (hook) { lines.splice(hook[0], 0, hook[1]); });
        body = lines.join('\n');
      }
      if (table[k].t === 'text/html') body = named(new TextDecoder().decode(body), folder);
      if (table[k].t === 'text/css') body = styled(new TextDecoder().decode(body), folder);
      // Preserve the filename so scripts can still detect the file type.
      blobs[k] = URL.createObjectURL(new Blob([body], { type: table[k].t })) + '#' + encodeURI(k);
    }
    var fragment = String(u).indexOf('#');
    return fragment < 0 ? blobs[k] : blobs[k].split('#')[0] + String(u).slice(fragment);
  }
  function named(page, dir) {
    return page.replace(/(\s(?:src|href|poster)\s*=\s*)(["'])([^"'<>]+)\2/g, function (m, pre, q, path) {
      var b = url(path, dir);
      return b ? pre + q + b + q : m;
    });
  }
  // Resolve every stylesheet against its own archive directory, including
  // imports. Blob URLs have no useful base directory of their own.
  function styled(css, dir) {
    return css.replace(/\/\*[\s\S]*?\*\/|(@import\s+)(["'])(.*?)\2|url\(\s*(?:(["'])(.*?)\4|([^"')]*))\s*\)|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'/gi,
      function (m, prefix, q, imported, quote, quoted, bare) {
        var path = imported ?? quoted ?? bare;
        if (path == null) return m;
        var b = url(path.trim(), dir);
        return b ? (prefix || '') + 'url("' + b + '")' : m;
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
  // Markup bypasses the request handlers, so rewrite URLs as elements appear.
  var XLINK = 'http://www.w3.org/1999/xlink'; // XML namespace URI, not a network address
  function point(el) {
    if (el.localName === 'link' && el.hasAttribute('data-lys-stylesheet')) {
      var sheet = el.getAttribute('data-lys-stylesheet');
      el.removeAttribute('data-lys-stylesheet');
      sa.call(el, 'href', url(sheet) || sheet);
    }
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
    Array.prototype.forEach.call(node.querySelectorAll('[src],[href],[poster],[data],[style],[data-lys-stylesheet],style,image,use'), point);
  }
  new MutationObserver(function (list) {
    list.forEach(function (m) {
      if (m.type === 'attributes') point(m.target);
      else Array.prototype.forEach.call(m.addedNodes, sweep);
    });
  }).observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ['src', 'href', 'xlink:href', 'poster', 'data', 'style'] });

  // Blob URLs require dependencies first. Cyclic imports are unsupported.
  window.__lysImport = function (path) {
    var made = {}, busy = {};
    function load(p) {
      if (made[p]) return made[p];
      if (!Object.prototype.hasOwnProperty.call(table, p)) throw new Error('missing module ' + p);
      if (busy[p]) throw new Error('modules import each other in a loop at ' + p);
      busy[p] = true;
      var dir = p.slice(0, p.lastIndexOf('/') + 1);
      var src = new TextDecoder().decode(bytes(table[p].b));
      // Consume comments and strings before looking for the next module reference.
      var tokens = /\/\/[^\r\n]*|\/\*[\s\S]*?\*\/|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'|`(?:\\[\s\S]|[^`\\])*`|(\bfrom\s*|\bimport\s*\(?\s*)(['"])(\.{1,2}\/[^'"\n]+)\2/g;
      src = src.replace(tokens, function (m, pre, q, spec) {
        return spec ? pre + q + load(norm(dir, spec)) + q : m;
      });
      busy[p] = false;
      return (made[p] = URL.createObjectURL(new Blob([src], { type: 'text/javascript' })));
    }
    return import(load(norm('', path)));
  };
})();
