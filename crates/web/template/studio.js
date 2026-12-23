// The studio: renderer, scene, camera and lights. Every option is optional.
import { createStudio } from './lib/stage.js';

createStudio({
  background: 0xf1eadb,
  fog: [140, 560],
  fov: 38,
});
