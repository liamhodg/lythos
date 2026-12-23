import { Vector3 } from './three.js';

export const $ = (id) => document.getElementById(id);

/** Text shown on the stage goes through TX so text.json can replace it (labels map). */
export const TX = (s) => {
  const L = window.__TEXT;
  if (window.__SEEN) window.__SEEN.add(s);
  return L && Object.prototype.hasOwnProperty.call(L, s) ? L[s] : s;
};

export const V = (x, y, z) => new Vector3(x, y, z);
export const clamp = (x, a, b) => Math.max(a, Math.min(b, x));
export const ease = (x) => (x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2);
export const smooth = (x) => {
  x = clamp(x, 0, 1);
  return x * x * (3 - 2 * x);
};
export const fmt = (n) => Math.round(n).toLocaleString('en-US');
export const lin = (c) => Math.pow(c, 2.2);

/** The page the deck is laid out on: `#stage` (see index.html), else the window. */
const page = document.getElementById('stage');
export const SW = page ? page.offsetWidth : innerWidth;
export const SH = page ? page.offsetHeight : innerHeight;
export const stageScale = () => window.__stageScale || 1;
