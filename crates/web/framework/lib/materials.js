import * as THREE from './three.js';

const DITHER = `#include <alphatest_fragment>
  { const float B[16] = float[16](0.,8.,2.,10.,12.,4.,14.,6.,3.,11.,1.,9.,15.,7.,13.,5.);
    ivec2 q = ivec2(mod(gl_FragCoord.xy, 4.0)); if (diffuseColor.a < (B[q.x + 4 * q.y] + 0.5) / 16.0) discard; diffuseColor.a = 1.0; }`;

/**
 * The deck's standard surface material. Options:
 *   dither       ordered-dither transparency, so overlapping sheets sort without blending
 *   reveal       discard fragments whose aS attribute is beyond the uReveal uniform
 *   color, rough, side, vertexColors, op
 * `material.userData.max` is the opacity the group fade scales to; `userData.uRev` is the reveal uniform.
 */
export function stdMat({ dither = false, color = 0xffffff, vertexColors = false, reveal = false, rough = 0.62, side = THREE.DoubleSide, op = 1 } = {}) {
  const m = new THREE.MeshStandardMaterial({ color, roughness: rough, metalness: 0, side, vertexColors, transparent: !dither, opacity: 0 });
  m.userData.max = op;
  m.userData.uRev = { value: 99 };
  m.customProgramCacheKey = () => `t${dither ? 1 : 0}r${reveal ? 1 : 0}`;
  m.onBeforeCompile = (sh) => {
    sh.uniforms.uReveal = m.userData.uRev;
    if (dither) sh.fragmentShader = sh.fragmentShader.replace('#include <alphatest_fragment>', DITHER);
    if (reveal) {
      sh.vertexShader = 'attribute float aS;\nvarying float vS;\n' + sh.vertexShader.replace('#include <begin_vertex>', '#include <begin_vertex>\nvS = aS;');
      sh.fragmentShader = 'uniform float uReveal;\nvarying float vS;\n' + sh.fragmentShader.replace('void main() {', 'void main() {\nif (vS > uReveal) discard;');
    }
  };
  return m;
}

/** An unlit, flat-coloured material. */
export const flat = (color, op = 1) => {
  const m = new THREE.MeshBasicMaterial({ color, transparent: true, opacity: 0, depthWrite: op >= 1, side: THREE.DoubleSide });
  m.userData.max = op;
  return m;
};

/**
 * A strip of quads following a polyline. `mesh.userData.set(points)` moves it to [x, y, z] points.
 * `up` is how the strip is widened: 'y' (a vertical band), 'n' (flat, perpendicular to the path) or anything else (flat, along z).
 */
export function ribbon(n, mat, width = 0.12, up = 'y') {
  const g = new THREE.BufferGeometry();
  const pos = new Float32Array(n * 2 * 3);
  const idx = [];
  for (let i = 0; i < n - 1; i++) {
    const a = i * 2;
    idx.push(a, a + 1, a + 2, a + 1, a + 3, a + 2);
  }
  g.setAttribute('position', new THREE.BufferAttribute(pos, 3));
  g.setIndex(idx);
  const mesh = new THREE.Mesh(g, mat);
  mesh.frustumCulled = false;
  mesh.userData.set = (pts) => {
    for (let i = 0; i < n; i++) {
      const p = pts[Math.min(i, pts.length - 1)];
      if (up === 'y') {
        pos.set([p[0], p[1] - width / 2, p[2], p[0], p[1] + width / 2, p[2]], i * 6);
      } else if (up === 'n') {
        const p0 = pts[Math.max(0, Math.min(i, pts.length - 1) - 1)];
        const p1 = pts[Math.min(pts.length - 1, i + 1)];
        const tx = p1[0] - p0[0];
        const tz = p1[2] - p0[2];
        const l = Math.hypot(tx, tz) || 1;
        const nx = (-tz / l) * width / 2;
        const nz = (tx / l) * width / 2;
        pos.set([p[0] - nx, p[1], p[2] - nz, p[0] + nx, p[1], p[2] + nz], i * 6);
      } else {
        pos.set([p[0], p[1], p[2] - width / 2, p[0], p[1], p[2] + width / 2], i * 6);
      }
    }
    g.attributes.position.needsUpdate = true;
    g.computeBoundingSphere();
  };
  return mesh;
}
