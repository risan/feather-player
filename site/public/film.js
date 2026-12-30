// The film of the demo: feathers come down over a lake, one a minute, while it gets dark. Each picture
// depends only on the time, so the seek bar can go anywhere.
"use strict";

window.film = (() => {
  const LENGTH = 480;
  /** Seconds that one feather takes to fall, land and drift away. */
  const FALL = 62;
  /** The drawn feather of each canvas, in its size. */
  const feathers = new WeakMap();

  const hash = (n) => {
    const s = Math.sin(n * 127.1) * 43758.5453;
    return s - Math.floor(s);
  };
  const noise = (x) => {
    const i = Math.floor(x);
    const f = x - i;
    return hash(i) + (hash(i + 1) - hash(i)) * f * f * (3 - 2 * f);
  };
  const ridge = (x, k) => noise(x * 1.3 + k * 31) * 0.6 + noise(x * 3.1 + k * 17) * 0.27 + noise(x * 9 + k * 7) * 0.09 + noise(x * 31 + k) * 0.04;
  const clamp = (v) => Math.min(1, Math.max(0, v));
  const ease = (a, b, t) => {
    const v = clamp((t - a) / (b - a));
    return v * v * (3 - 2 * v);
  };
  const mix = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
  const rgb = (c, a = 1) => `rgba(${c.map(Math.round).join()},${a})`;

  // Sky, light and hills at the start and at the end.
  const DAY = { top: [64, 96, 128], mid: [214, 158, 118], low: [255, 214, 158], far: [150, 134, 140], near: [34, 38, 48] };
  const NIGHT = { top: [14, 20, 40], mid: [84, 66, 98], low: [226, 134, 98], far: [72, 66, 92], near: [10, 12, 20] };

  // Where the feather is: x and y from 0 to 1, its angle, and how much of its flat side shows.
  const place = (t) => {
    const fall = clamp(t / 54);
    const swing = t * 0.86;
    const calm = 1 - ease(47, 54, t);
    const x = 0.53 + 0.2 * Math.sin(swing) * calm * (0.55 + 0.45 * Math.sin(t * 0.13 + 1)) - 0.05 * (1 - calm);
    const y = -0.16 + 0.945 * Math.pow(fall, 0.93) - 0.045 * Math.cos(swing * 2) * calm;
    return {
      x,
      y,
      angle: (0.5 * Math.cos(swing) + 0.08 * Math.sin(t * 2.3)) * calm - 0.05 * (1 - calm),
      flat: 0.62 + 0.38 * Math.sin(swing * 0.5 + 0.8) * calm - 0.3 * (1 - calm),
      afloat: 1 - calm,
    };
  };

  const draw = (canvas, time) => {
    const pen = canvas.getContext("2d");
    const w = canvas.width;
    const h = canvas.height;
    const t = Math.min(LENGTH, Math.max(0, time));
    const late = ease(0, LENGTH, t);
    const fall = t % FALL;
    const c = Object.fromEntries(Object.keys(DAY).map((key) => [key, mix(DAY[key], NIGHT[key], late)]));
    const water = h * 0.735;
    const drift = t * 0.0075;

    // A window that has no size yet still needs a feather of some size.
    const size = Math.max(2, Math.round(Math.min(w, h * 1.78) * 0.4));

    if (!feathers.has(canvas) || feathers.get(canvas).size !== size) {
      feathers.set(canvas, { size, picture: makeFeather(size) });
    }

    const feather = feathers.get(canvas);

    const sky = pen.createLinearGradient(0, 0, 0, water);
    sky.addColorStop(0, rgb(c.top));
    sky.addColorStop(0.62, rgb(c.mid));
    sky.addColorStop(1, rgb(c.low));
    pen.globalAlpha = 1;
    pen.fillStyle = sky;
    pen.fillRect(0, 0, w, water + 1);

    for (let i = 0; i < 70; i++) {
      const glow = late * (0.35 + 0.65 * hash(i + 3)) * (0.75 + 0.25 * Math.sin(t * 1.6 + i)) - 0.28;

      if (glow > 0) {
        pen.fillStyle = `rgba(255,244,226,${glow})`;
        pen.beginPath();
        pen.arc(hash(i) * w, hash(i + 90) * h * 0.4, w * (0.0005 + 0.0008 * hash(i + 40)), 0, 7);
        pen.fill();
      }
    }

    const sunX = w * 0.3;
    const sunY = water - h * (0.3 - 0.33 * late);
    const halo = pen.createRadialGradient(sunX, sunY, 0, sunX, sunY, w * 0.42);
    halo.addColorStop(0, rgb([255, 226, 170], 0.75 - 0.35 * late));
    halo.addColorStop(0.18, rgb([255, 196, 130], 0.32));
    halo.addColorStop(1, rgb([255, 180, 120], 0));
    pen.fillStyle = halo;
    pen.fillRect(0, 0, w, water);
    pen.fillStyle = rgb(mix([255, 240, 206], [255, 176, 112], late));
    pen.beginPath();
    pen.arc(sunX, sunY, w * 0.032, 0, 7);
    pen.fill();

    // Long thin clouds.
    for (let i = 0; i < 9; i++) {
      const cx = ((hash(i + 11) * 1.5 + drift * (0.6 + hash(i))) % 1.5) * w - w * 0.25;
      const cy = h * (0.13 + 0.36 * hash(i + 23));
      const long = w * (0.1 + 0.2 * hash(i + 5));
      const cloud = pen.createRadialGradient(0, 0, 0, 0, 0, long);
      cloud.addColorStop(0, rgb(mix(c.low, [255, 236, 214], 0.35), 0.3));
      cloud.addColorStop(1, rgb(c.low, 0));
      pen.save();
      pen.translate(cx, cy);
      pen.scale(1, 0.055 + 0.05 * hash(i + 2));
      pen.fillStyle = cloud;
      pen.fillRect(-long, -long, long * 2, long * 2);
      pen.restore();
    }

    const LAYERS = 5;

    for (let k = 0; k < LAYERS; k++) {
      const depth = k / (LAYERS - 1);
      const high = h * (0.31 - 0.2 * depth);
      const step = Math.max(2, w / 520);
      const fill = pen.createLinearGradient(0, water - high, 0, water);
      const tint = mix(c.far, c.near, Math.pow(depth, 0.8));
      fill.addColorStop(0, rgb(tint));
      fill.addColorStop(1, rgb(mix(tint, c.low, 0.34 * (1 - depth) + 0.04)));
      pen.fillStyle = fill;
      pen.beginPath();
      pen.moveTo(0, water);

      for (let x = 0; x <= w + step; x += step) {
        const at = x / w + drift * (0.25 + depth * 2.2);
        const trees = depth > 0.7 ? Math.abs(noise(at * 170 + k) - 0.4) * h * 0.022 : 0;
        const valley = 1 - 0.55 * Math.exp(-Math.pow((x / w - 0.32) / 0.2, 2)) * (0.4 + depth * 0.6);
        pen.lineTo(x, water - high * ridge(at * (1.5 + depth), k + 1) * 1.25 * valley - trees);
      }

      pen.lineTo(w, water);
      pen.fill();
    }

    // The lake shows the sky upside down, with ripples.
    const lake = pen.createLinearGradient(0, water, 0, h);
    lake.addColorStop(0, rgb(mix(c.low, c.near, 0.38)));
    lake.addColorStop(0.35, rgb(mix(c.mid, c.near, 0.5)));
    lake.addColorStop(1, rgb(mix(c.top, [6, 8, 14], 0.5)));
    pen.fillStyle = lake;
    pen.fillRect(0, water, w, h - water);

    for (let i = 0; i < 150; i++) {
      const near = Math.pow(i / 150, 1.7);
      const y = water + (h - water) * near + 1;
      const beside = (hash(i + 400) - 0.5) * (0.07 + near * 0.3);
      const shine = 0.4 * (1 - near * 0.65) * (0.5 + 0.5 * Math.sin(t * (1.1 + hash(i)) + i * 2.4));
      const long = w * (0.012 + 0.05 * hash(i + 77)) * (0.6 + near);
      pen.fillStyle = rgb(mix([255, 214, 152], [255, 164, 110], late), shine);
      pen.fillRect(sunX + beside * w - long / 2, y, long, Math.max(1, h * 0.0022 * (0.6 + near * 1.6)));
    }

    const at = place(fall);
    const x = at.x * w;
    const y = at.y * h;
    const rest = 0.785 * h;

    // Rings on the water from where it lands.
    if (fall > 51.5) {
      for (let i = 0; i < 4; i++) {
        const age = fall - 52.2 - i * 0.9;

        if (age > 0) {
          const wide = w * 0.05 * Math.pow(age, 0.72) + w * 0.05;
          pen.strokeStyle = `rgba(255,220,176,${0.5 * Math.exp(-age * 0.36) * (1 - ease(59, FALL, fall))})`;
          pen.lineWidth = Math.max(1, w * 0.0012);
          pen.beginPath();
          pen.ellipse(x, rest + h * 0.012, wide, wide * 0.16, 0, 0, 7);
          pen.stroke();
        }
      }
    }

    const gone = ease(59, FALL, fall);

    const put = (sink, alpha) => {
      pen.save();
      pen.globalAlpha = alpha * (1 - gone);
      pen.translate(x, sink);
      pen.scale(1, sink > y ? -0.45 : 1);
      pen.rotate(at.angle - 0.22 * (1 - at.afloat));
      pen.scale(1, at.flat);
      pen.drawImage(feather.picture, -feather.size * 0.55, -feather.picture.height * 0.53);
      pen.restore();
    };

    // Its reflection comes up to meet it.
    const below = water + (water - y) * 0.34 + h * 0.075;

    if (below < h * 1.1 && y < rest + 1) {
      pen.save();
      pen.beginPath();
      pen.rect(0, water, w, h);
      pen.clip();
      put(below, 0.3 * (1 - at.afloat * 0.4));
      pen.restore();
    }

    put(y, 1);

    // The light of the evening on the feather and at the edges of the picture.
    const edge = pen.createRadialGradient(w / 2, h * 0.48, h * 0.45, w / 2, h * 0.5, w * 0.68);
    edge.addColorStop(0, "rgba(8,8,16,0)");
    edge.addColorStop(1, `rgba(8,8,16,${0.34 + 0.16 * late})`);
    pen.fillStyle = edge;
    pen.fillRect(0, 0, w, h);
  };

  /** Gives a canvas as many pixels as it has on the screen, up to a limit that a slow PC can draw. */
  const fit = (canvas) => {
    const scale = Math.min(1.5, devicePixelRatio);
    const w = Math.round(canvas.clientWidth * scale);
    const h = Math.round(canvas.clientHeight * scale);

    if (w && (canvas.width !== w || canvas.height !== h)) {
      canvas.width = w;
      canvas.height = h;
    }
  };

  return { LENGTH, FALL, draw, fit };
})();
