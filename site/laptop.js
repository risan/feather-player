// A Windows laptop in 3D for the section about the keys, because that is where the player runs. It has no state of its own: it shows what the flat scene in
// the page shows, which keys are down, the film, its words and its label. page.js loads it when a visitor
// comes near, and keeps the flat scene where this one cannot run. Sizes are in centimetres.
import {
  BackSide, BoxGeometry, CanvasTexture, CircleGeometry, CylinderGeometry, DirectionalLight, ExtrudeGeometry,
  FrontSide, Group, MathUtils, Mesh, MeshBasicMaterial, MeshStandardMaterial, PerspectiveCamera, PlaneGeometry,
  PMREMGenerator, Raycaster, Scene, Shape, SRGBColorSpace, Vector2, Vector3, WebGLRenderer,
} from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";

const WIDE = 31;
const DEEP = 19.6;
const THICK = 1.05;
const LID = 20.2;
const KEYS = { wide: 29.4, gap: 0.22, deep: 2, top: -DEEP / 2 + 1.75 };
const FULLY_OPEN = 1.9;
const CLOSED_TURN = -0.5;
const TURN = { side: 0.1, pointer: 0.13, tilt: 0.05 };
const CORNER = 0.45;
const AMBER = 0xffb84a;
const FONT = '"Hanken Grotesk", "Segoe UI", sans-serif';

const outline = (w, h, r) => {
  const shape = new Shape();
  shape.moveTo(-w / 2 + r, -h / 2).lineTo(w / 2 - r, -h / 2).absarc(w / 2 - r, -h / 2 + r, r, -Math.PI / 2, 0);
  shape.lineTo(w / 2, h / 2 - r).absarc(w / 2 - r, h / 2 - r, r, 0, Math.PI / 2);
  shape.lineTo(-w / 2 + r, h / 2).absarc(-w / 2 + r, h / 2 - r, r, Math.PI / 2, Math.PI);
  shape.lineTo(-w / 2, -h / 2 + r).absarc(-w / 2 + r, -h / 2 + r, r, Math.PI, Math.PI * 1.5);
  return shape;
};
/** A flat plate with round corners and soft edges. It lies on y = 0. */
const plate = (w, d, h, r, edge) => new ExtrudeGeometry(outline(w - edge * 2, d - edge * 2, r), {
  depth: h - edge * 2, bevelEnabled: true, bevelThickness: edge, bevelSize: edge, bevelSegments: 4, curveSegments: 10,
}).rotateX(-Math.PI / 2).translate(0, edge, 0);
const sheet = (w, h) => {
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  return canvas;
};
const textureOf = (canvas) => {
  const texture = new CanvasTexture(canvas);
  texture.colorSpace = SRGBColorSpace;
  return texture;
};

/** What the metal reflects: a grey room with lamps on its ceiling and walls. */
const makeRoom = () => {
  const room = new Scene();
  const put = (light, size, at) => {
    const box = new Mesh(new BoxGeometry(...size), new MeshBasicMaterial({ side: light < 1 ? BackSide : FrontSide }));
    box.material.color.setScalar(light);
    box.position.set(...at);
    room.add(box);
  };
  put(0.6, [20, 12, 20], [0, 2, 0]);
  put(7, [7, 0.2, 4], [-3, 7.8, 2]);
  put(5, [3, 0.2, 5], [5, 7.8, -4]);
  put(4, [0.2, 5, 5], [-9.8, 3, 1]);
  put(3, [6, 4, 0.2], [3, 3, 9.8]);
  return room;
};
/** Lets the page move between two heavy steps. */
const breath = () => new Promise((resolve) => {
  setTimeout(resolve);
});

/** `scene` is the flat scene, and `canvas` the empty one to draw on. `lit` is called when the lid has opened. */
export const makeLaptop = async (scene, canvas, lit) => {
  const renderer = new WebGLRenderer({ canvas, alpha: true, antialias: true, failIfMajorPerformanceCaveat: true });
  const gl = renderer.getContext();
  let broken = false;
  renderer.debug.onShaderError = () => {
    broken = true;
  };
  const driver = gl.getExtension("WEBGL_debug_renderer_info");

  // Without a graphics card this is slow, so the flat scene is better. Chrome does not refuse it by itself.
  if (driver && /swiftshader|llvmpipe|basic render/i.test(gl.getParameter(driver.UNMASKED_RENDERER_WEBGL))) {
    renderer.dispose();
    throw new Error("No graphics card");
  }

  await breath();
  const world = new Scene();
  const room = new PMREMGenerator(renderer);
  world.environment = room.fromScene(makeRoom()).texture;
  room.dispose();
  await breath();
  const sun = new DirectionalLight(0xffffff, 1.6);
  sun.position.set(-14, 30, 18);
  world.add(sun);
  const camera = new PerspectiveCamera(17, 1, 1, 300);

  const metal = new MeshStandardMaterial({ color: 0x3b404d, metalness: 0.6, roughness: 0.46 });
  const pad = new MeshStandardMaterial({ color: 0x2b2f3b, metalness: 0.4, roughness: 0.5 });
  const black = new MeshBasicMaterial({ color: 0x10121a });
  const laptop = new Group();
  world.add(laptop);
  const add = (geometry, material, x, y, z, to = laptop) => {
    const mesh = new Mesh(geometry, material);
    mesh.position.set(x, y, z);
    to.add(mesh);
    return mesh;
  };

  // ---- The lower half ----
  add(plate(WIDE, DEEP, THICK, CORNER, 0.12), metal, 0, -THICK, 0);

  // The touchpad lies under the space bar, and a short line parts its two buttons.
  add(plate(9.2, 4.9, 0.05, 0.25, 0.02), black, -1.4, -0.03, DEEP / 2 - 3.1);
  add(plate(9.06, 4.76, 0.06, 0.22, 0.02), pad, -1.4, -0.03, DEEP / 2 - 3.1);
  add(new BoxGeometry(0.07, 0.02, 1), black, -1.4, 0.03, DEEP / 2 - 1.25);

  for (const side of [-1, 1]) {
    for (const z of [-5.5, -3.4, -1.6]) {
      add(new BoxGeometry(0.04, 0.4, 1.3), black, (side * WIDE) / 2, -0.5, z);
    }

    add(new CylinderGeometry(0.4, 0.4, 5, 24).rotateZ(Math.PI / 2), pad, side * 9.6, 0.12, -DEEP / 2 + 0.5);
  }

  const sticker = sheet(192, 192);
  const print = sticker.getContext("2d");
  print.fillStyle = "#1f74d8";
  print.fillRect(0, 0, 192, 192);
  print.fillStyle = "#fff";

  for (const [x, y] of [[36, 36], [102, 36], [36, 102], [102, 102]]) {
    print.fillRect(x, y, 54, 54);
  }

  add(new PlaneGeometry(1.5, 1.5).rotateX(-Math.PI / 2), new MeshBasicMaterial({ map: textureOf(sticker) }), -13.6, 0.02, DEEP / 2 - 1.8);

  // ---- The keys, in the places and widths of the flat ones ----
  const rows = [...scene.querySelectorAll(".board > div")].map((row) => [...row.children]);
  const bed = rows.length * (KEYS.deep + KEYS.gap) - KEYS.gap;
  add(plate(KEYS.wide + 0.5, bed + 0.5, 0.06, 0.35, 0.02), black, 0, -0.03, KEYS.top + bed / 2);

  // All signs of the keys lie on one picture, and each key shows its part.
  const DOTS = 72;
  const signs = sheet(KEYS.wide * DOTS, Math.ceil(bed * DOTS));
  const pen = signs.getContext("2d");
  pen.textAlign = "center";
  pen.textBaseline = "middle";
  pen.lineCap = pen.lineJoin = "round";
  const signsTexture = textureOf(signs);
  signsTexture.anisotropy = renderer.capabilities.getMaxAnisotropy();
  const INKS = {
    plain: new MeshBasicMaterial({ map: signsTexture, transparent: true, opacity: 0.45, color: 0xaab0c8 }),
    used: new MeshBasicMaterial({ map: signsTexture, transparent: true }),
    now: new MeshBasicMaterial({ map: signsTexture, transparent: true, color: 0x14203a }),
    down: new MeshBasicMaterial({ map: signsTexture, transparent: true, color: 0x14203a }),
  };
  const CAPS = {
    plain: new MeshStandardMaterial({ color: 0x14161f, roughness: 0.7, envMapIntensity: 0.4 }),
    used: new MeshStandardMaterial({ color: 0x262b40, roughness: 0.65, envMapIntensity: 0.5 }),
    now: new MeshStandardMaterial({ color: 0xc9862c, roughness: 0.65, envMapIntensity: 0.5, emissive: AMBER, emissiveIntensity: 0.12 }),
    down: new MeshStandardMaterial({ color: 0xc9862c, roughness: 0.65, envMapIntensity: 0.5, emissive: 0xff8c1a, emissiveIntensity: 0.4 }),
  };
  const keys = [];

  rows.forEach((row, line) => {
    const whole = row.reduce((sum, cap) => sum + Number(cap.style.flexGrow), 0);
    const room = KEYS.wide - KEYS.gap * (row.length - 1);
    const z = line * (KEYS.deep + KEYS.gap);
    let x = 0;

    for (const cap of row) {
      const w = (Number(cap.style.flexGrow) / whole) * room;
      const key = new Group();
      key.position.set(x + w / 2 - KEYS.wide / 2, 0, KEYS.top + z + KEYS.deep / 2);
      laptop.add(key);
      const body = add(new RoundedBoxGeometry(w, 0.5, KEYS.deep, 3, 0.13), CAPS.plain, 0, 0.12, 0, key);
      const face = new PlaneGeometry(w, KEYS.deep).rotateX(-Math.PI / 2);
      const uv = face.attributes.uv;

      for (let i = 0; i < uv.count; i++) {
        uv.setXY(i, (x + uv.getX(i) * w) / KEYS.wide, 1 - (z + (1 - uv.getY(i)) * KEYS.deep) / bed);
      }

      const sign = add(face, INKS.plain, 0, 0.375, 0, key);
      const middle = [(x + w / 2) * DOTS, (z + KEYS.deep / 2) * DOTS];
      const path = cap.querySelector("path");
      const used = cap.classList.contains("used");
      pen.save();
      pen.translate(...middle);
      pen.fillStyle = pen.strokeStyle = "#fff";

      if (path) {
        pen.scale(3.1, 3.1);
        pen.translate(-12, -12);
        pen.lineWidth = 2.6;
        const sign = new Path2D(path.getAttribute("d"));
        pen[cap.dataset.key === "Meta" ? "fill" : "stroke"](sign);
      } else {
        const text = cap.textContent;
        pen.font = `${used ? 700 : 500} ${text.length > 1 ? 54 : 84}px ${FONT}`;
        pen.fillText(text, 0, 4);
      }

      pen.restore();
      body.userData.cap = cap;
      keys.push({ cap, key, body, sign, depth: 0 });
      x += w + KEYS.gap;
    }
  });

  // ---- The lid, which turns on the hinge ----
  const lid = new Group();
  lid.position.set(0, 0.12, -DEEP / 2 + 0.5);
  laptop.add(lid);
  // It starts above the hinges, which stay in sight.
  const cover = add(plate(WIDE, LID - 0.35, 0.55, CORNER, 0.12), metal, 0, 0.02, LID / 2 + 0.175, lid);
  add(plate(WIDE - 0.3, LID - 0.65, 0.06, CORNER - 0.1, 0.02), black, 0, -0.03, LID / 2 + 0.175, lid);
  add(new CircleGeometry(0.17, 20).rotateX(Math.PI / 2), new MeshBasicMaterial({ color: 0x39415e }), 0, -0.04, LID - 0.5, lid);
  add(new CircleGeometry(0.08, 16).rotateX(Math.PI / 2), black, 0, -0.045, LID - 0.5, lid);
  const feather = makeFeather(420);
  const ink = feather.getContext("2d");
  ink.setTransform(1, 0, 0, 1, 0, 0);
  ink.globalCompositeOperation = "source-in";
  ink.fillStyle = "#f4f7ff";
  ink.fillRect(0, 0, feather.width, feather.height);
  const logo = add(new PlaneGeometry(8, (8 * feather.height) / feather.width).rotateX(-Math.PI / 2).rotateY(0.5),
    new MeshBasicMaterial({ map: textureOf(feather), transparent: true }), 0, 0.59, LID / 2, lid);
  logo.renderOrder = 1;

  const SCREEN = { w: 1280, h: 800 };
  const desk = sheet(SCREEN.w, SCREEN.h);
  const art = desk.getContext("2d");
  const deskTexture = textureOf(desk);
  deskTexture.generateMipmaps = false;
  deskTexture.minFilter = deskTexture.magFilter;
  const light = new MeshBasicMaterial({ map: deskTexture, toneMapped: false });
  const display = add(new PlaneGeometry(28.8, 18).rotateX(Math.PI / 2), light, 0, -0.045, LID - 9.95, lid);

  // A soft shadow on the page.
  const blur = sheet(512, 384);
  const dark = blur.getContext("2d");
  dark.shadowColor = "#101a38";
  dark.shadowBlur = 44;
  dark.shadowOffsetX = 1000;
  dark.fillRect(78 - 1000, 74, 356, 236);
  const shadow = add(new PlaneGeometry(42, 28).rotateX(-Math.PI / 2),
    new MeshBasicMaterial({ map: textureOf(blur), transparent: true, opacity: 0.5, depthWrite: false }), 0, -THICK - 0.02, 0);
  shadow.renderOrder = -1;

  // ---- The picture on the screen ----
  const picture = scene.querySelector(".win canvas");
  const label = scene.querySelector(".label");
  const words = scene.querySelector(".words");
  const line = scene.querySelector(".line i");
  let drawn = "";
  /** Where the window of the player is on the screen. */
  let box;

  const drawTaskbar = () => {
    const { w, h } = SCREEN;
    const middle = h - 32;
    const round = (color, x, y, width, height, r) => {
      art.fillStyle = color;
      art.beginPath();
      art.roundRect(x, y, width, height, r);
      art.fill();
    };
    round("#e9f1fcf2", 0, h - 64, w, 64, 0);

    // Start, the search, a folder and the player, which is open.
    for (const [x, y] of [[0, 0], [19, 0], [0, 19], [19, 19]]) {
      round("#0f6fd6", w / 2 - 134 + x, middle - 18 + y, 17, 17, 2);
    }

    art.strokeStyle = "#2b3550";
    art.lineWidth = 5;
    art.beginPath();
    art.arc(w / 2 - 47, middle - 3, 12, 0, Math.PI * 2);
    art.moveTo(w / 2 - 38, middle + 6);
    art.lineTo(w / 2 - 29, middle + 15);
    art.stroke();
    round("#e2a52e", w / 2 + 19, middle - 17, 18, 12, 4);
    round("#ffce5c", w / 2 + 19, middle - 12, 42, 28, 4);
    round("#14203a", w / 2 + 98, middle - 20, 38, 38, 8);
    art.fillStyle = "#ffb84a";
    art.beginPath();
    art.moveTo(w / 2 + 111, middle - 11);
    art.lineTo(w / 2 + 127, middle - 1);
    art.lineTo(w / 2 + 111, middle + 9);
    art.fill();
    round("#0f6fd6", w / 2 + 107, h - 9, 20, 5, 2);

    art.fillStyle = "#2b3550";
    art.textAlign = "right";
    art.textBaseline = "alphabetic";
    art.font = `650 28px ${FONT}`;
    art.fillText("20:15", w - 24, middle + 9);
  };

  /** The buttons that each window has in its corner. */
  const drawCaption = (full) => {
    const right = box.x + box.w;
    const y = box.y + 32;
    art.globalAlpha = 1 - full;
    art.strokeStyle = "#fff";
    art.lineWidth = 3.5;
    art.beginPath();
    art.moveTo(right - 178, y);
    art.lineTo(right - 158, y);
    art.rect(right - 112, y - 9, 18, 18);
    art.moveTo(right - 47, y - 9);
    art.lineTo(right - 29, y + 9);
    art.moveTo(right - 29, y - 9);
    art.lineTo(right - 47, y + 9);
    art.stroke();
    art.globalAlpha = 1;
  };

  const drawDesk = (full) => {
    const state = [line.style.width, words.textContent, label.hidden ? "" : label.textContent, full.toFixed(3), picture.width, picture.height].join("|");

    if (state === drawn) {
      return;
    }

    drawn = state;
    const { w, h } = SCREEN;
    const sky = art.createLinearGradient(0, 0, w * 0.35, h);
    sky.addColorStop(0, "#7cc3f2");
    sky.addColorStop(0.6, "#cfeafa");
    sky.addColorStop(1, "#ffd9ac");
    art.fillStyle = sky;
    art.fillRect(0, 0, w, h);
    drawTaskbar();

    const at = (small, large) => small + (large - small) * full;
    box = { x: at(90, 0), y: at(36, 0), w: at(w - 180, w), h: at(((w - 180) * 9) / 16, h) };
    art.save();
    art.shadowColor = "#14203a99";
    art.shadowBlur = 40;
    art.shadowOffsetY = 16;
    art.fillStyle = "#121110";
    art.beginPath();
    art.roundRect(box.x, box.y, box.w, box.h, at(14, 0));
    art.fill();
    art.shadowColor = "transparent";
    art.clip();
    const zoom = Math.max(box.w / picture.width, box.h / picture.height);
    const pw = picture.width * zoom;
    const ph = picture.height * zoom;
    art.drawImage(picture, box.x + (box.w - pw) / 2, box.y + (box.h - ph) / 2, pw, ph);
    drawCaption(full);
    const bar = { x: box.x + 28, y: box.y + box.h - 32, w: box.w - 56 };
    art.fillStyle = "#ffffff66";
    art.fillRect(bar.x, bar.y, bar.w, 8);
    art.fillStyle = "#e9a44c";
    art.fillRect(bar.x, bar.y, (bar.w * parseFloat(line.style.width)) / 100, 8);

    art.textAlign = "center";
    art.textBaseline = "alphabetic";
    art.font = `650 40px ${FONT}`;
    art.fillStyle = "#fff";
    art.shadowColor = "#000";
    art.shadowBlur = 9;
    art.shadowOffsetY = 2;
    words.textContent.split("\n").reverse().forEach((text, i) => {
      art.fillText(text, box.x + box.w / 2, bar.y - 34 - i * 52);
      art.fillText(text, box.x + box.w / 2, bar.y - 34 - i * 52);
    });

    if (!label.hidden) {
      art.shadowColor = "transparent";
      art.textAlign = "left";
      art.font = `600 38px ${FONT}`;
      art.fillStyle = "#000c";
      art.beginPath();
      art.roundRect(box.x + 26, box.y + 26, art.measureText(label.textContent).width + 48, 66, 10);
      art.fill();
      art.fillStyle = "#fff";
      art.fillText(label.textContent, box.x + 50, box.y + 72);
    }

    art.restore();
    deskTexture.needsUpdate = true;
  };

  await breath();

  // ---- Motion ----
  const pose = { open: 0, full: 0, turn: CLOSED_TURN, tilt: 0 };
  const pointer = { x: 0, y: 0 };
  const PITCH = 0.62;
  const AIM = new Vector3(0, 8.4, -2);
  const BACK = new Vector3(0, Math.sin(PITCH), Math.cos(PITCH));
  camera.rotation.x = -PITCH;
  const X = new Vector3(1, 0, 0);
  const Y = new Vector3(0, 1, 0);
  /** How far away the camera must be, so that all corners are in the picture. */
  const distance = (angle, turn, tilt) => {
    const half = Math.tan(MathUtils.degToRad(camera.fov / 2));
    const edge = [LID * Math.sin(angle), -DEEP / 2 + 0.5 + LID * Math.cos(angle)];
    return Math.max(...[-WIDE / 2, WIDE / 2].flatMap((x) => [edge, [-THICK, DEEP / 2], [-THICK, -DEEP / 2]].map(([y, z]) => {
      const corner = new Vector3(x, y, z).applyAxisAngle(Y, turn).applyAxisAngle(X, tilt).sub(AIM).applyAxisAngle(X, PITCH);
      return corner.z + Math.max(Math.abs(corner.x) / camera.aspect, Math.abs(corner.y)) / half;
    })));
  };
  /** The distance for the open laptop, however it is turned, so that the pointer does not make it grow. */
  let far = 0;
  let seen = false;
  let side = 0;
  let shown = "";

  const place = () => {
    drawDesk(pose.full);
    const state = [drawn, ...Object.values(pose).map((value) => value.toFixed(4)), ...keys.map(({ cap, depth }) => cap.className + depth.toFixed(2))].join("|");

    // A film that stands still needs no new picture.
    if (state === shown) {
      return;
    }

    shown = state;
    const smooth = MathUtils.smootherstep(pose.open, 0, 1);
    lid.rotation.x = -FULLY_OPEN * smooth;
    laptop.rotation.set(pose.tilt, pose.turn, 0);
    light.color.setScalar(MathUtils.smoothstep(pose.open, 0.55, 0.95));
    const near = Math.max(far, distance(FULLY_OPEN * smooth, pose.turn, pose.tilt));
    camera.position.copy(AIM).addScaledVector(BACK, near * (1.05 - pose.full * 0.035));

    for (const { cap, key, body, sign, depth } of keys) {
      const look = ["down", "now", "used"].find((name) => cap.classList.contains(name)) ?? "plain";
      body.material = CAPS[look === "down" && !cap.classList.contains("used") ? "used" : look];
      const plain = cap.dataset.key === "Meta" ? "used" : "plain";
      sign.material = INKS[look === "down" && !cap.classList.contains("used") ? "used" : look === "plain" ? plain : look];
      key.position.y = -0.24 * depth;
    }

    renderer.render(world, camera);
  };

  /** One step of all motion. `share(speed)` tells how much of the way to its goal a thing goes. */
  const step = (share, time) => {
    const near = (name, goal, speed) => {
      pose[name] += (goal - pose[name]) * share(speed);
    };
    const chosen = scene.parentNode.parentNode.querySelector('.tips [aria-pressed="true"]')?.closest(".tips");

    // Without a tip it stays as it is, or the keys would move away under a finger.
    if (chosen) {
      side = chosen.nextElementSibling ? 1 : -1;
    }

    pose.open = seen ? Math.min(1, pose.open + time / 1.7) : 0;
    near("full", scene.classList.contains("whole") ? 1 : 0, 6);
    near("turn", (pose.open < 0.4 ? CLOSED_TURN : 0) + side * TURN.side + pointer.x * TURN.pointer, 2.6);
    near("tilt", pointer.y * TURN.tilt, 2.6);

    for (const key of keys) {
      key.depth += ((key.cap.classList.contains("down") ? 1 : 0) - key.depth) * share(32);
    }

    place();
  };

  // The graphics card gets its programs ready beside the page, which would stand still otherwise.
  await renderer.compileAsync(world, camera);
  const fit = (w, h) => {
    renderer.setPixelRatio(Math.min(2, devicePixelRatio));
    renderer.setSize(w, h, false);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    const most = TURN.side + TURN.pointer;
    far = Math.max(...[-most, most].flatMap((turn) => [-TURN.tilt, TURN.tilt].map((tilt) => distance(FULLY_OPEN, turn, tilt))));
    shown = "";
    place();
  };
  // The page hides the flat scene only after a picture that worked.
  fit(640, 600);

  if (broken || gl.isContextLost() || gl.getError()) {
    renderer.dispose();
    throw new Error("The first picture did not work");
  }

  const sizes = new ResizeObserver(() => {
    if (canvas.clientWidth && canvas.clientHeight) {
      fit(canvas.clientWidth, canvas.clientHeight);
    }
  });
  sizes.observe(canvas);

  const follow = (event) => {
    if (event.pointerType === "mouse") {
      const box = canvas.getBoundingClientRect();
      pointer.x = MathUtils.clamp((event.clientX - box.left - box.width / 2) / box.width, -1, 1);
      pointer.y = MathUtils.clamp((event.clientY - box.top - box.height / 2) / box.height, -1, 1);
    }
  };
  addEventListener("pointermove", follow, { passive: true });

  const ray = new Raycaster();
  const solid = [...keys.map(({ body }) => body), cover, display];
  /** The first thing under the pointer. The lid may cover the keys. */
  const hit = (event) => {
    const box = canvas.getBoundingClientRect();
    ray.setFromCamera(new Vector2(((event.clientX - box.left) / box.width) * 2 - 1, 1 - ((event.clientY - box.top) / box.height) * 2), camera);
    return ray.intersectObjects(solid, false)[0];
  };

  return {
    /** Draws the next picture, `time` seconds after the last one. */
    move: (time) => {
      // The lid waits until a visitor can see it open.
      if (!seen) {
        const { top, bottom, height } = canvas.getBoundingClientRect();
        seen = Math.min(bottom, innerHeight) - Math.max(top, 0) > Math.min(height * 0.55, innerHeight * 0.5);
      }

      const dark = pose.open < 0.6;
      step((speed) => 1 - Math.exp(-speed * time), time);

      if (dark && pose.open >= 0.6) {
        lit();
      }
    },
    /** Goes to the end of all motion at once, for a page that stands still. */
    settle: () => {
      seen = true;
      pointer.x = pointer.y = 0;
      step(() => 1, 9);
    },
    keyAt: (event) => hit(event)?.object.userData.cap?.dataset.key,
    onPlayer: (event) => {
      const { object, uv } = hit(event) ?? {};
      const x = uv?.x * SCREEN.w - box.x;
      const y = (1 - uv?.y) * SCREEN.h - box.y;
      return object === display && x >= 0 && x <= box.w && y >= 0 && y <= box.h;
    },
    dispose: () => {
      sizes.disconnect();
      removeEventListener("pointermove", follow);
      renderer.dispose();
    },
  };
};
