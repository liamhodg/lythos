// The opening shot, over an empty studio. Copy this file to start a scene of your own.
//
// A scene does three things:
//   1. makes a group (a named bundle of 3D objects that fades in and out) and fills it:
//        const m = new THREE.Mesh(new THREE.BoxGeometry(4, 4, 4), stdMat({ color: 0x6f7fc0 }));
//        track(studio, m);
//   2. adds labels that follow points of the group on screen:
//        label('a box', 'e', studio, V(0, 4, 0), ['intro'], 0.6);
//   3. exports shots: a camera path, and the groups the shot shows.
import { V } from '../lib/util.js';
import { group } from '../lib/world.js';

group('studio', V(0, 0, 0));

// `show` lists the groups to draw, `cam(t)` returns [camera position, camera target].
export const introShot = {
  key: 'intro',
  show: ['studio'],
  cam: () => [V(0, 22, 52), V(0, 1, 0)],
};
