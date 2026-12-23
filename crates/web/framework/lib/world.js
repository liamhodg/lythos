// Scene groups and the 3D-anchored labels. A scene creates a group, adds its objects with track(),
// and shots decide which groups are shown.
import * as THREE from './three.js';
import { $, TX } from './util.js';
import { scene } from './stage.js';

export const groups = [];
export const labels = [];

/** A named set of objects at `origin`. Shots list the names they show; the group fades in and out. */
export function group(name, origin) {
  const g = new THREE.Group();
  g.position.copy(origin);
  g.userData = { name, op: 0, target: 0, mats: [] };
  scene.add(g);
  groups.push(g);
  return g;
}

/** Add an object to a group; its materials fade with the group (see `material.userData.max`). */
export function track(g, obj, shadow = true) {
  g.add(obj);
  if (obj.isMesh) {
    obj.castShadow = shadow;
    obj.receiveShadow = true;
  }
  const m = obj.material;
  for (const mm of Array.isArray(m) ? m : [m]) if (!g.userData.mats.includes(mm)) g.userData.mats.push(mm);
  return obj;
}

/**
 * A text label that follows a point of a group on screen.
 *   text   the label (HTML if it contains "<"); text.json can replace it
 *   cls    CSS classes: '' plain, 'e' emphasis, 'c' accent, 'tick' axis tick, 'big', 'title'
 *   g      the group it belongs to; local is the point in that group
 *   on     shot keys it shows in, after `delay` seconds; cond() can hide it further
 */
export function label(text, cls, g, local, on, delay = 0, cond) {
  const el = document.createElement('div');
  el.className = 'lbl ' + (cls || '');
  const tx = TX(text);
  if (tx.includes('<')) el.innerHTML = tx;
  else el.textContent = tx;
  $('labels').appendChild(el);
  labels.push({ el, g, local, on, delay, cond });
  return el;
}
