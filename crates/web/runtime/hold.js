
/**
 * @fileoverview "On key" slide animation gate (`hold.js`).
 *
 * Concatenated with `lythos.js` in `lythos_web::RUNTIME_JS` and injected alongside `shim.js` so
 * both the live editor and exported decks freeze CSS animations, transitions, Web Animations
 * (`element.animate`), SVG SMIL, media playback, and 3D frame-driven motion on On-key slides
 * until the presenter advances the key.
 */
(function () {
  'use strict';
  if (window.__lysHold) return;
  window.__lysHold = true;

  var held = false, wasOn = [], anims = new Map(), media = new Map(), svgs = [], frames = [], stills = new Map(), sheet = null;
  var wrapped = null;

  function each(sel, f) { Array.prototype.forEach.call(document.querySelectorAll(sel), f); }

  /* The slide appearing is not its animation: the card and its direct parts may fade and slide in,
     briefly. Engine furniture outside the cards (labels, the chart panel) may too. */
  function arriving(a, el) {
    if (a.effect.pseudoElement) return false;
    if (!(a.effect.getComputedTiming().endTime <= 1500)) return false;
    var card = el.closest('.card');
    if (typeof CSSTransition !== 'undefined' && a instanceof CSSTransition) {
      if (!card) return true;
      return (el === card || el.parentElement === card) && /^(opacity|transform|translate|visibility)$/.test(a.transitionProperty);
    }
    return el === card;
  }

  function holdAnimations(keep) {
    document.getAnimations().forEach(function (a) {
      var el = a.effect && a.effect.target;
      if (!el || el.id === 'play' || el.id === 'load') return;
      if (!anims.has(a)) {
        if (arriving(a, el)) return;
        anims.set(a, a.playState !== 'paused');
        a.pause();
        if (!keep) a.currentTime = 0;
      } else if (a.playState === 'running') a.pause();
    });
  }

  function holdMedia() {
    each('video,audio', function (v) {
      if (!media.has(v)) {
        media.set(v, !v.paused || v.autoplay);
        try { v.currentTime = 0; } catch (e) {}
      }
      if (!v.paused) v.pause();
    });
  }

  function holdSvg() {
    each('svg', function (s) {
      if (s.ownerSVGElement || svgs.indexOf(s) >= 0 || !s.querySelector('animate,animateTransform,animateMotion,set')) return;
      s.pauseAnimations();
      s.setCurrentTime(0);
      svgs.push(s);
    });
  }

  /* A moving picture shows its first frame: what a canvas draws from one. */
  function holdImages() {
    var css = 'html.lys-held .card.on iframe{visibility:hidden!important}\n';
    each('img', function (img) {
      var src = img.getAttribute('src') || '';
      if (!/\.(gif|apng|webp)($|[?#])|^data:image\/(gif|apng|webp)/i.test(src)) return;
      var still = stills.get(src);
      if (!still && img.complete && img.naturalWidth) {
        try {
          var c = document.createElement('canvas');
          c.width = img.naturalWidth;
          c.height = img.naturalHeight;
          c.getContext('2d').drawImage(img, 0, 0);
          still = c.toDataURL();
          stills.set(src, still);
        } catch (e) {}
      }
      var sel = 'html.lys-held img[src="' + src.replace(/["\\]/g, '\\$&') + '"]';
      css += sel + (still ? '{content:url(' + still + ')!important}\n' : '{visibility:hidden!important}\n');
    });
    each('.card.on iframe', function (f) { if (frames.indexOf(f) < 0) frames.push(f); });
    if (!sheet) sheet = document.createElement('style');
    if (!sheet.parentNode) document.head.appendChild(sheet);
    if (sheet.textContent !== css) sheet.textContent = css;
  }

  /* Start a card's CSS animations over, including any that ran while it could not be seen. */
  function rewind(card) {
    var off = document.createElement('style');
    off.textContent = '.lys-rewind *,.lys-rewind *::before,.lys-rewind *::after{animation:none!important}';
    document.head.appendChild(off);
    card.classList.add('lys-rewind');
    document.getAnimations();
    card.classList.remove('lys-rewind');
    off.remove();
  }

  function release() {
    held = false;
    document.documentElement.classList.remove('lys-held');
    if (sheet) sheet.remove();
    anims.forEach(function (running, a) {
      // A picture being taken may already have run it to the end.
      if (running && a.playState === 'paused') a.play();
    });
    anims.clear();
    media.forEach(function (played, v) {
      if (!played) return;
      var p = v.play();
      if (p && p.catch) p.catch(function () {});
    });
    media.clear();
    svgs.forEach(function (s) { s.setCurrentTime(0); s.unpauseAnimations(); });
    svgs = [];
    // An embedded page cannot be stopped from outside, so it starts again, now.
    frames.forEach(function (f) {
      if (f.hasAttribute('srcdoc')) f.srcdoc = f.srcdoc;
      else if (f.getAttribute('src')) f.setAttribute('src', f.getAttribute('src'));
    });
    frames = [];
  }

  /* The camera has finished travelling to a shot that waits: from here the frame time is zero, so
     motion that does not follow the shot's own clock stands still too. */
  function arrived(h) {
    if (h.phase !== 1 || h.trans) return false;
    var sh = h.shots[h.cur] || {};
    var x = sh.shift || 0, y = (sh.shiftY || 0) + (sh.inset && !sh.insetLeft ? 0.07 : 0);
    if (Math.abs((h.shiftX || 0) - x) > 0.002 || Math.abs((h.shiftY || 0) - y) > 0.002) return false;
    return (h.groups || []).every(function (g) { var u = g.userData; return !u || u.op === undefined || Math.abs(u.op - u.target) < 0.002; });
  }

  function tick() {
    requestAnimationFrame(tick);
    var h = window.__lys;
    if (!h || !h.shots) return;
    if (h.clock && wrapped !== h.clock) {
      wrapped = h.clock;
      var get = h.clock.getDelta.bind(h.clock);
      h.clock.getDelta = function () { var d = get(); return arrived(window.__lys) ? 0 : d; };
    }
    var on = Array.prototype.slice.call(document.querySelectorAll('.card.on'));
    if (h.phase < 2) {
      var changed = on.some(function (c) { return wasOn.indexOf(c) < 0; });
      // A shot that carries on with the card before it freezes what has already played.
      var keep = !held && on.length > 0 && !changed;
      if (changed) {
        if (held) release();
        on.forEach(rewind);
      }
      held = true;
      document.documentElement.classList.add('lys-held');
      holdImages();
      holdAnimations(keep);
      holdMedia();
      holdSvg();
    } else if (held) release();
    wasOn = on;
  }

  requestAnimationFrame(tick);
})();
