// Draws one feather, barb by barb. It lies from left (quill) to right (tip) and is `length` long,
// with the quill at 0, 0. The same numbers every time, so that the film can be drawn at any moment.
"use strict";

window.makeFeather = (length) => {
  let seed = 7;
  const random = () => {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647;
  };
  const mix = (a, b, t) => a.map((value, i) => value + (b[i] - value) * t);
  const smooth = (a, b, x) => {
    const t = Math.min(1, Math.max(0, (x - a) / (b - a)));
    return t * t * (3 - 2 * t);
  };

  const canvas = document.createElement("canvas");
  canvas.width = Math.round(length * 1.15);
  canvas.height = Math.round(length * 0.5);
  const pen = canvas.getContext("2d");
  pen.translate(length * 0.03, canvas.height * 0.53);
  pen.lineCap = "round";

  const cream = [250, 238, 214];
  const amber = [226, 148, 54];
  const brown = [74, 42, 24];
  const shaft = (u) => -Math.sin(Math.PI * Math.min(1, u * 0.96)) * length * 0.055;

  // The gaps where barbs have come apart: where on the feather, on which side, how wide.
  const gaps = [[0.36, 1, 0.022], [0.6, 1, 0.03], [0.8, 1, 0.016], [0.47, -1, 0.02], [0.72, -1, 0.024]];

  const barb = (u, side) => {
    const down = 1 - smooth(0.17, 0.3, u);
    const body = Math.pow(Math.sin(Math.PI * Math.min(1, Math.max(0.02, (u - 0.1) / 0.915))), 0.5);
    let reach = length * (side > 0 ? 0.185 : 0.115) * body * (0.985 + random() * 0.03);
    let lean = 0.62 - 0.3 * smooth(0.55, 1, u) + (random() - 0.5) * 0.03;

    for (const [at, where, width] of gaps) {
      if (side === where && Math.abs(u - at) < width) {
        const near = (u - at) / width;
        lean += near < 0 ? 0.16 * (1 + near) : -0.13 * (1 - near);
        reach *= 0.94;
      }
    }

    if (down > 0) {
      lean += (random() - 0.35) * 0.9 * down;
      reach *= 1 - down * (0.25 + random() * 0.35);
    }

    const x = u * length;
    const y = shaft(u);
    const steps = 20;
    let px = x;
    let py = y;

    for (let i = 1; i <= steps; i++) {
      const t = i / steps;
      const bend = lean * (1 - 0.45 * t) + (down > 0 ? Math.sin(t * 9 + u * 200) * 0.25 * down : 0);
      const nx = px + (Math.cos(bend) * reach) / steps * 0.95;
      const ny = py + (side * Math.sin(bend) * reach) / steps * 1.42;

      // Bars across the vane, soft at the edges, and a dark tip.
      const along = (px / length) * 6.1 + t * 0.35 * side;
      const bar = smooth(0.62, 0.84, 0.5 + 0.5 * Math.sin(along * Math.PI * 2)) * smooth(0.3, 0.42, u);
      let ink = mix(cream, amber, smooth(0.22, 0.62, u) * (0.72 + 0.28 * t));
      ink = mix(ink, brown, Math.max(bar * 0.8, smooth(0.9, 0.99, px / length) * 0.9));
      ink = mix(ink, side > 0 ? [255, 246, 228] : brown, side > 0 ? 0.1 * (1 - t) : 0.13);
      const light = (random() - 0.5) * 16;
      pen.strokeStyle = `rgba(${ink.map((v) => Math.round(v + light)).join()},${0.9 - down * 0.45})`;
      pen.lineWidth = length * (0.0031 - 0.0014 * t);
      pen.beginPath();
      pen.moveTo(px, py);
      pen.lineTo(nx, ny);
      pen.stroke();
      px = nx;
      py = ny;
    }
  };

  const count = Math.round(length * 0.62);

  for (let i = 0; i < count; i++) {
    const u = 0.13 + 0.855 * (i / count);
    barb(u, -1);
    barb(u, 1);
  }

  // The quill, thinner towards the tip.
  for (let i = 0; i < 160; i++) {
    const u = i / 160;
    pen.strokeStyle = `rgb(${mix([252, 244, 226], [92, 54, 28], smooth(0.35, 1, u)).map(Math.round).join()})`;
    pen.lineWidth = length * (0.0105 * (1 - u) + 0.0012);
    pen.beginPath();
    pen.moveTo(u * length, shaft(u));
    pen.lineTo((u + 1 / 160) * length, shaft(u + 1 / 160));
    pen.stroke();
  }

  return canvas;
};
