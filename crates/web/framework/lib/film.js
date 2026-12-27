// The director: it plays a list of shots. A shot is an object:
//   key        a name, unique in the deck
//   show       names of the groups visible in this shot
//   cam(t)     [camera position, camera target] at shot time t
//   update(t, dt)   called every frame; enter() is called once when the shot starts
//   shift, shiftY   move the subject right/down of centre, as a fraction of the screen
//   scrim      0..1 veil that lets the card text read over a busy scene
//   inset      name of the 2D chart drawn beside the scene (insetLeft puts it on the left)
//   same       true when the shot continues the previous shot's card; each other shot is one card
//   still      true when the shot starts playing at once (false waits for a key); rate, tOff, tMax: shot clock
//   lift, shadow   raise the camera path; half-width of the shadowed area
// Scenes register work with onGo / onUpdate / onJump; the editor's hooks are marked lythos-hook.
import * as THREE from './three.js';
import { $, V, clamp, ease, SW, SH } from './util.js';
import { renderer, scene, camera, camTarget, adaptResolution, lightFollow } from './stage.js';
import { groups, labels } from './world.js';

export const film = {
  shots: [],
  cards: [],
  cardOf: [],
  STILL: [],
  cur: 0,
  tLocal: 0,
  tShot: 0,
  time: 0,
  phase: 2,
  trans: null,
  shiftX: 0,
  shiftY: 0,
  hold: 0.3,
  speed: 1.7,
  get shot() {
    return this.shots[this.cur];
  },
};

const goHooks = [];
const updateHooks = [];
const jumpHooks = [];

/** Run `fn(shot)` whenever a shot starts, before its enter(). */
export const onGo = (fn) => goHooks.push(fn);
/** Run `fn({ raw, dt })` every frame, right after the current shot's update(). */
export const onUpdate = (fn) => updateHooks.push(fn);
/** Run `fn()` after the editor jumps straight to the settled state of a shot. */
export const onJump = (fn) => jumpHooks.push(fn);

/** Derive a shot from another: `derive(base, 'newKey', { shift: 0.2 })`. */
export const derive = (base, key, overrides = {}) => Object.assign({}, base, { key }, overrides);

const shotTime = (sh, t) => Math.min(t * (sh.rate || 1) + (sh.tOff || 0), sh.tMax == null ? 1e9 : sh.tMax);

/** Start the film. `options.speed` is how much faster than real time the shot clocks run. */
export function play(list, options = {}) {
  film.speed = options.speed ?? film.speed;
  const shots = list;
  film.shots = shots;
  film.STILL = shots.filter((s) => s.still).map((s) => s.key);
  if (window.__lysPre && window.__lysPre({ shots, V }) === false) return; /* lythos-hook 1 */
  const count = shots.length;

  // Shots marked `same` continue the previous shot's card.
  const cardOf = film.cardOf;
  shots.forEach((sh, i) => cardOf.push(i === 0 ? 0 : cardOf[i - 1] + (sh.same ? 0 : 1)));
  const cardCount = cardOf[count - 1] + 1;
  const cards = (film.cards = [...document.querySelectorAll('.card')]);
  // Floating equations live outside the cards, so the cards' transitions never move them.
  document.querySelectorAll('.abovein').forEach((e) => ($('stage') || document.body).appendChild(e));

  function go(i, done) {
    i = clamp(i, 0, count - 1);
    const from = camera.position.clone();
    const ft = camTarget.clone();
    film.cur = i;
    film.tLocal = 0;
    const sh = shots[i];
    film.phase = film.STILL.includes(sh.key) ? 2 : 0;
    goHooks.forEach((fn) => fn(sh));
    if (sh.enter) sh.enter();
    const [p] = sh.cam(shotTime(sh, 0));
    p.y += sh.lift || 0;
    const dist = from.distanceTo(p);
    film.trans = { from, ft, k: 0, dur: clamp(dist / 200, 0.8, 1.7), lift: Math.min(dist * 0.1, 30) };
    groups.forEach((g) => (g.userData.target = sh.show.includes(g.userData.name) ? 1 : 0));
    cards.forEach((c) => c.classList.toggle('on', +c.dataset.s === cardOf[i]));
    document.querySelectorAll('.abovein').forEach((e) => e.classList.remove('on'));
    $('scrim').style.opacity = sh.scrim || 0;
    $('insetwrap').classList.toggle('on', !!sh.inset && sh.inset !== 'cmp');
    $('insetwrap').classList.toggle('big', !!sh.insetBig);
    $('prog').style.width = ((cardOf[i] + 1) / cardCount) * 100 + '%';
    $('cnt').textContent = String(cardOf[i] + 1).padStart(2, '0') + ' / ' + cardCount;
    try {
      history.replaceState(null, '', '#shot-' + (i + 1));
    } catch (e) {}
    if (done) {
      film.phase = 2;
      film.tLocal = 40;
    }
  }

  // The first click plays the shot's animation; the next one moves on.
  const next = () => {
    if (film.phase < 2) {
      film.phase = 2;
      $('play').classList.remove('on');
    } else go(film.cur + 1);
  };
  const prev = () => go(film.cur - 1, true);
  const fullscreen = () => {
    try {
      if (document.fullscreenElement) document.exitFullscreen();
      else document.documentElement.requestFullscreen();
    } catch (e) {}
  };

  addEventListener('keydown', (e) => {
    if (['ArrowRight', ' ', 'PageDown', 'Enter'].includes(e.key)) {
      e.preventDefault();
      next();
    } else if (['ArrowLeft', 'PageUp', 'Backspace'].includes(e.key)) {
      e.preventDefault();
      prev();
    } else if (e.key === 'f' || e.key === 'F') fullscreen();
    else if (e.key === 'Home') go(0);
    else if (e.key === 'End') go(count - 1);
  });
  $('bnext').addEventListener('click', (e) => {
    e.stopPropagation();
    next();
  });
  $('bprev').addEventListener('click', (e) => {
    e.stopPropagation();
    prev();
  });
  $('bfs').addEventListener('click', (e) => {
    e.stopPropagation();
    fullscreen();
  });
  $('gl').addEventListener('click', next);
  let touchX = null;
  addEventListener('touchstart', (e) => (touchX = e.touches[0].clientX), { passive: true });
  addEventListener('touchend', (e) => {
    if (touchX == null) return;
    const dx = e.changedTouches[0].clientX - touchX;
    if (Math.abs(dx) > 50) (dx < 0 ? next : prev)();
    touchX = null;
  });
  addEventListener('hashchange', () => {
    const m = /shot-(\d+)/.exec(location.hash);
    if (m && +m[1] - 1 !== film.cur) go(+m[1] - 1);
  });

  const clock = new THREE.Clock();
  const tmp = V(0, 0, 0);
  let started = false;

  function frame() {
    const raw = Math.min(clock.getDelta(), 0.05);
    const dt = raw * film.speed;
    film.time += dt;
    if (film.phase === 2) film.tLocal += dt;
    else {
      film.tLocal = Math.min(film.hold, film.tLocal + dt);
      if (film.tLocal >= film.hold && film.phase === 0) film.phase = 1;
    }
    $('play').classList.toggle('on', film.phase === 1 && !film.trans);
    adaptResolution(raw);

    const sh = shots[film.cur];
    const t = (film.tShot = shotTime(sh, film.tLocal));
    if (sh.update) sh.update(t, dt);
    updateHooks.forEach((fn) => fn({ raw, dt }));

    const [p, tg] = sh.cam(t);
    p.y += sh.lift || 0;
    tg.y += sh.lift || 0;
    const trans = film.trans;
    if (trans) {
      trans.k += raw / trans.dur;
      const k = ease(clamp(trans.k, 0, 1));
      camera.position.lerpVectors(trans.from, p, k);
      camera.position.y += Math.sin(Math.PI * k) * trans.lift;
      camTarget.lerpVectors(trans.ft, tg, k);
      if (trans.k >= 1) film.trans = null;
    } else {
      camera.position.copy(p);
      camTarget.copy(tg);
    }
    camera.lookAt(camTarget);

    film.shiftX += ((sh.shift || 0) - film.shiftX) * Math.min(1, raw * 3);
    film.shiftY += ((sh.shiftY || 0) + (sh.inset && !sh.insetLeft ? 0.07 : 0) - film.shiftY) * Math.min(1, raw * 3);
    if ((Math.abs(film.shiftX) > 1e-3 || Math.abs(film.shiftY) > 1e-3)) {
      camera.setViewOffset(SW, SH, -film.shiftX * SW, film.shiftY * SH, SW, SH);
    } else camera.clearViewOffset();
    lightFollow(camTarget, sh.shadow || 45);

    groups.forEach((g) => {
      const u = g.userData;
      u.op += clamp(u.target - u.op, -raw * 2.4, raw * 2.4);
      g.visible = u.op > 0.002;
      u.mats.forEach((m) => {
        const v = u.op * (m.userData.max == null ? 1 : m.userData.max);
        if (m.uniforms && m.uniforms.uOp) m.uniforms.uOp.value = v;
        else m.opacity = v;
      });
    });

    const W = SW;
    const H = SH;
    labels.forEach((l) => {
      const on = !film.trans && l.on.includes(sh.key) && t > l.delay && (!l.cond || l.cond());
      l.el.classList.toggle('on', on);
      if (!on) return;
      tmp.copy(l.local).multiply(l.g.scale).add(l.g.position).project(camera);
      if (tmp.z > 1) {
        l.el.classList.remove('on');
        return;
      }
      l.el.style.transform = `translate(${(((tmp.x + 1) / 2) * W).toFixed(1)}px, ${(((1 - tmp.y) / 2) * H).toFixed(1)}px) translate(-50%, -50%)`;
    });

    // Move the inset panel to its side only once it has faded out, so it never jumps across the screen.
    const wrap = $('insetwrap');
    const wantLeft = !!sh.insetLeft;
    if (wrap.classList.contains('left') !== wantLeft) {
      if (parseFloat(getComputedStyle(wrap).opacity) < 0.02) {
        wrap.classList.toggle('left', wantLeft);
        if (sh.inset && sh.inset !== 'cmp' && !sh.insetSelf) wrap.classList.add('on');
      } else wrap.classList.remove('on');
    }

    renderer.render(scene, camera);
    if (!started) {
      started = true;
      $('load').classList.add('gone');
    }
    requestAnimationFrame(frame);
  }

  window.__lys = { /* lythos-hook 1 */
    shots,
    groups,
    labels,
    cards,
    camera,
    camTarget,
    renderer,
    clock,
    STILL: film.STILL,
    go,
    get cur() {
      return film.cur;
    },
    set cur(v) {
      film.cur = v;
    },
    get t() {
      return film.tLocal;
    },
    set t(v) {
      film.tLocal = v;
    },
    get phase() {
      return film.phase;
    },
    set phase(v) {
      film.phase = v;
    },
    get trans() {
      return film.trans;
    },
    set trans(v) {
      film.trans = v;
    },
    get shiftX() {
      return film.shiftX;
    },
    set shiftX(v) {
      film.shiftX = v;
    },
    get shiftY() {
      return film.shiftY;
    },
    set shiftY(v) {
      film.shiftY = v;
    },
  };
  if (window.__lysPost) window.__lysPost(window.__lys); /* lythos-hook 1 */

  const first = /shot-(\d+)/.exec(location.hash);
  go(first ? clamp(+first[1] - 1, 0, count - 1) : 0);
  film.trans.k = 1;
  requestAnimationFrame(frame);

  window.__film = {
    go,
    get cur() {
      return film.cur;
    },
    get phase() {
      return film.phase;
    },
    get t() {
      return film.tLocal;
    },
    setT(t) {
      film.phase = 2;
      film.tLocal = t;
    },
    // For checking frames: jump to the settled state of shot i at time t.
    jump(i, t) {
      go(i);
      film.phase = 2;
      film.trans = null;
      film.tLocal = t;
      const sh = shots[film.cur];
      film.shiftX = sh.shift || 0;
      film.shiftY = sh.shiftY || 0;
      groups.forEach((g) => (g.userData.op = g.userData.target));
      jumpHooks.forEach((fn) => fn());
    },
  };
}
