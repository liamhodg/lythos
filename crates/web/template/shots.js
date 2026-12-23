// The running order. Each scene file exports its shots; list them here in the order they play.
import { play } from './lib/film.js';
import { introShot } from './scenes/example.js';

play([introShot]);
