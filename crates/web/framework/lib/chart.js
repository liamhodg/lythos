// The inset: a crisp 2D chart drawn beside the 3D scene to say exactly what the scene shows.
import { $, TX, clamp, SW, stageScale } from './util.js';
import { film } from './film.js';

const canvas = $('inset');
const ctx = canvas.getContext('2d');

/** The deck's text face, as its page declares it. */
const TEXT = getComputedStyle(document.documentElement).getPropertyValue('--body').trim() || 'Schola, serif';

export const insetFontSize = () => Math.max(14, SW * 0.0145);

/**
 * Size the inset canvas to its box and return a drawing context scaled to CSS pixels, with the
 * width, height and font size to draw with. Null when the current shot has no inset.
 */
export function insetContext() {
  if (!film.shot || !film.shot.inset) return null;
  const dpr = Math.min((devicePixelRatio || 1) * stageScale(), 3);
  if (canvas.width !== Math.round(canvas.offsetWidth * dpr)) {
    canvas.width = Math.round(canvas.offsetWidth * dpr);
    canvas.height = Math.round(canvas.offsetHeight * dpr);
  }
  const w = canvas.width / dpr;
  const h = canvas.height / dpr;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  return { g: ctx, w, h, dpr, FS: insetFontSize() };
}

const tickParts = (t) => (Array.isArray(t) ? t : [t, String(t)]);

/**
 * Draw a line chart into the inset.
 *   title, x: [min, max], y: [min, max], xt / yt: tick values (or [value, text, superscript]), xl: x label
 *   series: [{ pts: [[x, y]], c: colour, w: width, dash, fill, dots, name, lc: legend colour }]
 *   zero: draw the y = 0 line; after(g, X, Y, FS): draw more on top; rawTitle: do not translate the title
 */
export function chart(spec) {
  const c = insetContext();
  if (!c) return;
  const { g, w, h, FS } = c;
  const L = FS * 3.2;
  const R = 14 + FS * 1.3;
  const T = FS * 3.6;
  const B = FS * 2.2;
  const X = (x) => L + ((x - spec.x[0]) / (spec.x[1] - spec.x[0])) * (w - L - R);
  const Y = (y) => h - B - ((y - spec.y[0]) / (spec.y[1] - spec.y[0])) * (h - T - B);

  g.font = `italic ${FS}px ${TEXT}`;
  g.fillStyle = '#17181d';
  g.fillText(spec.rawTitle ? spec.title : TX(spec.title), 14, FS * 1.3);

  g.strokeStyle = '#17181d';
  g.lineWidth = 1;
  g.beginPath();
  g.moveTo(L, T - 6);
  g.lineTo(L, h - B);
  g.lineTo(w - R, h - B);
  g.stroke();
  if (spec.zero) {
    g.strokeStyle = '#c9c1b5';
    g.beginPath();
    g.moveTo(L, Y(0));
    g.lineTo(w - R, Y(0));
    g.stroke();
  }

  g.font = `${FS}px LMRoman, serif`;
  g.fillStyle = '#5b6070';
  g.textAlign = 'center';
  const tick = (t, x, y, align) => {
    const [, s, sup] = tickParts(t);
    g.font = `${FS}px LMRoman, serif`;
    const w1 = g.measureText(s).width;
    g.font = `${FS * 0.66}px LMRoman, serif`;
    const w2 = sup ? g.measureText(sup).width + 1 : 0;
    const x0 = align === 'center' ? x - (w1 + w2) / 2 : x - w1 - w2;
    g.textAlign = 'left';
    g.font = `${FS}px LMRoman, serif`;
    g.fillText(s, x0, y);
    if (sup) {
      g.font = `${FS * 0.66}px LMRoman, serif`;
      g.fillText(sup, x0 + w1 + 1, y - FS * 0.42);
    }
  };
  spec.xt.forEach((t) => tick(t, X(tickParts(t)[0]), h - B + FS * 1.1, 'center'));
  g.font = `${FS}px LMRoman, serif`;
  g.textAlign = 'center';
  g.fillText(TX(spec.xl), (L + w - R) / 2 + FS * 2.5, h - 4);
  spec.yt.forEach((t) => tick(t, L - 6, Y(tickParts(t)[0]) + FS * 0.35, 'right'));
  g.textAlign = 'left';

  g.save();
  g.beginPath();
  g.rect(L, T - 8, w - L - R, h - B - T + 8);
  g.clip();
  for (const s of spec.series) {
    if (s.fill) {
      const P = s.pts.filter(([, y]) => y != null && isFinite(y));
      if (P.length > 1) {
        g.fillStyle = s.fill;
        g.beginPath();
        g.moveTo(X(P[0][0]), Y(spec.y[0]));
        P.forEach(([x, y]) => g.lineTo(X(x), Y(clamp(y, spec.y[0], spec.y[1] + 1))));
        g.lineTo(X(P[P.length - 1][0]), Y(spec.y[0]));
        g.closePath();
        g.fill();
      }
      if (!s.c) continue;
    }
    g.strokeStyle = s.c;
    g.lineWidth = s.w || 2.4;
    g.setLineDash(s.dash || []);
    g.beginPath();
    let pen = false;
    for (const [x, y] of s.pts) {
      if (y == null || !isFinite(y)) {
        pen = false;
        continue;
      }
      const py = Y(clamp(y, spec.y[0] - 1, spec.y[1] + 1));
      if (pen) g.lineTo(X(x), py);
      else g.moveTo(X(x), py);
      pen = true;
    }
    g.stroke();
    g.setLineDash([]);
    if (s.dots) {
      g.fillStyle = s.c;
      for (const [x, y] of s.pts) {
        g.beginPath();
        g.arc(X(x), Y(y), FS * 0.28, 0, 6.2832);
        g.fill();
      }
    }
  }
  if (spec.after) spec.after(g, X, Y, FS);
  g.restore();

  let lx = w - R;
  g.textAlign = 'right';
  g.font = `italic ${FS}px ${TEXT}`;
  for (const s of spec.series.slice().reverse()) {
    if (!s.name) continue;
    g.fillStyle = s.lc || s.c;
    g.fillText(TX(s.name), lx, FS * 2.7);
    lx -= g.measureText(TX(s.name)).width + FS;
  }
  g.textAlign = 'left';
}
