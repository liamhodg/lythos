/**
 * @fileoverview Portable Lythos deck runtime (`lythos.js`).
 *
 * Copied into a `.lys` archive on the first edit so saved decks play identically in any standalone
 * browser with zero dependency on the Lythos desktop app.
 *
 * @namespace window.LYS
 * @property {Object|null} text  Parsed `text.json` card model (`DeckText`).
 * @property {Object|null} stage Parsed `stage.json` 3D override model (`StageData`).
 *
 * Lifecycle & Hook Contract:
 * - `window.__lysPre({ shots, V })`  Called before shot count initialization to reorder/clone shots.
 * - `window.__lysPost(handle)`       Called before first `go()` to bind camera, label, and card hooks.
 * - `window.LYS.apply(msg)`          Hot-applies live editor updates (`block.set`, `card.set`, `stage.set`, `labels.set`).
 */
(function () {
  'use strict';
  var LYS = (window.LYS = window.LYS || {});
  LYS.text = null;
  LYS.stage = null;

  // ---------------------------------------------------------------- paths

  /* Every img[src] goes through here. In a standalone export the page's own file table answers;
     served normally the path is unchanged. */
  LYS.resolve = function (path) {
    if (typeof LYS._resolve === 'function') return LYS._resolve(path);
    return typeof window.__lysResolve === 'function' ? window.__lysResolve(path) : path;
  };

  // ---------------------------------------------------------------- style

  var CSS =
    '.rt{right:3vw;top:7vh;width:min(42vw,700px);padding:28px 34px;border-radius:26px;' +
    'background:radial-gradient(farthest-side at 55% 50%,rgba(241,234,219,.92) 0%,rgba(241,234,219,.75) 60%,rgba(241,234,219,0) 100%)}\n' +
    '.card.free{left:0;top:0;width:100vw;height:100vh;padding:0;background:none;transform:none!important}\n' +
    '.card.free>*{position:absolute;margin:0}\n' +
    /* Two columns. */
    /* A title slide's parts, for a deck with no rules of its own for them: `:where` carries no
       weight, so the deck's own `.mega`, `.sub` and `.auth` always win. */
    ':where(.mega){font:400 clamp(52px,7vw,120px)/1 Schola,serif;color:var(--ink)}\n' +
    ':where(.sub){font:italic 400 clamp(26px,2.8vw,46px)/1.15 Schola,serif;color:var(--red);margin-top:12px}\n' +
    ':where(.auth){margin-top:30px;font-size:max(1.6vw,15px);color:var(--ink)}\n' +
    '.card.cols{width:93vw;display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);column-gap:4vw;align-content:start}\n' +
    '.card.cols>*{grid-column:1/-1;min-width:0}\n' +
    '.card.cols>.k{justify-self:start}\n' +
    '.card.cols>.p{max-width:none}\n' +
    '.card.cols>.lys-left{grid-column:1}\n' +
    '.card.cols>.lys-right{grid-column:2}\n' +
    '.card>.k:empty{display:none}\n' +
    '.lys-pic{display:block;max-width:100%;height:auto;margin-top:16px}\n' +
    '.lys-tex{font-size:clamp(24px,2.2vw,38px);margin-top:18px;color:var(--ink)}\n' +
    '.lys-tex.inline{display:inline;font-size:1.06em;margin:0}\n' +
    /* A deck's own .fbox rule must not paint over the box KaTeX draws for \\boxed. */
    '.katex .fbox{background:none;border-radius:0;padding:0;box-shadow:none}\n' +
    /* A card that is not showing is only see-through: nothing in it may still take the mouse (an
       embedded page with pointer-events:auto would swallow clicks meant for the card on top). */
    '.card:not(.on),.card:not(.on) *{pointer-events:none!important}\n';

  function injectStyle() {
    var st = document.getElementById('lys-css');
    if (!st) {
      st = document.createElement('style');
      st.id = 'lys-css';
      document.head.appendChild(st);
    }
    var css = CSS;
    var ent = LYS.stage && LYS.stage.entrance;
    if (ent) {
      var fade = ent.fade != null ? ent.fade : 0.35;
      var rise = ent.rise != null ? ent.rise : 12;
      var stagger = ent.stagger != null ? ent.stagger : 0.07;
      css +=
        '.card{transition:opacity ' + fade + 's ease,transform .5s cubic-bezier(.2,.7,.2,1);transform:translateY(' + rise + 'px)}\n' +
        '.card.on{transition-delay:.15s}\n' +
        '.card>*{transition:opacity .4s ease,transform .5s cubic-bezier(.2,.7,.2,1)}\n' +
        '.card.on>*{transition-delay:calc(.2s + var(--d,0) * ' + stagger + 's)}\n';
    }
    st.textContent = css;
  }

  // ---------------------------------------------------------------- palette

  /* stage.vars overrides the deck's `:root` colours. A deck that also writes those colours out in
     its rules and cards has them turned into the variables first, so the palette reaches them. The
     3D scene paints its own background, which follows `--bg`. */
  var ACCENTS = ['--red', '--red2', '--teal', '--gold'];
  var authored = {}, overridden = [];

  function authoredValue(name) {
    if (!(name in authored)) {
      var root = document.documentElement, was = root.style.getPropertyValue(name);
      root.style.removeProperty(name);
      authored[name] = getComputedStyle(root).getPropertyValue(name).trim();
      if (was) root.style.setProperty(name, was);
    }
    return authored[name];
  }

  function rgbOf(text) {
    var m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(text || '');
    if (!m) return null;
    var h = m[1].length === 3 ? m[1].replace(/./g, '$&$&') : m[1];
    return parseInt(h, 16);
  }

  /* One piece of CSS with the deck's literal colours written as variables. The background's colour
     is only taken where it is see-through (the glow behind a card): solid, it is just "white". */
  function withVars(css) {
    return css.replace(/rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*(?:,\s*([\d.]+)\s*)?\)|#(?:[0-9a-f]{6}|[0-9a-f]{3})\b/gi, function (all, r, g, b, a) {
      var rgb = r != null ? (+r << 16) | (+g << 8) | +b : rgbOf(all);
      var clear = a != null && +a < 1;
      var names = clear ? ACCENTS.concat('--bg') : ACCENTS;
      for (var i = 0; i < names.length; i++) {
        if (rgbOf(authoredValue(names[i])) !== rgb) continue;
        return clear ? 'color-mix(in srgb, var(' + names[i] + ') ' + Math.round(+a * 1000) / 10 + '%, transparent)' : 'var(' + names[i] + ')';
      }
      return all;
    });
  }

  function varsInRules(rules) {
    Array.prototype.forEach.call(rules, function (rule) {
      if (rule.cssRules) varsInRules(rule.cssRules);
      if (!rule.style || rule.selectorText === ':root') return;
      var was = rule.style.cssText, now = withVars(was);
      if (now !== was) rule.style.cssText = now;
    });
  }

  function varsInElements(root) {
    var all = Array.prototype.slice.call(root.querySelectorAll('[style]'));
    if (root.hasAttribute && root.hasAttribute('style')) all.push(root);
    all.forEach(function (e) {
      var was = e.getAttribute('style'), now = withVars(was);
      if (now !== was) e.setAttribute('style', now);
    });
  }

  function applyVars() {
    var root = document.documentElement, vars = (LYS.stage && LYS.stage.vars) || {};
    overridden.forEach(function (k) { if (!(k in vars)) root.style.removeProperty(k); });
    overridden = Object.keys(vars);
    overridden.forEach(authoredValue);
    overridden.forEach(function (k) { root.style.setProperty(k, vars[k]); });
    if (!overridden.length) return;
    Array.prototype.forEach.call(document.styleSheets, function (sheet) {
      try { varsInRules(sheet.cssRules); } catch (e) {}
    });
    Array.prototype.forEach.call(document.querySelectorAll('.card'), varsInElements);
  }

  /* The scene's sky, fog and floor are repainted while `--bg` is overridden: those that are the
     deck's background colour or close to it, so a shot with a colour of its own keeps it. */
  var painted = false;
  function near(a, b) {
    return [16, 8, 0].every(function (s) { return Math.abs(((a >> s) & 255) - ((b >> s) & 255)) <= 48; });
  }
  function paint(c, want, was) {
    if (!c || !c.getHex) return;
    var now = c.getHex(), ours = c.__lys && now === c.__lys.set;
    if (want == null) {
      if (ours) c.setHex(c.__lys.was);
      c.__lys = null;
    } else if (ours) {
      if (now !== want) { c.setHex(want); c.__lys.set = want; }
    } else if (was != null && near(now, was)) {
      c.__lys = { was: now, set: want };
      c.setHex(want);
    }
  }
  function paintScene() {
    requestAnimationFrame(paintScene);
    var vars = (LYS.stage && LYS.stage.vars) || {};
    var want = rgbOf(vars['--bg']);
    if (want == null && !painted) return;
    var group = LYS.h && LYS.h.groups && LYS.h.groups[0], scene = group && group.parent;
    if (!scene) return;
    var was = rgbOf(authoredValue('--bg'));
    paint(scene.background, want, was);
    paint(scene.fog && scene.fog.color, want, was);
    scene.children.forEach(function (m) {
      var size = m.isMesh && m.geometry && m.geometry.parameters;
      if (size && size.width >= 500 && m.material) paint(m.material.color, want, was);
    });
    painted = want != null;
  }
  requestAnimationFrame(paintScene);

  // ---------------------------------------------------------------- blocks

  function el(tag, cls) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    return e;
  }

  /* The kind of a block is decided by the first key present: tex, img, tag, title, text, html. */
  function kind(b) {
    if (b.tex != null) return 'tex';
    if (b.img != null) return 'img';
    if (b.tag != null) return 'tag';
    if (b.title != null) return 'title';
    if (b.text != null) return 'text';
    if (b.html != null) return 'html';
    return 'none';
  }

  function parseHtml(html) {
    var t = document.createElement('template');
    t.innerHTML = html;
    return t.content;
  }

  /* Pictures load through resolve(): rewrite every img[src] in a piece of markup. */
  function resolveImages(root) {
    var imgs = root.querySelectorAll ? root.querySelectorAll('img[src]') : [];
    Array.prototype.forEach.call(imgs, function (im) {
      im.setAttribute('src', LYS.resolve(im.getAttribute('src')));
    });
    if (root.tagName === 'IMG' && root.hasAttribute('src')) root.setAttribute('src', LYS.resolve(root.getAttribute('src')));
  }

  /* Returns the element for one block. `slide` (optional) lets the editor find it again. */
  LYS.renderBlock = function (b, index, slide) {
    var k = kind(b);
    var e;
    if (k === 'tag') {
      e = el('div', 'k');
      e.textContent = b.tag;
    } else if (k === 'title') {
      e = el('div', 'h');
      e.innerHTML = b.title;
    } else if (k === 'text') {
      e = el('p', 'p');
      e.innerHTML = b.text;
    } else if (k === 'html' || k === 'tex' || k === 'img') {
      var frag = parseHtml(b.html || '');
      var roots = frag.children;
      if (roots.length === 1) e = roots[0];
      else {
        e = el('div', 'lys-wrap');
        e.appendChild(frag);
      }
    } else {
      e = el('div');
    }
    if (b.cls) b.cls.split(/\s+/).forEach(function (c) { if (c) e.classList.add(c); });
    if (b.style) Object.keys(b.style).forEach(function (key) { e.style[key] = b.style[key]; });
    if (b.style && b.style.textAlign && !b.style.display && !b.style.width) {
      /* The box takes its own width and sits at the chosen side of the card, so a title, a tag or an equation moves as well as the lines inside a paragraph. */
      var side = b.style.textAlign;
      e.style.display = 'block';
      e.style.width = 'fit-content';
      e.style.marginLeft = side === 'left' ? '0' : 'auto';
      e.style.marginRight = side === 'right' ? '0' : 'auto';
      if (e.classList.contains('eq')) e.style.justifyContent = side === 'left' ? 'flex-start' : side === 'right' ? 'flex-end' : 'center';
    }
    if (slide != null) e.setAttribute('data-lys', slide + '.' + index);
    /* What the editor shows in this box while it is empty. */
    var name = k === 'tag' ? 'Section' : k === 'title' ? 'Title' : k === 'text' ? 'Text' : null;
    if (k === 'html') name = e.classList.contains('mega') ? 'Title' : e.classList.contains('sub') ? 'Subtitle' : e.classList.contains('auth') ? 'Name' : null;
    if (name) e.setAttribute('data-lys-empty', name);
    e.style.setProperty('--d', index);
    if (b.hidden) e.style.display = 'none';
    resolveImages(e);
    return e;
  };

  /* A card: the section holding the flow blocks, and a second section for blocks placed freely. */
  LYS.renderCard = function (slide, i, into, intoFree) {
    var sec = into || el('section');
    sec.className = 'card ' + (slide.layout || 'lt');
    sec.setAttribute('data-s', i);
    sec.textContent = '';
    var box = slide.box;
    /* A card being redrawn keeps its element: take off the place it was given before, so that
       undoing a move puts it back. */
    if (sec.hasAttribute('data-lys-box')) {
      sec.removeAttribute('data-lys-box');
      ['left', 'top', 'width', 'right', 'bottom', 'transform'].forEach(function (p) { sec.style.removeProperty(p); });
    }
    if (box) {
      sec.setAttribute('data-lys-box', '');
      sec.style.left = (box.x || 0) + 'vw';
      sec.style.top = (box.y || 0) + 'vh';
      if (box.w != null) sec.style.width = box.w + 'vw';
      sec.style.right = 'auto';
      sec.style.bottom = 'auto';
      sec.style.transform = 'none';
    }
    var freeBlocks = [];
    (slide.blocks || []).forEach(function (b, j) {
      var child = LYS.renderBlock(b, j, i);
      if (b.box) {
        child.style.left = b.box.x + 'vw';
        child.style.top = b.box.y + 'vh';
        child.style.width = b.box.w + 'vw';
        freeBlocks.push(child);
      } else {
        sec.appendChild(child);
      }
    });
    var free = null;
    if (freeBlocks.length || intoFree) {
      free = intoFree || el('section');
      free.className = 'card free';
      free.setAttribute('data-s', i);
      free.textContent = '';
      freeBlocks.forEach(function (c) { free.appendChild(c); });
    }
    if (overridden.length) (free ? [sec, free] : [sec]).forEach(varsInElements);
    return free ? [sec, free] : [sec];
  };

  // ---------------------------------------------------------------- cards

  function cardSections(i) {
    return Array.prototype.slice.call(document.querySelectorAll('.card[data-s="' + i + '"]'));
  }

  function buildAll(ui, anchor) {
    LYS.text.slides.forEach(function (s, i) {
      LYS.renderCard(s, i).forEach(function (sec) { ui.insertBefore(sec, anchor); });
    });
  }

  /* Rebuild one card in place, keeping its section elements so the engine's own list of cards
     stays valid. A free section that did not exist yet joins that list. */
  function rebuildCard(i) {
    var s = LYS.text.slides[i];
    var secs = cardSections(i);
    var main = secs.filter(function (x) { return !x.classList.contains('free'); })[0];
    var free = secs.filter(function (x) { return x.classList.contains('free'); })[0];
    if (!main) return;
    var wasOn = main.classList.contains('on');
    var out = LYS.renderCard(s, i, main, free);
    if (out[1] && !free) {
      main.parentNode.insertBefore(out[1], main.nextSibling);
      if (window.__lys && window.__lys.cards) window.__lys.cards.push(out[1]);
    }
    main.classList.toggle('on', wasOn);
    if (out[1]) out[1].classList.toggle('on', wasOn);
  }

  // ---------------------------------------------------------------- the editor's live API

  /* The same functions the load path uses, so the stage and a saved file agree. */
  LYS.apply = function (msg) {
    if (!LYS.text) return;
    switch (msg.op) {
      case 'block.set': {
        var s = LYS.text.slides[msg.slide];
        if (!s) return;
        s.blocks[msg.block] = msg.data;
        var old = document.querySelector('[data-lys="' + msg.slide + '.' + msg.block + '"]');
        var flowNow = !msg.data.box;
        var flowBefore = old && !old.parentNode.classList.contains('free');
        if (old && flowNow === flowBefore) {
          var fresh = LYS.renderBlock(msg.data, msg.block, msg.slide);
          if (msg.data.box) {
            fresh.style.left = msg.data.box.x + 'vw';
            fresh.style.top = msg.data.box.y + 'vh';
            fresh.style.width = msg.data.box.w + 'vw';
          }
          old.parentNode.replaceChild(fresh, old);
        } else rebuildCard(msg.slide);
        break;
      }
      case 'card.set':
        LYS.text.slides[msg.slide] = msg.data;
        rebuildCard(msg.slide);
        break;
      case 'stage.set':
        LYS.stage = msg.stage;
        LYS.reapply();
        break;
      case 'labels.set':
        window.__TEXT = msg.labels || {};
        LYS.text.labels = window.__TEXT;
        break;
      default:
        break;
    }
  };


  // ---------------------------------------------------------------- scene: the engine hooks

  /* Every string the engine looks up in text.json.labels, in order: labels get their ids from it. */
  var SEEN = [];
  window.__SEEN = { add: function (s) { SEEN.push(s); } };

  var STATIC = ['same', 'shift', 'shiftY', 'scrim', 'show', 'rate', 'tOff', 'tMax', 'inset', 'insetLeft', 'insetBig'];

  function smoothstep(x) { return x * x * (3 - 2 * x); }

  /* cam.mode "keys": a function over shot time returning fresh vectors. */
  function keysCam(c, V) {
    var keys = (c.keys || []).slice().sort(function (a, b) { return a.t - b.t; });
    var drift = c.drift || [0, 0, 0];
    return function (t) {
      if (!keys.length) return [V(0, 10, 40), V(0, 0, 0)];
      var first = keys[0], last = keys[keys.length - 1], p, q;
      if (t <= first.t) { p = first.pos; q = first.target; }
      else if (t >= last.t) {
        var d = t - last.t;
        p = [last.pos[0] + drift[0] * d, last.pos[1] + drift[1] * d, last.pos[2] + drift[2] * d];
        q = last.target;
      } else {
        var i = 1;
        while (keys[i].t < t) i++;
        var a = keys[i - 1], b = keys[i];
        var x = (t - a.t) / (b.t - a.t);
        if (b.ease !== 'linear') x = smoothstep(x);
        p = [0, 1, 2].map(function (k) { return a.pos[k] + (b.pos[k] - a.pos[k]) * x; });
        q = [0, 1, 2].map(function (k) { return a.target[k] + (b.target[k] - a.target[k]) * x; });
      }
      return [V(p[0], p[1], p[2]), V(q[0], q[1], q[2])];
    };
  }

  /* The base supplied by the runtime for a shot with no scene of its own. */
  function emptyShot(key, V) {
    return { key: key, show: [], scrim: 1, cam: function (t) { return [V(Math.sin(0.05 * t) * 8, 12, 52), V(0, 9, 0)]; } };
  }

  function remember(sh) {
    if (sh.__o) return;
    sh.__o = { cam: sh.cam };
    STATIC.forEach(function (k) { sh.__o[k] = sh[k]; });
  }

  /* Put a shot's fields back as authored, then lay its override on top. Used when the page loads
     and again whenever the editor sends stage.set, so the stage and a saved file agree. */
  function applyShot(sh, o) {
    applyShotOverride(sh, o);
    var gone = LYS.stage && LYS.stage.removed;
    if (gone && gone.length && sh.show) sh.show = sh.show.filter(function (g) { return gone.indexOf(g) < 0; });
  }

  function applyShotOverride(sh, o) {
    remember(sh);
    STATIC.forEach(function (k) { if (sh.__o[k] === undefined) delete sh[k]; else sh[k] = sh.__o[k]; });
    sh.cam = sh.__o.cam;
    sh.__fov = null;
    sh.poster = undefined;
    if (!o) return;
    ['same', 'shift', 'shiftY', 'scrim', 'show', 'rate', 'tOff'].forEach(function (k) { if (o[k] !== undefined) sh[k] = o[k]; });
    if (o.tMax !== undefined) sh.tMax = o.tMax;
    if (o.inset) {
      sh.insetLeft = o.inset.side === 'left';
      sh.insetBig = !!o.inset.big;
      if (o.inset.hidden) sh.inset = null;
    }
    if (o.poster != null) sh.poster = o.poster;
    if (o.cam) {
      if (o.cam.mode === 'keys' && LYS.V) sh.cam = keysCam(o.cam, LYS.V);
      if (o.cam.fov != null) sh.__fov = o.cam.fov;
    }
  }

  /* Hidden shots are stepped over by the keys and the page's own arrows; the panel still reaches them. */
  function hiddenShot(i) {
    var sh = LYS.shots && LYS.shots[i];
    var o = sh && LYS.stage && LYS.stage.shots && LYS.stage.shots[sh.key];
    return !!(o && o.hidden);
  }
  function stepOver(forward) {
    var f = window.__film;
    if (!f || !LYS.shots || (forward && f.phase < 2)) return false;
    var i = f.cur + (forward ? 1 : -1);
    if (!hiddenShot(i)) return false;
    while (i >= 0 && i < LYS.shots.length && hiddenShot(i)) i += forward ? 1 : -1;
    if (i >= 0 && i < LYS.shots.length) f.go(i, !forward);
    return true;
  }
  /* A hidden slide counts as deleted: the page's "03 / 30" and its progress bar count the others. */
  function counter() {
    var cnt = document.getElementById('cnt'), prog = document.getElementById('prog'), f = window.__film;
    if (!cnt || !f || !LYS.shots) return;
    var card = [], n = 0, any = false, vis = {};
    LYS.shots.forEach(function (sh, i) {
      if (i > 0 && !sh.same) n++;
      card.push(n);
      if (hiddenShot(i)) any = true; else vis[n] = 1;
    });
    if (!any) return;
    var order = Object.keys(vis).map(Number).sort(function (a, b) { return a - b; });
    var cur = card[f.cur], total = order.length;
    var k = Math.max(1, Math.min(total, order.filter(function (c) { return c <= cur; }).length));
    var text = String(k).padStart(2, '0') + ' / ' + total;
    if (cnt.textContent !== text) cnt.textContent = text;
    if (prog) prog.style.width = (k / total * 100) + '%';
  }
  var counting = false;
  function watchCounter() {
    var cnt = document.getElementById('cnt');
    if (counting || !cnt || !window.MutationObserver) return;
    counting = true;
    new MutationObserver(counter).observe(cnt, { childList: true, characterData: true, subtree: true });
    counter();
  }
  LYS.counter = function () { watchCounter(); counter(); };
  addEventListener('keydown', function (e) {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    var fwd = ['ArrowRight', ' ', 'PageDown', 'Enter'].indexOf(e.key) >= 0;
    var back = ['ArrowLeft', 'PageUp', 'Backspace'].indexOf(e.key) >= 0;
    if ((fwd || back) && stepOver(fwd)) { e.preventDefault(); e.stopImmediatePropagation(); return; }
    /* Home and End land on the first and last slide that is not hidden. */
    if ((e.key === 'Home' || e.key === 'End') && window.__film && LYS.shots) {
      var n = LYS.shots.length, j = e.key === 'Home' ? 0 : n - 1, d = e.key === 'Home' ? 1 : -1;
      while (j >= 0 && j < n && hiddenShot(j)) j += d;
      if (j >= 0 && j < n) { e.preventDefault(); e.stopImmediatePropagation(); window.__film.go(j); }
    }
  }, true);
  addEventListener('click', function (e) {
    var b = e.target && e.target.closest && e.target.closest('#bnext, #bprev');
    if (b && stepOver(b.id === 'bnext')) { e.preventDefault(); e.stopImmediatePropagation(); }
  }, true);
  /* The page also moves on at a click anywhere on the stage and at a swipe: they step over hidden slides too. */
  addEventListener('click', function (e) {
    if (e.target && e.target.id === 'gl' && stepOver(true)) { e.preventDefault(); e.stopImmediatePropagation(); }
  }, true);
  var swipeX = null;
  addEventListener('touchstart', function (e) {
    swipeX = e.touches && e.touches[0] ? e.touches[0].clientX : null;
  }, { capture: true, passive: true });
  addEventListener('touchend', function (e) {
    if (swipeX == null || !e.changedTouches || !e.changedTouches[0]) return;
    var dx = e.changedTouches[0].clientX - swipeX;
    swipeX = null;
    if (Math.abs(dx) > 50 && stepOver(dx < 0)) e.stopImmediatePropagation();
  }, true);

  window.__lysPre = function (h) {
    LYS.V = h.V;
    LYS.shots = h.shots;
    var S = LYS.stage;
    if (!S) return;
    var shots = h.shots, by = {}, ov = S.shots || {};
    shots.forEach(function (sh) { by[sh.key] = sh; });
    Object.keys(ov).forEach(function (k) {
      var b = ov[k].base;
      if (!b || by[k]) return;
      if (b === '$empty') by[k] = emptyShot(k, h.V);
      else if (by[b]) {
        var c = Object.assign({}, by[b], { key: k });
        delete c.__o;
        by[k] = c;
        if (by[b].__o) { c.__o = null; }
      }
    });
    if (S.order) {
      var out = [];
      S.order.forEach(function (k) { if (by[k]) out.push(by[k]); });
      shots.splice.apply(shots, [0, shots.length].concat(out));
    }
    shots.forEach(function (sh) { applyShot(sh, ov[sh.key]); });
    if (window.__lysResolve) return dropHidden(shots);
  };

  /* A standalone file leaves hidden slides out altogether: their shots and cards are removed before
     the player counts anything, so the counter, the progress bar, the keys, a click and a swipe
     never meet them. The deck inside the file is untouched; this happens as the page loads. */
  function dropHidden(shots) {
    var hid = shots.map(function (sh) { return !!(LYS.stage.shots && LYS.stage.shots[sh.key] && LYS.stage.shots[sh.key].hidden); });
    if (hid.every(Boolean)) {
      // Older engines ignore the hook's return value. Give those a blank scene
      // and suppress their controls too. Never let them start a hidden shot.
      shots.splice(0, shots.length, emptyShot('$blank', LYS.V));
      document.querySelectorAll('.card, .abovein').forEach(function (el) { el.remove(); });
      message('No visible slides');
      return false;
    }
    if (!hid.some(Boolean)) return;
    var group = [], g = -1;
    shots.forEach(function (sh, i) { if (i === 0 || !sh.same) g++; group.push(g); });
    var live = {};
    group.forEach(function (n, i) { if (!hid[i]) live[n] = true; });
    var renum = {}, k = 0;
    for (var n = 0; n <= g; n++) if (live[n]) renum[n] = k++;
    for (var i = shots.length - 1; i >= 0; i--) if (hid[i]) shots.splice(i, 1);
    /* A card whose first shot was dropped but which still has others starts again at its first one. */
    var seen = {};
    group = group.filter(function (n, i) { return !hid[i]; });
    shots.forEach(function (sh, i) { if (!seen[group[i]]) { seen[group[i]] = true; sh.same = false; } });
    Array.prototype.slice.call(document.querySelectorAll('.card')).forEach(function (c) {
      var n = +c.dataset.s;
      if (live[n]) c.dataset.s = String(renum[n]);
      else if (c.parentNode) c.parentNode.removeChild(c);
    });
  }


  /* "<n>:<original text>": n counts labels with the same original text, from 0. */
  function labelIds(h) {
    var T = window.__TEXT || {};
    var tr = function (s) { return Object.prototype.hasOwnProperty.call(T, s) ? T[s] : s; };
    var counts = {}, j = 0;
    h.labels.forEach(function (l) {
      if (l.__id) return;
      var orig = null;
      for (var k = j; k < SEEN.length; k++) {
        var t = tr(SEEN[k]);
        if ((t.indexOf('<') >= 0 ? l.el.innerHTML : l.el.textContent) === t) { orig = SEEN[k]; j = k + 1; break; }
      }
      if (orig === null) orig = l.el.textContent;
      var n = counts[orig] || 0;
      counts[orig] = n + 1;
      l.__orig = orig;
      l.__id = n + ':' + orig;
      l.__o = { delay: l.delay, cond: l.cond, cls: l.el.className };
    });
  }

  function applyLabels(h) {
    var S = LYS.stage || {}, ov = S.labels || {};
    h.labels.forEach(function (l) {
      var o = ov[l.__id] || {};
      l.delay = o.delay != null ? o.delay : l.__o.delay;
      l.el.className = o.cls != null ? 'lbl ' + o.cls : l.__o.cls;
      if (l.__added) l.el.classList.toggle('big', !!l.__big);
      l.cond = o.hidden ? function () { return false; } : l.__o.cond;
      l.el.style.translate = (o.dx || o.dy) ? (o.dx || 0) + 'px ' + (o.dy || 0) + 'px' : '';
    });
  }

  function addLabels(h) {
    (LYS.stage && LYS.stage.addLabels || []).forEach(function (a) {
      var g = h.groups.filter(function (x) { return x.userData && x.userData.name === a.group; })[0];
      if (!g) return;
      var el = document.createElement('div');
      el.className = 'lbl ' + (a.cls || '') + (a.big ? ' big' : '');
      if (a.text.indexOf('<') >= 0) el.innerHTML = a.text; else el.textContent = a.text;
      document.getElementById('labels').appendChild(el);
      h.labels.push({ el: el, g: g, local: LYS.V(a.local[0], a.local[1], a.local[2]), on: a.on || [], delay: a.delay || 0, cond: null, __id: a.id, __orig: a.text, __added: true, __big: !!a.big,
        __o: { delay: a.delay || 0, cond: null, cls: el.className } });
    });
  }

  function applyStill(h) {
    LYS.stillOrig = LYS.stillOrig || h.STILL.slice();
    var ov = (LYS.stage && LYS.stage.shots) || {};
    h.shots.forEach(function (sh) {
      var o = ov[sh.key];
      var want = o && o.still != null ? o.still : (o && o.base && o.base !== '$empty' ? LYS.stillOrig.indexOf(o.base) >= 0 : LYS.stillOrig.indexOf(sh.key) >= 0);
      var i = h.STILL.indexOf(sh.key);
      if (want && i < 0) h.STILL.push(sh.key);
      if (!want && i >= 0) h.STILL.splice(i, 1);
    });
  }

  /* Everything stage.json says that can change while the deck plays. */
  LYS.reapply = function () {
    applyVars();
    var h = LYS.h;
    if (!h) return;
    var ov = (LYS.stage && LYS.stage.shots) || {};
    h.shots.forEach(function (sh) { applyShot(sh, ov[sh.key]); });
    applyStill(h);
    labelIds(h);
    applyLabels(h);
    LYS.speed = (LYS.stage && LYS.stage.speed) || 1;
    var now = h.shots[h.cur];
    if (now && now.show) h.groups.forEach(function (g) { if (g.userData) g.userData.target = now.show.indexOf(g.userData.name) >= 0 ? 1 : 0; });
    LYS.counter();
  };

  window.__lysPost = function (h) {
    LYS.h = h;
    LYS.speed = (LYS.stage && LYS.stage.speed) || 1;
    var get = h.clock.getDelta.bind(h.clock);
    h.clock.getDelta = function () { return get() * LYS.speed; };
    labelIds(h);
    addLabels(h);
    /* A copied slide shows the labels of the shot it was copied from. */
    var made = (LYS.stage && LYS.stage.shots) || {};
    Object.keys(made).forEach(function (k) {
      var b = made[k].base;
      if (!b || b === '$empty' || b === k) return;
      h.labels.forEach(function (l) { if (l.on.indexOf(b) >= 0 && l.on.indexOf(k) < 0) l.on = l.on.concat(k); });
    });
    applyStill(h);
    applyLabels(h);
    LYS.counter();
    var lastTrans = null;
    (function loop() {
      var tr = h.trans, sh = h.shots[h.cur];
      var o = sh && LYS.stage && LYS.stage.shots && LYS.stage.shots[sh.key];
      if (tr && tr !== lastTrans) {
        lastTrans = tr;
        if (LYS.stage && LYS.stage.camera === 'cut') {
          // Arrive at once: a flight too short to be seen.
          tr.dur = 0.001;
          tr.lift = 0;
        } else if (o && o.travel) {
          if (o.travel.dur != null) tr.dur = o.travel.dur;
          if (o.travel.lift != null) tr.lift = o.travel.lift;
        }
      }
      var gone = (LYS.stage && LYS.stage.removed) || [];
      h.labels.forEach(function (l) {
        var out = l.g && l.g.userData && gone.indexOf(l.g.userData.name) >= 0;
        if (out !== !!l.__gone) { l.__gone = out; l.el.style.display = out ? 'none' : ''; }
      });
      var f = (sh && sh.__fov) || 38;
      if (Math.abs(h.camera.fov - f) > 0.01) {
        h.camera.fov += (f - h.camera.fov) * 0.12;
        h.camera.updateProjectionMatrix();
      }
      requestAnimationFrame(loop);
    })();
  };

  // ---------------------------------------------------------------- load

  function message(text) {
    var box = document.createElement('div');
    box.id = 'lys-message';
    box.setAttribute('role', 'status');
    box.style.cssText = 'position:fixed;inset:0;z-index:2147483647;background:white;color:#222;display:grid;place-items:center;font:24px sans-serif';
    box.textContent = text;
    var stage = document.getElementById('stage');
    if (stage) stage.style.display = 'none';
    document.body.appendChild(box);
    ['keydown', 'click', 'touchstart', 'touchend', 'hashchange'].forEach(function (type) {
      window.addEventListener(type, function (e) { e.stopImmediatePropagation(); }, true);
    });
  }

  function failure(e) {
    message('Could not load ' + e.message);
  }

  async function getJson(path, optional) {
    try {
      if (window.__lysHasMember && !window.__lysHasMember(path)) {
        if (optional) return null;
        throw new Error('required file missing from the export');
      }
      var r = await fetch(path);
      if (optional && r.status === 404) return null;
      if (!r.ok) throw new Error('HTTP ' + r.status);
      var data = await r.json();
      if (path === 'text.json' && (!data || !Array.isArray(data.slides))) throw new Error('missing slides');
      if (path === 'stage.json' && (!data || data.lythos !== 1)) throw new Error('unsupported stage format');
      return data;
    } catch (e) {
      throw new Error(path + ': ' + e.message);
    }
  }

  getJson('text.json')
    .then(function (J) {
      LYS.text = J;
      return getJson('stage.json', true).then(function (S) {
        LYS.stage = S;
        window.__TEXT = J.labels || {};
        injectStyle();
        var ui = document.getElementById('ui');
        var anchor = document.getElementById('labels');
        buildAll(ui, anchor);
        applyVars();
        var c = document.getElementById('cnt');
        if (c) c.textContent = '01 / ' + String(J.slides.length).padStart(2, '0');
        var sc = document.createElement('script');
        sc.src = 'app.js';
        document.body.appendChild(sc);
      });
    })
    .catch(failure);
})();
