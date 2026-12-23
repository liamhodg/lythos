// The renderer, scene, camera and studio lighting. studio.js calls createStudio() once, before any
// scene module runs; scenes import `scene`, `camera` and the rest from here.
import * as THREE from './three.js';
import { $, V, SW, SH, stageScale } from './util.js';

export let renderer;
export let scene;
export let camera;
export let sun;
export let floor;
export const camTarget = V(0, 0, 0);

const DEFAULTS = {
  background: 0xf1eadb,
  fog: [140, 560],
  fov: 38,
  near: 0.5,
  far: 4000,
  hemisphere: [0xffffff, 0xcfc6b8, 1.9],
  sun: [0xfff4e6, 2.4],
  sunOffset: [-40, 80, 50],
  shadowMap: 4096,
  floor: 0xebe1cd,
};

let pixelRatio = 1;
let sunOffset = DEFAULTS.sunOffset;
const frames = { n: 0, seconds: 0 };

/** The canvas is the size of the page; draw it at the resolution it is shown at. */
function applyRatio() {
  renderer.setPixelRatio(Math.min(pixelRatio * stageScale(), 3));
  renderer.setSize(SW, SH);
}

export function createStudio(options = {}) {
  const c = { ...DEFAULTS, ...options };
  try {
    renderer = new THREE.WebGLRenderer({ canvas: $('gl'), antialias: true, powerPreference: 'high-performance' });
  } catch (e) {
    $('nogl').style.display = 'grid';
    throw e;
  }
  pixelRatio = Math.min(window.devicePixelRatio || 1, 2);
  applyRatio();
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = THREE.PCFSoftShadowMap;

  scene = new THREE.Scene();
  scene.background = new THREE.Color(c.background);
  scene.fog = new THREE.Fog(c.background, c.fog[0], c.fog[1]);
  camera = new THREE.PerspectiveCamera(c.fov, SW / SH, c.near, c.far);

  scene.add(new THREE.HemisphereLight(...c.hemisphere));
  sun = new THREE.DirectionalLight(...c.sun);
  sun.castShadow = true;
  sun.shadow.mapSize.set(c.shadowMap, c.shadowMap);
  sun.shadow.bias = -0.0006;
  sun.shadow.normalBias = 0.04;
  sun.shadow.camera.near = 1;
  sun.shadow.camera.far = 400;
  sunOffset = c.sunOffset;
  scene.add(sun);
  scene.add(sun.target);

  floor = new THREE.Mesh(new THREE.PlaneGeometry(6000, 6000), new THREE.MeshStandardMaterial({ color: c.floor, roughness: 1 }));
  floor.rotation.x = -Math.PI / 2;
  floor.position.y = -0.02;
  floor.receiveShadow = true;
  scene.add(floor);

  addEventListener('resize', applyRatio);
}

/** Keep the frame rate up on slower machines: lower the pixel ratio, and raise it again when there is room. */
export function adaptResolution(frameSeconds) {
  frames.n++;
  frames.seconds += frameSeconds;
  if (frames.n < 90) return;
  const avg = frames.seconds / 90;
  frames.n = 0;
  frames.seconds = 0;
  const top = Math.min(window.devicePixelRatio || 1, 2);
  if (avg > 0.026 && pixelRatio > 1) pixelRatio = Math.max(1, pixelRatio - 0.25);
  else if (avg < 0.012 && pixelRatio < top) pixelRatio = Math.min(top, pixelRatio + 0.25);
  else return;
  applyRatio();
}

/** The key light follows the subject; `size` is the half-width of the area that casts shadows. */
export function lightFollow(target, size) {
  const sc = sun.shadow.camera;
  if (sc.right !== size) {
    sc.left = -size;
    sc.right = size;
    sc.top = size;
    sc.bottom = -size;
    sc.updateProjectionMatrix();
  }
  sun.target.position.copy(target);
  sun.position.copy(target).add(V(...sunOffset));
}
