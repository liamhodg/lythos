# Deck

Made with Lythos. The slide text is in `text.json`, and the 3D scenes are the files below. There is no
build step: edit a file and reload.

    main.js          starts everything: the studio, then the shots
    studio.js        renderer, camera, lights, background
    shots.js         the running order: which shot plays after which
    scenes/*.js      one file per scene: its objects, its labels, its shots
    lib/             the framework (three.js and small helpers), rarely touched

A scene file makes a group of objects, adds labels, and exports shots (see `scenes/example.js`).
To add a scene: copy that file, change it, import its shots in `shots.js`. A shot can start from
another with `derive(base, 'key', { shift: 0.2 })`, and `still: true` starts it at once instead of waiting for a key press.

To use the files outside Lythos, serve this folder (`python3 -m http.server 8000`) and open
`index.html`, since opening the file directly does not work for module scripts. Keys: → / space / Enter
next, ← back, F fullscreen, Home / End first / last. `index.html#shot-3` opens the third shot.

The page has a fixed size (`data-size` on `#stage` in `index.html`) and is scaled to fit any window.
Size things in px or `cqw`/`cqh`. Code gets the page's size as `SW` and `SH` from `lib/util.js`.
