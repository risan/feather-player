// A drawing of Feather Player that works: the same controls and keys as the program.
"use strict";

(() => {
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const big = document.getElementById("feather");

  if (big) {
    big.append(makeFeather(Math.min(1500, Math.round(big.clientWidth * Math.min(2, devicePixelRatio)))));
  }

  const root = document.getElementById("player");
  const icon = (paths) => `<svg viewBox="0 0 24 24" aria-hidden="true">${paths}</svg>`;
  const ICONS = {
    play: icon('<path class="solid" d="M7 4.5v15l12-7.5z"/>'),
    pause: icon('<path class="solid" d="M6.5 5h3v14h-3zM14.5 5h3v14h-3z"/>'),
    before: icon('<path class="solid" d="M18 5.5v13L8.5 12z"/><path d="M6 5.5v13"/>'),
    after: icon('<path class="solid" d="M6 5.5v13l9.500-6.500z"/><path d="M18 5.500v13"/>'),
    loud: icon('<path d="M4 9.500v5h3.500L12 18.500v-13L7.500 9.500zM15.500 9a4.200 4.200 0 0 1 0 6M18 6.500a8 8 0 0 1 0 11"/>'),
    mute: icon('<path d="M4 9.500v5h3.500L12 18.500v-13L7.500 9.500zM16 9.500l5 5m0-5-5 5"/>'),
    words: icon('<rect x="3" y="5.500" width="18" height="13" rx="2.500"/><path d="M10.500 10.500a2 2 0 1 0 0 3M17 10.500a2 2 0 1 0 0 3"/>'),
    list: icon('<path d="M9 6.500h11M9 12h11M9 17.500h11M4.500 6.500h.01M4.500 12h.01M4.500 17.500h.01"/>'),
    full: icon('<path d="M14 4.500h5.500V10M10 19.500H4.500V14M19.500 4.500l-6.500 6.500M4.500 19.500 11 13"/>'),
  };

  const FILES = [
    { name: "Evening flight.mkv", film: true, length: film.LENGTH },
    { name: "01 Rainy Terrace.flac", title: "Rainy Terrace", from: "The Paper Lanterns · Small Hours", kind: "FLAC · 48 kHz · 24-bit", length: 214, cover: "linear-gradient(160deg,#24333f,#56707a 55%,#c9b28b)" },
    { name: "02 Quiet Harbour.flac", title: "Quiet Harbour", from: "The Paper Lanterns · Small Hours", kind: "FLAC · 48 kHz · 24-bit", length: 247, cover: "linear-gradient(165deg,#8db1d6,#58808f 50%,#1f3a2b)" },
  ];
  const WORDS = {
    English: [
      [0, 13, "Long films go on where you stopped."],
      [14, 20.500, "This player works.\nPress the space bar, or click the picture."],
      [21.500, 28, "Drag the bar below,\nor jump 5 seconds with the arrow keys."],
      [29, 35, "Comma and full stop go one picture back or on."],
      [36, 42, "S changes the subtitles. L shows the other files."],
      [43, 49, "The square brackets change the speed."],
      [53, 60, "And it lands."],
    ],
    Indonesian: [
      [0, 13, "Film panjang berlanjut dari tempat Anda berhenti."],
      [14, 20.500, "Pemutar ini berfungsi.\nTekan spasi, atau klik gambarnya."],
      [21.500, 28, "Geser bilah di bawah,\natau lompat 5 detik dengan tombol panah."],
      [29, 35, "Koma dan titik: mundur atau maju satu gambar."],
      [36, 42, "S mengganti subtitle. L menampilkan berkas lain."],
      [43, 49, "Kurung siku mengubah kecepatan."],
      [53, 60, "Dan mendarat."],
    ],
  };
  const TRACKS = ["Off", ...Object.keys(WORDS)];
  const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];
  const FRAME = 1 / 24;

  root.innerHTML = `
    <canvas></canvas>
    <div class="song" hidden><i></i><div><strong></strong><small></small><small></small></div></div>
    <div class="words"></div>
    <div class="label" role="status" hidden></div>
    <div class="list" hidden></div>
    <div class="bar caption"><b></b><i>${icon('<path d="M7 12h10"/>')}</i><i>${icon('<rect x="7" y="7" width="10" height="10" rx="1"/>')}</i><i>${icon('<path d="m7.500 7.500 9 9m0-9-9 9"/>')}</i></div>
    <div class="bar controls">
      <div class="seek" role="slider" tabindex="0" aria-label="Position" aria-valuemin="0"><span></span><u></u><em hidden></em></div>
      <div class="row">
        <button type="button" class="play"></button>
        <button type="button" class="before" aria-label="Previous file" title="Previous file  P">${ICONS.before}</button>
        <button type="button" class="after" aria-label="Next file" title="Next file  N">${ICONS.after}</button>
        <button type="button" class="mute" aria-label="Mute" title="Mute  M"></button>
        <div class="loud" role="slider" tabindex="0" aria-label="Volume" aria-valuemin="0" aria-valuemax="100"><span></span></div>
        <div class="time"></div>
        <button type="button" class="speed" aria-label="Speed" title="Speed  [ ]" aria-expanded="false"></button>
        <button type="button" class="cc" aria-label="Subtitles" title="Subtitles  S" aria-expanded="false">${ICONS.words}</button>
        <button type="button" class="files" aria-label="Files in this folder" title="Files in this folder  L" aria-expanded="false">${ICONS.list}</button>
        <button type="button" class="full" aria-label="Full screen" title="Full screen  F">${ICONS.full}</button>
      </div>
    </div>
    <div class="menu speeds" role="menu" hidden></div>
    <div class="menu tracks" role="menu" hidden></div>`;

  const $ = (selector) => root.querySelector(selector);
  const canvas = $("canvas");
  const seek = $(".seek");
  const loud = $(".loud");
  const state = { file: 0, time: 15, playing: !still, volume: 0.7, muted: false, speed: 1, track: 1, seen: false, active: 0, held: false };
  const file = () => FILES[state.file];
  const clock = (s) => `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
  const clamp = (v, high) => Math.min(high, Math.max(0, v));

  let labelEnd = 0;
  const say = (text) => {
    $(".label").textContent = text;
    $(".label").hidden = false;
    clearTimeout(labelEnd);
    labelEnd = setTimeout(() => {
      $(".label").hidden = true;
    }, 1000);
  };

  const menuOpen = () => !$(".speeds").hidden || !$(".tracks").hidden;
  const closeMenus = () => {
    $(".speeds").hidden = true;
    $(".tracks").hidden = true;
  };
  const wake = () => {
    state.active = performance.now();
  };

  // A finger leaves its hover behind.
  const onControls = matchMedia("(hover: hover)").matches ? ".bar :focus-visible, .row > :hover, .seek:hover" : ".bar :focus-visible";

  // Everything but the picture.
  const show = () => {
    const { length, name } = file();
    const share = (state.time / length) * 100;
    const word = file().film && state.track ? WORDS[TRACKS[state.track]].find(([from, to]) => state.time >= from && state.time < to) : null;
    const quiet = file().film && state.playing && !menuOpen() && !state.held && performance.now() - state.active > 2000 && !root.querySelector(onControls);

    $(".caption b").textContent = name;
    $(".words").textContent = word ? word[2] : "";
    $(".seek span").style.width = `${share}%`;
    $(".seek u").style.left = `${share}%`;
    seek.setAttribute("aria-valuemax", Math.round(length));
    seek.setAttribute("aria-valuenow", Math.round(state.time));
    seek.setAttribute("aria-valuetext", `${clock(state.time)} of ${clock(length)}`);
    $(".time").innerHTML = `${clock(state.time)} <span>/ ${clock(length)}</span>`;
    $(".loud span").style.width = `${state.muted ? 0 : state.volume * 100}%`;
    loud.setAttribute("aria-valuenow", Math.round(state.volume * 100));
    $(".speed").textContent = `${state.speed}×`;
    $(".speed").setAttribute("aria-expanded", !$(".speeds").hidden);
    $(".cc").setAttribute("aria-expanded", !$(".tracks").hidden);
    $(".cc").hidden = !file().film;
    $(".files").setAttribute("aria-expanded", !$(".list").hidden);
    $(".before").disabled = state.file === 0 && state.time < 3;
    $(".after").disabled = state.file === FILES.length - 1;
    root.classList.toggle("quiet", quiet);

    const face = state.playing ? "pause" : "play";

    if ($(".play").dataset.face !== face) {
      $(".play").dataset.face = face;
      $(".play").innerHTML = ICONS[face];
      $(".play").setAttribute("aria-label", state.playing ? "Pause" : "Play");
      $(".play").title = `${state.playing ? "Pause" : "Play"}  Space`;
    }

    const horn = state.muted || !state.volume ? "mute" : "loud";

    if ($(".mute").dataset.face !== horn) {
      $(".mute").dataset.face = horn;
      $(".mute").innerHTML = ICONS[horn];
    }

    start();
  };

  const draw = () => {
    if (file().film) {
      const scale = Math.min(1.5, devicePixelRatio);
      const w = Math.round(root.clientWidth * scale);
      const h = Math.round(root.clientHeight * scale);

      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }

      film.draw(canvas, state.time);
    }
  };

  const open = (index) => {
    state.file = index;
    state.time = 0;
    state.playing = true;
    closeMenus();
    const song = file();
    canvas.hidden = !song.film;
    $(".song").hidden = Boolean(song.film);

    if (!song.film) {
      $(".song i").style.background = song.cover;
      $(".song strong").textContent = song.title;
      $(".song small").textContent = song.from;
      $(".song small:last-child").textContent = song.kind;
    }

    fillList();
    wake();
    draw();
    show();
  };
  const go = (time) => {
    state.time = clamp(time, file().length);
    draw();
    show();
  };
  const toggle = () => {
    if (!state.playing && state.time >= file().length) {
      state.time = 0;
    }

    state.playing = !state.playing;
    show();
  };
  const jump = (by) => {
    go(state.time + by);
    say(`${by > 0 ? "+" : "−"}${Math.abs(by)} s  ${clock(state.time)}`);
  };
  const setVolume = (to) => {
    state.volume = Math.round(clamp(to, 1) * 100) / 100;
    state.muted = false;
    say(`Volume ${Math.round(state.volume * 100)} %`);
    show();
  };
  const mute = () => {
    state.muted = !state.muted;
    say(state.muted ? "Muted" : `Volume ${Math.round(state.volume * 100)} %`);
    show();
  };
  const setSpeed = (speed) => {
    state.speed = speed;
    say(`${speed}×`);
    fillMenus();
    show();
  };
  const setTrack = (track) => {
    state.track = track;
    say(track ? `Subtitles: ${TRACKS[track]}` : "Subtitles off");
    fillMenus();
    show();
  };
  const step = (by) => {
    state.playing = false;
    go(state.time + by * FRAME);
  };
  const previous = () => {
    if (state.time >= 3 || state.file === 0) {
      go(0);
    } else {
      open(state.file - 1);
    }
  };
  const next = () => {
    if (state.file < FILES.length - 1) {
      open(state.file + 1);
    }
  };
  const list = () => {
    $(".list").hidden = !$(".list").hidden;
    show();
  };
  const full = () => {
    if (document.fullscreenElement) {
      document.exitFullscreen();
    } else if (root.requestFullscreen) {
      root.requestFullscreen().catch(() => {});
    }
  };

  const choice = (text, checked, act) => {
    const button = document.createElement("button");
    button.type = "button";
    button.setAttribute("role", "menuitemradio");
    button.setAttribute("aria-checked", checked);
    button.textContent = text;
    button.addEventListener("click", () => {
      act();
      closeMenus();
      show();
    });
    return button;
  };
  function fillMenus() {
    const heading = document.createElement("p");
    heading.textContent = "Subtitles";
    $(".speeds").replaceChildren(...SPEEDS.map((speed) => choice(`${speed}×`, speed === state.speed, () => setSpeed(speed))));
    $(".tracks").replaceChildren(heading, ...TRACKS.map((name, i) => choice(name, i === state.track, () => setTrack(i))));
  }
  function fillList() {
    $(".list").replaceChildren(...FILES.map((entry, i) => {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = entry.name;
      button.setAttribute("aria-current", i === state.file);
      button.addEventListener("click", () => open(i));
      return button;
    }));
  }
  const menu = (which) => {
    const was = $(which).hidden;
    closeMenus();
    $(which).hidden = !was;
    show();
  };

  // A bar that follows the pointer.
  const slide = (bar, act) => {
    const at = (event) => {
      const box = bar.getBoundingClientRect();
      return clamp((event.clientX - box.left) / box.width, 1);
    };
    bar.addEventListener("pointerdown", (event) => {
      bar.setPointerCapture(event.pointerId);
      bar.classList.add("held");
      state.held = true;
      act(at(event));
    });
    bar.addEventListener("pointermove", (event) => {
      if (bar.classList.contains("held")) {
        act(at(event));
      }
    });

    for (const end of ["pointerup", "pointercancel"]) {
      bar.addEventListener(end, () => {
        bar.classList.remove("held");
        state.held = false;
      });
    }

    return at;
  };
  const place = slide(seek, (share) => go(share * file().length));
  slide(loud, setVolume);
  seek.addEventListener("pointermove", (event) => {
    const share = place(event);
    $(".seek em").hidden = false;
    $(".seek em").textContent = clock(share * file().length);
    $(".seek em").style.left = `${Math.min(97, Math.max(3, share * 100))}%`;
  });
  seek.addEventListener("pointerleave", () => {
    $(".seek em").hidden = true;
  });

  $(".play").addEventListener("click", toggle);
  $(".before").addEventListener("click", previous);
  $(".after").addEventListener("click", next);
  $(".mute").addEventListener("click", mute);
  $(".speed").addEventListener("click", () => menu(".speeds"));
  $(".cc").addEventListener("click", () => menu(".tracks"));
  $(".files").addEventListener("click", list);
  $(".full").addEventListener("click", full);

  for (const surface of [canvas, $(".song")]) {
    surface.addEventListener("click", () => {
      if (menuOpen()) {
        closeMenus();
        show();
      } else {
        toggle();
      }
    });
    surface.addEventListener("dblclick", full);
  }

  const KEYS = {
    k: toggle,
    m: mute,
    f: full,
    s: () => setTrack((state.track + 1) % TRACKS.length),
    l: list,
    n: next,
    p: previous,
    ",": () => step(-1),
    ".": () => step(1),
    "[": () => setSpeed(SPEEDS[Math.max(0, SPEEDS.indexOf(state.speed) - 1)]),
    "]": () => setSpeed(SPEEDS[Math.min(SPEEDS.length - 1, SPEEDS.indexOf(state.speed) + 1)]),
    Backspace: () => setSpeed(1),
    Home: () => go(0),
    ArrowLeft: () => jump(-5),
    ArrowRight: () => jump(5),
    ArrowUp: () => setVolume(state.volume + 0.05),
    ArrowDown: () => setVolume(state.volume - 0.05),
  };

  root.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }

    const onButton = event.target.tagName === "BUTTON";

    if (event.key === "Escape" && (menuOpen() || !$(".list").hidden)) {
      closeMenus();
      $(".list").hidden = true;
      show();
    } else if (event.key === " " && !onButton) {
      toggle();
      say(state.playing ? "Playing" : "Paused");
    } else {
      const act = KEYS[event.key] || KEYS[event.key.toLowerCase()];

      if (!act) {
        return;
      }

      act();
    }

    event.preventDefault();
  });
  root.addEventListener("pointermove", wake);
  root.addEventListener("pointerdown", wake);
  root.addEventListener("pointerleave", () => {
    state.active = 0;
  });

  // It plays only while somebody can see it, and does nothing while it is paused.
  let frame = 0;
  let last = 0;
  const tick = (now) => {
    frame = 0;

    if (state.playing && !state.held && last) {
      state.time += Math.min(0.1, (now - last) / 1000) * state.speed;

      if (state.time >= file().length) {
        state.time = file().length;

        if (!file().film && state.file < FILES.length - 1) {
          open(state.file + 1);
        } else {
          state.playing = false;
        }
      }

      draw();
    }

    last = state.playing ? now : 0;
    show();
  };
  function start() {
    if (!state.playing || !state.seen || document.hidden) {
      last = 0;
    } else if (!frame) {
      frame = requestAnimationFrame(tick);
    }
  }
  new IntersectionObserver(([entry]) => {
    state.seen = entry.isIntersecting;
    start();
  }).observe(root);
  document.addEventListener("visibilitychange", start);
  new ResizeObserver(draw).observe(root);

  fillMenus();
  fillList();
  wake();
  show();
})();
