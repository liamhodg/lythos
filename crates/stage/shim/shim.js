/**
 * @fileoverview Lythos editor-only stage bridge (`/__lys/shim.js`).
 *
 * Injected dynamically by `lythos-stage`'s `lys://` scheme handler into `index.html`; never saved
 * into user `.lys` archives.
 *
 * @namespace window.__lysShim
 *
 * Bidirectional Protocol:
 * - Rust -> JS: `window.__lysShim.recv(msg)` dispatched via CEF `execute_java_script` for ops such
 *   as `goto`, `time`, `play`, `block.set`, `card.set`, `stage.set`, `edit.*`, `exec`, `tex.render`,
 *   `cam.sample`, `cam.get`, `cam.preview`, `cam.frame`, `label.pick`, `label.offset`, and `settle`.
 * - JS -> Rust: `POST /__lys/msg` intercepted by the `lys://` scheme handler to report `ready`,
 *   `rects`, `time`, `nav`, `text.input`, `sel.state`, `edit.*`, `tex.result`, `cam.*`, `settled`,
 *   and runtime `error` events.
 */
(function () {
  if (window.__lysShim) return;
  var qs = new URLSearchParams(location.search);
  var role = qs.get('role') || 'live';
  var pageId = +(qs.get('p') || 0);
  var last = { rects: '', time: '', nav: -1 };
  var ready = false;

  // XMLHttpRequest, not fetch: Chromium hands a custom-scheme handler an XHR body as bytes, but a
  // fetch body as a data pipe the handler cannot read.
  function post(m) {
    m.page = pageId;
    try {
      var x = new XMLHttpRequest();
      x.open('POST', '/__lys/msg', true);
      x.send(JSON.stringify(m));
    } catch (e) {}
  }

  window.addEventListener('error', function (e) {
    post({ op: 'error', message: String(e.message), source: String(e.filename || ''), line: e.lineno | 0 });
  });
  window.addEventListener('unhandledrejection', function (e) {
    post({ op: 'error', message: String((e.reason && e.reason.message) || e.reason), source: '', line: 0 });
  });

  /* Fullscreen belongs to the host: the deck's own button and F key ask for it, the host makes the
     window fullscreen and says so with fs.state. */
  var fsOn = false;
  try {
    Element.prototype.requestFullscreen = function () { post({ op: 'fullscreen', on: true }); return Promise.resolve(); };
    document.exitFullscreen = function () { post({ op: 'fullscreen', on: false }); return Promise.resolve(); };
    Object.defineProperty(document, 'fullscreenElement', { get: function () { return fsOn ? document.documentElement : null; }, configurable: true });
  } catch (e) {}

  /* Slide Show > Options: the deck's controls and progress bar, and whether a click advances.
     A click on the stage or on the deck's own buttons advances only while a show is running
     (`click: true`); editing never advances, whatever the pointer does. */
  var clicksOn = false;
  ['click', 'dblclick', 'auxclick', 'mouseup', 'pointerup'].forEach(function (t) {
    window.addEventListener(t, function (e) {
      if (clicksOn || role !== 'live') return;
      var el = e.target && e.target.closest ? e.target : null;
      var deckClick = !el || el.tagName === 'CANVAS' || el === document.body || el === document.documentElement || !!el.closest('#ctl');
      if (deckClick && (t === 'click' || t === 'dblclick' || t === 'auxclick')) { e.stopImmediatePropagation(); e.preventDefault(); }
    }, true);
  });
  function deckUi(m) {
    var ctl = document.getElementById('ctl'), prog = document.getElementById('prog');
    if (ctl) ctl.style.display = m.controls === false ? 'none' : '';
    if (prog && prog.parentNode) prog.parentNode.style.display = m.progress === false ? 'none' : '';
    clicksOn = m.click === true;
    document.documentElement.classList.toggle('lys-show', m.show === true);
  }

  /* Label ids before the deck carries lythos.js: the engine reports every string it looks up
     (window.__SEEN), and a label's id is "<n>:<original text>". */
  var seen = [], sealed = false, byShot = {}, drawnSent = '', drawnAt = 0;
  // After the labels have their ids the list stops growing (plots look strings up every frame);
  // `drawn` keeps what the current shot is showing, for the editor of plot and label text.
  function record(s) {
    var f = window.__film, k = f ? f.cur : -1;
    (byShot[k] = byShot[k] || {})[s] = 1;
  }
  window.__SEEN = { add: function (s) { if (!sealed) seen.push(s); record(s); } };
  // The deck's own runtime (lythos.js) replaces window.__SEEN when it loads: keep listening.
  function hookSeen() {
    var o = window.__SEEN;
    if (o && !o.__hooked) {
      var add = o.add;
      o.add = function (s) { record(s); return add.call(o, s); };
      o.__hooked = true;
    }
  }

  function assignIds(L) {
    var T = window.__TEXT || {}, counts = {}, j = 0;
    var tr = function (s) { return Object.prototype.hasOwnProperty.call(T, s) ? T[s] : s; };
    L.labels.forEach(function (l) {
      var orig = null;
      for (var k = j; k < seen.length; k++) {
        var t = tr(seen[k]);
        if ((t.indexOf('<') >= 0 ? l.el.innerHTML : l.el.textContent) === t) { orig = seen[k]; j = k + 1; break; }
      }
      if (orig === null) orig = l.el.textContent;
      var n = counts[orig] || 0;
      counts[orig] = n + 1;
      l.__orig = orig;
      l.__id = n + ':' + orig;
    });
  }

  function film() { return window.__film; }
  function lys() { return window.__lys; }

  function box(el) {
    var r = el.getBoundingClientRect();
    return { x: r.left, y: r.top, w: r.width, h: r.height };
  }

  function shotList() {
    var L = lys();
    if (!L || !L.shots) return [];
    var card = -1;
    return L.shots.map(function (s, i) {
      if (!s.same) card++;
      return {
        key: s.key,
        same: !!s.same,
        card: card,
        show: (s.show || []).slice(),
        poster: s.poster != null ? s.poster : 7,
        tMax: s.tMax == null ? null : s.tMax,
        still: !!(L.STILL && L.STILL.indexOf(s.key) >= 0),
        inset: s.inset || null
      };
    });
  }

  function sendReady() {
    var L = lys();
    if (L && L.labels && L.labels.length && L.labels[0].__id === undefined) assignIds(L);
    sealed = true;
    var fonts = [];
    try { document.fonts.forEach(function (f) { if (fonts.indexOf(f.family) < 0) fonts.push(f.family); }); } catch (e) {}
    post({
      op: 'ready',
      level: L ? 2 : 1,
      shots: shotList(),
      labels: L && L.labels ? L.labels.map(function (l) {
        return { id: l.__id || '', text: l.__orig || '', cls: l.el.className.replace(/^lbl\s*/, ''), on: (l.on || []).slice(), delay: l.delay || 0, added: !!l.__added };
      }) : [],
      groups: L && L.groups ? L.groups.map(function (g) { return g.userData && g.userData.name; }) : [],
      insets: [],
      fonts: fonts
    });
  }

  function currentCard() {
    var on = document.querySelectorAll('.card.on:not(.free)');
    return on.length ? on[0] : document.querySelector('.card.on');
  }

  function collectRects() {
    var f = film();
    var card = currentCard();
    var out = { op: 'rects', shot: f ? f.cur : 0, card: null, blocks: [], labels: [], inset: null, ctl: [] };
    if (card) {
      out.card = { slide: +card.dataset.s, rect: box(card) };
      // The card's flow blocks, then its freely placed ones, which sit in a second section on top.
      var secs = Array.prototype.slice.call(document.querySelectorAll('.card.on[data-s="' + card.dataset.s + '"]'));
      if (secs.indexOf(card) < 0) secs.unshift(card);
      secs.forEach(function (sec) {
        Array.prototype.forEach.call(sec.children, function (k, i) {
          var idx = i;
          var tag = k.getAttribute && k.getAttribute('data-lys');
          if (tag) idx = +tag.split('.')[1];
          var cs = getComputedStyle(k);
          out.blocks.push({ index: idx, rect: box(k), fontPx: parseFloat(cs.fontSize) || null,
            look: { color: cs.color, fontFamily: cs.fontFamily, fontWeight: cs.fontWeight, fontStyle: cs.fontStyle } });
        });
      });
    }
    var recs = (lys() && lys().labels) || [];
    Array.prototype.forEach.call(document.querySelectorAll('.lbl.on'), function (l) {
      var rec = recs.filter(function (r) { return r.el === l; })[0];
      var b = box(l);
      var o = (rec && window.LYS && window.LYS.stage && window.LYS.stage.labels && window.LYS.stage.labels[rec.__id]) || {};
      out.labels.push({ id: rec ? rec.__id : '', text: l.textContent, rect: b, ax: b.x + b.w / 2 - (o.dx || 0), ay: b.y + b.h / 2 - (o.dy || 0) });
    });
    var iw = document.getElementById('insetwrap');
    if (iw && iw.classList.contains('on')) out.inset = box(iw);
    Array.prototype.forEach.call(document.querySelectorAll('#ctl button'), function (b) {
      out.ctl.push({ id: b.id, rect: box(b) });
    });
    return out;
  }

  function same(a, b) {
    if (a.length !== b.length) return false;
    return a === b;
  }

  function round(n) { return Math.round(n * 4) / 4; }

  var holdT = null, holdP = 2, holdShot = -1, noglChecked = false;

  function tick() {
    var f = film();
    hookSeen();
    if (holdT !== null && lys()) {
      // Paused: the animation stays exactly where it is. Going to another shot starts it from
      // that shot's beginning, still paused.
      if (f && f.cur !== holdShot) { holdShot = f.cur; holdT = lys().t; holdP = lys().phase; }
      lys().t = holdT; lys().phase = holdP;
    }
    if (f) {
      if (!ready && lys()) { ready = true; sendReady(); }
      var r = collectRects();
      // Post only when something moved by a quarter pixel or more.
      var sig = JSON.stringify(r, function (k, v) { return typeof v === 'number' ? round(v) : v; });
      if (!same(sig, last.rects)) { last.rects = sig; post(r); }
      if (f.cur !== last.nav) {
        if (last.nav >= 0) post({ op: 'nav', shot: f.cur });
        last.nav = f.cur;
        drawnSent = ''; drawnAt = performance.now() + 600;
      }
      if (!noglChecked && performance.now() > 4000) {
        noglChecked = true;
        var ng = document.getElementById('nogl');
        if (ng && getComputedStyle(ng).display !== 'none') post({ op: 'nogl' });
      }
      if (sealed && drawnAt && performance.now() > drawnAt) {
        var keys = Object.keys(byShot[f.cur] || {}), joined = f.cur + '\u0001' + keys.join('\u0001');
        if (joined !== drawnSent) { drawnSent = joined; post({ op: 'strings', shot: f.cur, list: keys }); }
        drawnAt = performance.now() + 500;
      }
      var trav = !!(lys() && lys().trans);
      var t = JSON.stringify({ shot: f.cur, t: Math.round(f.t * 10) / 10, phase: f.phase, trav: trav });
      if (t !== last.time) { last.time = t; post({ op: 'time', shot: f.cur, t: f.t, phase: f.phase, travelling: trav }); }
    } else if (!ready && document.readyState === 'complete' && performance.now() > 8000) {
      ready = true;
      sendReady();
    }
    requestAnimationFrame(tick);
  }

  function hit(m) {
    var r = collectRects();
    var inside = function (q) { return m.x >= q.x && m.x <= q.x + q.w && m.y >= q.y && m.y <= q.y + q.h; };
    var target = { kind: 'scene' };
    for (var i = 0; i < r.ctl.length; i++) if (inside(r.ctl[i].rect)) { target = { kind: 'ctl', id: r.ctl[i].id }; break; }
    if (target.kind === 'scene') for (var j = r.blocks.length - 1; j >= 0; j--) if (inside(r.blocks[j].rect)) { target = { kind: 'block', slide: r.card.slide, block: r.blocks[j].index }; break; }
    if (target.kind === 'scene') for (var k = r.labels.length - 1; k >= 0; k--) if (inside(r.labels[k].rect)) { target = { kind: 'label', text: r.labels[k].text }; break; }
    if (target.kind === 'scene' && r.inset && inside(r.inset)) target = { kind: 'inset' };
    post({ op: 'hit.result', id: m.id, target: target });
  }

  function textRuns() {
    var runs = [];
    var card = currentCard();
    if (!card) return runs;
    var walker = document.createTreeWalker(card, NodeFilter.SHOW_TEXT);
    var n;
    while ((n = walker.nextNode())) {
      if (!n.nodeValue.trim()) continue;
      var rg = document.createRange();
      rg.selectNodeContents(n);
      var rects = rg.getClientRects();
      for (var i = 0; i < rects.length; i++) {
        var q = rects[i];
        runs.push({ text: n.nodeValue.trim(), x: q.left, y: q.top, w: q.width, h: q.height });
      }
    }
    return runs;
  }

  /* The page's clock, which can be stopped. Pictures of a moment must not depend on how long the
     browser took to draw the frames that settle it, so a settle freezes `performance.now` (the
     animation clock reads it) and jumps once more on the last frame, when no time can pass. Only
     pages made for pictures settle; the next settle thaws the clock first. */
  var realNow = performance.now.bind(performance), frozenNow = null;
  performance.now = function () { return frozenNow === null ? realNow() : frozenNow; };

  function settle(m) {
    var f = film();
    if (!f) { post({ op: 'settled', id: m.id, shot: m.shot, texts: [] }); return; }
    frozenNow = null;
    f.jump(m.shot, m.t);
    var frames = 0;
    var done = function () {
      // A mark in the corner whose colour says which settle this is: the host takes a picture only
      // once it shows the mark, so a frame the browser delivered late cannot pass for this one.
      try {
        var old = document.getElementById('lys-settle-mark');
        if (old) old.remove();
        var mk = document.createElement('div');
        mk.id = 'lys-settle-mark';
        mk.style.cssText = 'position:fixed;left:0;top:0;width:8px;height:8px;z-index:2147483647;pointer-events:none;background:rgb(' + ((m.id * 53) % 251) + ',' + ((Math.floor(m.id / 251) * 53) % 251) + ',77)';
        document.documentElement.appendChild(mk);
      } catch (e) {}
      post({ op: 'settled', id: m.id, shot: m.shot, texts: textRuns() });
    };
    // Cards and their text fade in over about a second (CSS transitions with delays); a capture
    // taken four frames after the jump would show the empty shot. Run them to their end state.
    var finish = function () {
      try { document.getAnimations().forEach(function (a) { try { a.finish(); } catch (e) {} }); } catch (e) {}
    };
    var step = function () {
      frames++;
      if (frames <= 2) finish();
      if (frames === 3) { frozenNow = realNow(); }
      if (frames === 4) { f.jump(m.shot, m.t); }
      if (frames >= 5) done(); else requestAnimationFrame(step);
    };
    var go = function () { requestAnimationFrame(step); };
    if (document.fonts && document.fonts.ready) document.fonts.ready.then(go); else go();
  }

  /* In the editor an empty box says what it is for, so there is something to click. A show, and
     the saved deck in a browser, have none of this. */
  var emptyStyle = document.createElement('style');
  emptyStyle.textContent =
    'html.lys-edit:not(.lys-show) .card [data-lys-empty]:empty::before{content:attr(data-lys-empty);opacity:.35}' +
    'html.lys-edit:not(.lys-show) .card [data-lys-empty][contenteditable]:empty{min-height:1.2em;min-width:2em}' +
    'html.lys-edit:not(.lys-show) .card [data-lys-empty][contenteditable]:empty::before{content:none}' +
    'html.lys-edit:not(.lys-show) .card>.k:empty{display:inline-block}' +
    // Hidden cards are only see-through; an iframe in one must not swallow the shown card's clicks.
    '.card:not(.on),.card:not(.on) *{pointer-events:none!important}';
  document.documentElement.appendChild(emptyStyle);
  // Only the page being edited: exports and thumbnails photograph their own pages.
  document.documentElement.classList.toggle('lys-edit', role === 'live');

  function setRole(r) {
    role = r;
    document.documentElement.classList.toggle('lys-edit', r === 'live');
    if (r !== 'live') {
      var st = document.createElement('style');
      st.textContent = '#ctl,#hud,#load{display:none!important}';
      document.head.appendChild(st);
    }
  }


  // ---------------------------------------------------------------- in-place text editing

  var edit = null; // { el (the editable element), root (the block), slide, block, plain, html }

  function findBlock(slide, block) {
    var el = document.querySelector('[data-lys="' + slide + '.' + block + '"]');
    if (el) return el;
    // A deck still on its own loader: the card's children are its blocks, in order.
    var card = document.querySelector('.card[data-s="' + slide + '"]:not(.free)');
    return card && card.children[block] ? card.children[block] : null;
  }

  function inEdit(target) { return !!(edit && target && edit.el.contains(target)); }

  function hasOwnText(e) {
    for (var c = e.firstChild; c; c = c.nextSibling) if (c.nodeType === 3 && c.nodeValue.trim()) return true;
    return false;
  }

  /* The elements of a box that carry text of their own, in document order. */
  function textChildren(root) {
    var all = [root].concat(Array.prototype.slice.call(root.querySelectorAll('*')));
    return all.filter(hasOwnText);
  }

  /* An inline element (a span, b, em, a) is part of a line of text, not a place to edit on its
     own: the editable element is the block the line sits in, so every word of the line can be
     selected and a drag does not stop at the edge of a span. */
  function lineHost(el, root) {
    var n = el;
    while (n !== root && n.parentElement && getComputedStyle(n).display === 'inline') n = n.parentElement;
    return n;
  }

  function hosts(root) {
    var out = [];
    textChildren(root).forEach(function (c) { var h = lineHost(c, root); if (out.indexOf(h) < 0) out.push(h); });
    return out;
  }

  /* The block's markup as the deck stores it: nothing the runtime or the editor added. */
  function strip(n) {
    if (n.nodeType !== 1) return;
    ['data-lys', 'data-lys-empty', 'contenteditable', 'spellcheck'].forEach(function (a) { n.removeAttribute(a); });
    if (n.style) {
      ['--d', 'pointer-events', 'outline', 'user-select', '-webkit-user-select'].forEach(function (p) { n.style.removeProperty(p); });
      if (!n.getAttribute('style')) n.removeAttribute('style');
    }
    Array.prototype.forEach.call(n.children, strip);
  }

  function cleanHtml(root) {
    var c = root.cloneNode(true);
    strip(c);
    return c.outerHTML;
  }

  function makeEditable(el, plain) {
    el.setAttribute('contenteditable', plain ? 'plaintext-only' : 'true');
    el.style.pointerEvents = 'auto';
    el.style.outline = 'none';
    el.style.userSelect = 'text';
    el.style.webkitUserSelect = 'text';
    el.spellcheck = false;
    el.addEventListener('input', reportInput);
  }

  function release(el) {
    el.removeEventListener('input', reportInput);
    el.removeAttribute('contenteditable');
    el.style.removeProperty('pointer-events');
    el.style.removeProperty('outline');
    el.style.removeProperty('user-select');
    el.style.removeProperty('-webkit-user-select');
    el.removeAttribute('spellcheck');
  }

  /* Tab in a box moves to the next text-bearing element; past the last it hands over to the host. */
  function tabWithin(forward) {
    if (!edit) return;
    if (!edit.html) { post({ op: 'edit.neighbour', forward: forward }); return; }
    var cands = hosts(edit.root);
    var sel = getSelection();
    var here = sel.rangeCount ? sel.anchorNode : null;
    var i = -1;
    cands.forEach(function (c, k) { if (c.contains(here)) i = k; });
    var next = cands[i + (forward ? 1 : -1)];
    if (!next) { post({ op: 'edit.neighbour', forward: forward }); return; }
    var r = document.createRange();
    r.selectNodeContents(next);
    r.collapse(false);
    sel.removeAllRanges();
    sel.addRange(r);
    reportSel();
  }

  /* The editable line (block-level element holding text) a node is in. */
  function lineOf(node) {
    var n = node && node.nodeType === 1 ? node : node && node.parentElement;
    return n && edit ? lineHost(n, edit.root) : null;
  }

  /* In a box, typing and deleting stay inside one line: a deletion across lines, or one that
     would join a line to its neighbour, is refused so the box's layout stays as authored. */
  function breaksStructure(e) {
    if (!edit || !edit.html) return false;
    var sel = getSelection();
    if (!sel.rangeCount) return false;
    // Items of one list may be joined and split freely.
    var list = closestIn(sel.anchorNode, ['ul', 'ol']);
    if (list && list.contains(sel.focusNode)) return false;
    if (!sel.isCollapsed) return lineOf(sel.anchorNode) !== lineOf(sel.focusNode);
    if (!/^delete/.test(e.inputType)) return false;
    var line = lineOf(sel.anchorNode);
    if (!line) return false;
    var back = e.inputType.indexOf('Backward') >= 0;
    var r = document.createRange();
    if (back) { r.selectNodeContents(line); r.setEnd(sel.anchorNode, sel.anchorOffset); }
    else { r.selectNodeContents(line); r.setStart(sel.anchorNode, sel.anchorOffset); }
    return r.toString() === '';
  }

  // These run in the capture phase and were registered before the deck's own script, so they
  // see events first: while a block is being edited the deck must not navigate or advance.
  ['keydown', 'keyup', 'keypress'].forEach(function (t) {
    window.addEventListener(t, function (e) {
      if (!edit) return;
      e.stopImmediatePropagation();
      if (e.key === 'Tab' && inEdit(e.target)) {
        e.preventDefault();
        if (t === 'keydown') tabWithin(!e.shiftKey);
        return;
      }
      if (e.key === 'Enter' && inEdit(e.target)) {
        // The embedded browser delivers a key as a key-down and a separate character event, so
        // the character's default action is stopped too, not just the key-down's.
        e.preventDefault();
        if (t === 'keydown') {
          if (edit.plain) post({ op: 'edit.commit' });
          else if (e.shiftKey || !enterInList()) { document.execCommand('insertLineBreak'); reportInput(); }
        }
      }
    }, true);
  });
  /* A link in a deck goes nowhere: not to the browser, not to another app. */
  ['click', 'auxclick'].forEach(function (t) {
    document.addEventListener(t, function (e) {
      var a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
      if (a && !(a.getAttribute('href') || '').startsWith('#')) { e.preventDefault(); e.stopImmediatePropagation(); }
    }, true);
  });
  window.open = function () { return null; };
  ['click', 'dblclick', 'mousedown', 'mouseup', 'pointerdown', 'pointerup', 'contextmenu'].forEach(function (t) {
    window.addEventListener(t, function (e) {
      if (inEdit(e.target)) e.stopImmediatePropagation();
    }, true);
  });
  document.addEventListener('beforeinput', function (e) {
    // The editor owns undo: one step per edit session, not the page's own history.
    if (edit && (e.inputType === 'historyUndo' || e.inputType === 'historyRedo')) e.preventDefault();
    else if (breaksStructure(e)) e.preventDefault();
  }, true);

  function closestIn(node, names) {
    var n = node && node.nodeType === 1 ? node : node && node.parentElement;
    while (n && edit && n !== edit.el.parentNode) {
      if (names.indexOf(n.tagName.toLowerCase()) >= 0) return n;
      n = n.parentElement;
    }
    return null;
  }

  function inMaths(node) {
    var n = node && node.nodeType === 1 ? node : node && node.parentElement;
    while (n && edit && n !== edit.el.parentNode) {
      if (n.tagName === 'SPAN' && n.classList.contains('m')) return n;
      n = n.parentElement;
    }
    return null;
  }

  function selState() {
    var sel = getSelection();
    var out = { op: 'sel.state', bullets: false, numbering: false, bold: false, italic: false, underline: false, strike: false, sub: false, sup: false, maths: false, collapsed: true };
    if (!edit || !sel.rangeCount) return out;
    var node = sel.anchorNode;
    out.collapsed = sel.isCollapsed;
    out.bold = !!closestIn(node, ['b', 'strong']);
    out.italic = !!closestIn(node, ['i', 'em']);
    out.underline = !!closestIn(node, ['u']);
    out.strike = !!closestIn(node, ['s']);
    out.sub = !!closestIn(node, ['sub']);
    out.sup = !!closestIn(node, ['sup']);
    out.maths = !!inMaths(node);
    // At a bare caret the marks are what the next typed text will get.
    if (sel.isCollapsed && !edit.plain) Object.keys(TYPING).forEach(function (k) { out[k] = document.queryCommandState(TYPING[k]); });
    out.strike = out.strike || !!closestIn(node, ['strike']) && !sel.isCollapsed;
    out.bullets = !!closestIn(node, ['ul']);
    out.numbering = !!closestIn(node, ['ol']);
    return out;
  }

  function reportSel() { if (edit) post(selState()); }
  document.addEventListener('selectionchange', reportSel);

  function reportInput() {
    if (!edit) return;
    var el = edit.el;
    var html = edit.html ? cleanHtml(edit.root) : edit.plain ? el.textContent : cleanInner(el);
    edit.tooLarge = new TextEncoder().encode(html).length > 256 * 1024;
    // Keep large drafts in the editable DOM. A notification must fit through the
    // host's bounded message channel even when the pasted text itself cannot.
    var msg = { op: edit.tooLarge ? 'text.limit' : 'text.input',
      editId: edit.editId, slide: edit.slide, block: edit.block, sequence: ++edit.sequence };
    if (!edit.tooLarge) msg.html = html;
    post(msg);
    reportSel();
    dollarCheck();
  }

  function cleanInner(el) {
    var c = el.cloneNode(true);
    Array.prototype.forEach.call(c.children, strip);
    return c.innerHTML;
  }

  /* Typing $source$ makes inline maths: tell the host, which typesets it and answers with
     edit.insertHtml. Not inside an equation, and only as the closing $ is typed. */
  function dollarCheck() {
    if (!edit || edit.plain) return;
    var sel = getSelection();
    if (!sel.rangeCount || !sel.isCollapsed) return;
    var n = sel.anchorNode;
    if (!n || n.nodeType !== 3 || (n.parentNode.closest && n.parentNode.closest('.lys-tex'))) return;
    var before = n.nodeValue.slice(0, sel.anchorOffset);
    var m = /\$([^$\s][^$]*)\$$/.exec(before);
    if (m) post({ op: 'edit.dollar', tex: m[1], back: m[0].length });
  }

  /* Insert typeset maths at the caret (or over the selection), first removing `back` characters
     before the caret when the host is replacing typed $source$. */
  function insertHtml(m) {
    if (!edit || edit.plain) return;
    var sel = getSelection();
    if (!sel.rangeCount) return;
    var r = sel.getRangeAt(0);
    var n = r.startContainer;
    if (m.back && n.nodeType === 3 && r.startOffset >= m.back) r.setStart(n, r.startOffset - m.back);
    r.deleteContents();
    var t = document.createElement('template');
    t.innerHTML = m.html;
    var last = t.content.lastChild;
    Array.prototype.forEach.call(t.content.querySelectorAll('.lys-tex'), function (e) { e.setAttribute('contenteditable', 'false'); });
    r.insertNode(t.content);
    if (last) { r.setStartAfter(last); r.collapse(true); }
    sel.removeAllRanges();
    sel.addRange(r);
    edit.el.normalize();
    reportInput();
  }

  function caretAt(x, y) {
    var r = null;
    if (document.caretPositionFromPoint) {
      var p = document.caretPositionFromPoint(x, y);
      if (p) { r = document.createRange(); r.setStart(p.offsetNode, p.offset); r.collapse(true); }
    } else if (document.caretRangeFromPoint) {
      r = document.caretRangeFromPoint(x, y);
    }
    return r;
  }

  function beginEdit(m) {
    endEdit();
    var root = findBlock(m.slide, m.block);
    if (!root) { post({ op: 'edit.fail', editId: m.editId, slide: m.slide, block: m.block, reason: 'the block is not on the page' }); return; }
    var html = m.kind === 'html';
    var plain = m.kind === 'tag';
    // The whole box is one editable element, so a selection can run across its lines, columns
    // and spans; the guard on beforeinput keeps an edit from breaking its structure.
    var el = root;
    edit = { editId: m.editId, sequence: 0, el: el, root: root, slide: m.slide, block: m.block, plain: plain, html: html };
    makeEditable(el, plain);
    el.focus();
    var sel = getSelection();
    var r = typeof m.x === 'number' ? caretAt(m.x, m.y) : null;
    if (!r || !el.contains(r.startContainer)) { r = document.createRange(); r.selectNodeContents(el); r.collapse(false); }
    sel.removeAllRanges();
    sel.addRange(r);
    reportSel();
  }

  function endEdit() {
    if (!edit) return;
    var el = edit.el;
    release(el);
    el.blur();
    getSelection().removeAllRanges();
    edit = null;
  }

  /* Equations: KaTeX loads from the host the first time a render is asked for. */
  var texWaiting = null;
  function withKatex(cb) {
    if (window.katex) return cb(null);
    if (texWaiting) { texWaiting.push(cb); return; }
    texWaiting = [cb];
    var sc = document.createElement('script');
    sc.src = '/__lys/katex.min.js';
    function done(err) { var q = texWaiting; texWaiting = null; q.forEach(function (f) { f(err); }); }
    sc.onload = function () { done(window.katex ? null : new Error('KaTeX did not start')); };
    sc.onerror = function () { done(new Error('KaTeX did not load')); };
    document.head.appendChild(sc);
  }

  function texRender(m) {
    withKatex(function (err) {
      if (err) { post({ op: 'tex.result', id: m.id, ok: false, error: String(err.message) }); return; }
      var t0 = performance.now();
      try {
        var html = window.katex.renderToString(String(m.tex), {
          displayMode: !!m.display, throwOnError: true, output: 'html', strict: 'ignore', trust: false, maxSize: 50, maxExpand: 1000,
          macros: Object.assign({}, m.macros || {})
        });
        post({ op: 'tex.result', id: m.id, ok: true, html: html, ms: performance.now() - t0 });
      } catch (e) {
        post({
          op: 'tex.result', id: m.id, ok: false, error: String(e.rawMessage || e.message),
          pos: typeof e.position === 'number' ? e.position : null, len: e.length | 0
        });
      }
    });
  }


  /* Camera editing. The host does the maths; the page reports what the
     authored camera does and shows a camera the host is still dragging. */
  function vec(v) { return [v.x, v.y, v.z]; }

  function authoredCam(i) {
    var L = lys();
    var sh = L && L.shots[i];
    if (!sh) return null;
    return (sh.__o && sh.__o.cam) || sh.cam;
  }

  function camAt(fn, t) {
    var r = fn(t);
    return { t: t, pos: vec(r[0]), target: vec(r[1]) };
  }

  /* Samples of the authored path, the time its motion settles (speed below 5% of its peak, else
     2.5 s) and its drift per second after the poster time. */
  function camSample(m) {
    var fn = authoredCam(m.shot);
    if (!fn) { post({ op: 'cam.sampled', id: m.id, ok: false }); return; }
    var speeds = [], prev = camAt(fn, 0), peak = 0, i;
    for (i = 1; i <= 200; i++) {
      var c = camAt(fn, i * 0.1);
      var d = Math.hypot(c.pos[0] - prev.pos[0], c.pos[1] - prev.pos[1], c.pos[2] - prev.pos[2]) / 0.1;
      speeds.push(d);
      peak = Math.max(peak, d);
      prev = c;
    }
    var settle = 2.5;
    if (peak > 0) {
      var at = speeds.indexOf(peak);
      for (i = at; i < speeds.length; i++) if (speeds[i] < 0.05 * peak) { settle = (i + 1) * 0.1; break; }
    }
    var poster = m.poster != null ? m.poster : 7;
    var a = camAt(fn, poster), b = camAt(fn, poster + 1);
    post({
      op: 'cam.sampled', id: m.id, ok: true, settle: settle,
      samples: (m.ts || []).concat([settle, poster]).map(function (t) { return camAt(fn, t); }),
      drift: [b.pos[0] - a.pos[0], b.pos[1] - a.pos[1], b.pos[2] - a.pos[2]]
    });
  }

  /* What the camera shows now. */
  function camGet(m) {
    var L = lys();
    if (!L) return;
    post({ op: 'cam.state', id: m.id, pos: vec(L.camera.position), target: vec(L.camTarget), fov: L.camera.fov });
  }

  /* Show a camera while the host drags: playback holds and the page camera follows. */
  var preview = null;
  function camPreview(m) {
    var L = lys();
    if (!L) return;
    if (!m.pos) { preview = null; if (window.LYS) window.LYS.reapply(); return; }
    var V = window.LYS && window.LYS.V;
    if (!V) return;
    preview = { pos: m.pos, target: m.target, fov: m.fov };
    var sh = L.shots[L.cur];
    sh.cam = function () { return [V(preview.pos[0], preview.pos[1], preview.pos[2]), V(preview.target[0], preview.target[1], preview.target[2])]; };
    sh.__fov = preview.fov || 38;
    L.trans = null;
    L.phase = 2;
  }

  /* The bounding spheres of the visible groups, for Frame Subject. */
  function camFrame(m) {
    var L = lys();
    if (!L) return;
    var spheres = [];
    L.groups.forEach(function (g) {
      if (!g.userData || (m.show || []).indexOf(g.userData.name) < 0) return;
      g.updateMatrixWorld(true);
      g.traverse(function (o) {
        if (!o.geometry || !o.visible) return;
        if (!o.geometry.boundingSphere) o.geometry.computeBoundingSphere();
        var bs = o.geometry.boundingSphere;
        if (!bs || !isFinite(bs.radius)) return;
        var c = bs.center.clone().applyMatrix4(o.matrixWorld);
        spheres.push({ c: vec(c), r: bs.radius * o.matrixWorld.getMaxScaleOnAxis() });
      });
    });
    post({ op: 'cam.framed', id: m.id, spheres: spheres.slice(0, 4000) });
  }

  /* New 3D Label: the point where the ray through a stage pixel meets the horizontal plane
     through the group's origin, in the group's own space. */
  function labelPick(m) {
    var L = lys();
    if (!L) return;
    var g = L.groups.filter(function (x) { return x.userData && x.userData.name === m.group; })[0];
    var V = window.LYS && window.LYS.V;
    if (!g || !V) { post({ op: 'label.picked', id: m.id, ok: false }); return; }
    var ndc = V((m.x / innerWidth) * 2 - 1, -((m.y / innerHeight) * 2 - 1), 0.5).unproject(L.camera);
    var o = L.camera.position, d = ndc.sub(o).normalize();
    var y0 = g.position.y;
    if (Math.abs(d.y) < 1e-6) { post({ op: 'label.picked', id: m.id, ok: false }); return; }
    var k = (y0 - o.y) / d.y;
    if (k <= 0) { post({ op: 'label.picked', id: m.id, ok: false }); return; }
    var w = o.clone().add(d.multiplyScalar(k));
    var sc = g.scale;
    post({ op: 'label.picked', id: m.id, ok: true, local: [(w.x - g.position.x) / (sc.x || 1), 0, (w.z - g.position.z) / (sc.z || 1)] });
  }

  /* Show a label at an offset while the host drags it. */
  function labelOffset(m) {
    var L = lys();
    if (!L) return;
    L.labels.forEach(function (r) { if (r.__id === m.id) r.el.style.translate = (m.dx || 0) + 'px ' + (m.dy || 0) + 'px'; });
  }

  var TYPING = { bold: 'bold', italic: 'italic', underline: 'underline', strike: 'strikeThrough', sub: 'subscript', sup: 'superscript' };
  var LISTS = { bullets: 'insertUnorderedList', numbering: 'insertOrderedList' };
  var LIST_LOOK = { UL: 'margin: 0; padding-left: 1.3em; list-style: disc outside', OL: 'margin: 0; padding-left: 1.3em; list-style: decimal outside' };

  /* Make the caret's line (or the selected lines) list items, or lines again. The list carries
     its own look, the same one the deck stores. */
  function toggleList(command) {
    // The browser loses the caret's place when it rebuilds the line, so a mark travels with it.
    var sel = getSelection();
    var mark = null;
    if (sel.rangeCount && sel.isCollapsed) {
      mark = document.createTextNode('\u2063');
      var at = sel.getRangeAt(0);
      at.insertNode(mark);
      at.setStartAfter(mark);
      at.collapse(true);
      sel.removeAllRanges();
      sel.addRange(at);
    }
    var had = Array.prototype.slice.call(edit.el.querySelectorAll('span'));
    document.execCommand(command);
    // The browser wraps moved text in spans that copy its computed look; the deck wants none.
    Array.prototype.forEach.call(edit.el.querySelectorAll('span'), function (sp) {
      if (had.indexOf(sp) < 0 && !sp.className && !sp.querySelector('.lys-tex') && !(sp.closest && sp.closest('.lys-tex'))) unwrap(sp);
    });
    Array.prototype.forEach.call(edit.el.querySelectorAll('ul, ol'), function (l) {
      if (!l.getAttribute('style')) l.setAttribute('style', LIST_LOOK[l.tagName]);
    });
    if (mark) returnToMark();
    reportInput();
  }

  function returnToMark() {
    var walk = document.createTreeWalker(edit.el, NodeFilter.SHOW_TEXT), n;
    while ((n = walk.nextNode())) {
      var i = n.nodeValue.indexOf('\u2063');
      if (i < 0) continue;
      n.deleteData(i, 1);
      var r = document.createRange();
      r.setStart(n, i);
      r.collapse(true);
      // An empty item needs a line break to keep its height and to hold the caret.
      var li = n.parentNode.closest && n.parentNode.closest('li');
      if (li && li.textContent === '') {
        if (!li.querySelector('br')) li.appendChild(document.createElement('br'));
        r.setStart(li, 0);
        r.collapse(true);
      }
      var sel = getSelection();
      sel.removeAllRanges();
      sel.addRange(r);
      return;
    }
  }

  /* Enter in a list starts the next item; on an empty item it leaves the list. */
  function enterInList() {
    var sel = getSelection();
    var li = sel.rangeCount ? closestIn(sel.anchorNode, ['li']) : null;
    if (!li) return false;
    var list = li.parentNode;
    if (li.textContent === '' && li === list.lastElementChild) {
      // Out of the list, onto a fresh line below it.
      var line = document.createElement('br');
      list.parentNode.insertBefore(line, list.nextSibling);
      li.remove();
      if (!list.firstElementChild) list.remove();
      var r = document.createRange();
      r.setStartBefore(line);
      r.collapse(true);
      sel.removeAllRanges();
      sel.addRange(r);
      reportInput();
    } else { document.execCommand('insertParagraph'); reportInput(); }
    return true;
  }

  var WRAP = { bold: 'b', italic: 'i', underline: 'u', strike: 's', sub: 'sub', sup: 'sup', maths: 'span.m', colour: 'span.c' };

  function unwrap(node) {
    var p = node.parentNode;
    while (node.firstChild) p.insertBefore(node.firstChild, node);
    p.removeChild(node);
  }

  /* Apply inline formatting or list commands to the active selection. */
  function exec(m) {
    if (!edit || edit.plain) return;
    var sel = getSelection();
    if (!sel.rangeCount) return;
    var r = sel.getRangeAt(0);
    if (LISTS[m.cmd]) { toggleList(LISTS[m.cmd]); return; }
    // At a bare caret a mark applies to what is typed next, on the same line.
    if (r.collapsed && TYPING[m.cmd]) {
      document.execCommand('styleWithCSS', false, false);
      document.execCommand(TYPING[m.cmd]);
      reportSel();
      return;
    }
    var kind = WRAP[m.cmd];
    if (!kind) return;
    // With nothing selected a colour applies to what is typed next.
    if (r.collapsed && m.cmd === 'colour') {
      document.execCommand('styleWithCSS', false, true);
      document.execCommand('foreColor', false, m.value || getComputedStyle(edit.el).color);
      reportSel();
      return;
    }
    var names = { 'span.m': ['span'], 'span.c': ['span'], b: ['b', 'strong'], i: ['i', 'em'], s: ['s', 'strike'] }[kind] || [kind];
    var existing = kind === 'span.m' ? inMaths(r.commonAncestorContainer) : kind === 'span.c' ? null : closestIn(r.commonAncestorContainer, names);
    if (existing && kind !== 'span.c') {
      unwrap(existing);
    } else if (!r.collapsed) {
      var w;
      if (kind === 'span.m') { w = document.createElement('span'); w.className = 'm'; }
      else if (kind === 'span.c') { w = document.createElement('span'); w.style.color = m.value || ''; }
      else w = document.createElement(kind);
      var picked = r.extractContents();
      // The new colour replaces any the selected words already had.
      if (kind === 'span.c') Array.prototype.forEach.call(picked.querySelectorAll('[style], font[color]'), function (e) { e.style.color = ''; e.removeAttribute('color'); if (!e.getAttribute('style')) e.removeAttribute('style'); });
      w.appendChild(picked);
      r.insertNode(w);
      r.selectNodeContents(w);
      sel.removeAllRanges();
      sel.addRange(r);
    }
    edit.el.normalize();
    reportInput();
  }

  function selectAll() {
    if (!edit) return;
    var r = document.createRange();
    r.selectNodeContents(edit.el);
    var sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(r);
  }

  function clip(cut) {
    if (!edit) return;
    var sel = getSelection();
    var text = sel.toString();
    post({ op: 'clip', text: text, cut: !!cut });
    if (cut && sel.rangeCount && !sel.isCollapsed) { sel.getRangeAt(0).deleteContents(); reportInput(); }
  }

  function insertText(text) {
    if (!edit) return;
    var sel = getSelection();
    if (!sel.rangeCount) return;
    var r = sel.getRangeAt(0);
    r.deleteContents();
    var lines = String(text).split(/\r?\n/);
    var last = null;
    lines.forEach(function (ln, i) {
      if (i > 0 && !edit.plain) { last = document.createElement('br'); r.insertNode(last); r.setStartAfter(last); r.collapse(true); }
      if (ln) { last = document.createTextNode(ln); r.insertNode(last); r.setStartAfter(last); r.collapse(true); }
    });
    sel.removeAllRanges();
    sel.addRange(r);
    reportInput();
  }

  if (role !== 'live') setRole(role);

  var S = {
    role: function () { return role; },
    post: post,
    recv: function (m) {
      switch (m.op) {
        case 'goto': { var f = film(); if (!f) break; if (m.travel === false) f.jump(m.shot, m.t || 0); else f.go(m.shot); break; }
        case 'play': {
          // Play or pause; resuming does not seek.
          var pl = lys(), fl = film();
          if (m.on === false && pl) { holdT = pl.t; holdP = pl.phase; holdShot = fl ? fl.cur : -1; } else holdT = null;
          break;
        }
        case 'time': { var g = film(); if (g && typeof m.t === 'number') g.setT(m.t); holdT = m.playing === false ? m.t : null; break; }
        case 'hit': hit(m); break;
        case 'edit.begin': beginEdit(m); break;
        case 'edit.end':
          if (edit && m.editId != null && edit.editId !== m.editId) break;
          reportInput();
          if (edit && edit.tooLarge) { edit.el.focus(); break; }
          endEdit();
          post({ op: 'edit.ended', editId: m.editId });
          break;
        case 'edit.tab': tabWithin(m.forward !== false); break;
        case 'exec': exec(m); break;
        case 'edit.selectAll': selectAll(); break;
        case 'edit.copy': clip(false); break;
        case 'edit.cut': clip(true); break;
        case 'edit.insert': insertText(m.text); break;
        case 'settle': settle(m); break;
        case 'fs.state': fsOn = !!m.on; break;
        case 'deck.ui': deckUi(m); break;
        case 'tex.render': texRender(m); break;
        case 'cam.sample': camSample(m); break;
        case 'cam.get': camGet(m); break;
        case 'cam.preview': camPreview(m); break;
        case 'cam.frame': camFrame(m); break;
        case 'label.pick': labelPick(m); break;
        case 'label.offset': labelOffset(m); break;
        case 'edit.insertHtml': insertHtml(m); break;
        default:
          // Everything else is the deck runtime's: block.set, card.set, labels.set.
          if (window.LYS && typeof window.LYS.apply === 'function') window.LYS.apply(m);
          break;
      }
    }
  };
  window.__lysShim = S;
  requestAnimationFrame(tick);
})();
