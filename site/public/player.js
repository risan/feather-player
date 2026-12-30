// A drawing of Feather Player that works: the same controls, words and keys as the program. page.js
// shows its features with it, through `window.player`.
"use strict";

window.player = (() => {
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const root = document.getElementById("player");
  const icon = (paths) => `<svg viewBox="0 0 24 24" aria-hidden="true">${paths}</svg>`;
  const ICONS = {
    play: icon('<path class="solid" d="M7 4.5v15l12-7.5z"/>'),
    pause: icon('<path class="solid" d="M6.5 5h3v14h-3zM14.5 5h3v14h-3z"/>'),
    before: icon('<path class="solid" d="M18 5.5v13L8.5 12z"/><path d="M6 5.5v13"/>'),
    after: icon('<path class="solid" d="M6 5.5v13l9.5-6.5z"/><path d="M18 5.5v13"/>'),
    loud: icon('<path d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5zM15.5 9a4.2 4.2 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11"/>'),
    mute: icon('<path d="M4 9.5v5h3.5L12 18.5v-13L7.5 9.5zM16 9.5l5 5m0-5-5 5"/>'),
    words: icon('<rect x="3" y="5.5" width="18" height="13" rx="2.5"/><path d="M10.5 10.5a2 2 0 1 0 0 3M17 10.5a2 2 0 1 0 0 3"/>'),
    list: icon('<path d="M9 6.5h11M9 12h11M9 17.5h11M4.5 6.5h.01M4.5 12h.01M4.5 17.5h.01"/>'),
    full: icon('<path d="M14 4.5h5.5V10M10 19.5H4.5V14M19.5 4.5l-6.5 6.5M4.5 19.5 11 13"/>'),
  };

  // The covers of two made-up songs.
  const RAIN = `<svg viewBox="0 0 120 120" aria-hidden="true"><path fill="#1d2b44" d="M0 0h120v120H0z"/><path fill="#2f4668" d="M0 74 34 52l30 16 24-14 32 20v46H0z"/><path fill="#16203a" d="M0 92h120v28H0z"/><path stroke="#0c1326" stroke-width="2" d="M12 0c20 22 70 26 108 8"/><g fill="#ffb84a"><circle cx="34" cy="26" r="9"/><circle cx="66" cy="31" r="11"/><circle cx="98" cy="25" r="8"/></g><path stroke="#9fc3ea" stroke-opacity=".55" stroke-width="1.5" stroke-linecap="round" d="m20 44-6 16m26-8-6 16m22-20-6 16m28-10-6 16m20-24-6 16m22-4-6 16M28 78l-6 16m36-12-6 16m34-18-6 16"/></svg>`;
  const HARBOUR = `<svg viewBox="0 0 120 120" aria-hidden="true"><path fill="#f6c89a" d="M0 0h120v120H0z"/><circle cx="82" cy="44" r="16" fill="#fff1d6"/><path fill="#5d93b4" d="M0 66h120v54H0z"/><path fill="#33617f" d="M0 66c20-14 34-14 52 0z"/><path fill="#1c3550" d="M36 82h44l-8 12H45z"/><path fill="#fffaf0" d="M56 36v42H38z"/><path fill="#ffb84a" d="M60 44v34h14z"/><path stroke="#cfe6f3" stroke-width="2" stroke-linecap="round" d="M14 102h22m46 0h24M54 110h20"/></svg>`;

  // In the order of Explorer.
  const FILES = [
    { name: "01 Rainy Terrace.flac", title: "Rainy Terrace", from: "The Paper Lanterns · Small Hours", kind: "FLAC · 48 kHz · 24-bit", length: 214, cover: RAIN },
    { name: "02 Quiet Harbour.flac", title: "Quiet Harbour", from: "The Paper Lanterns · Small Hours", kind: "FLAC · 48 kHz · 24-bit", length: 247, cover: HARBOUR },
    { name: "Evening flight.mkv", film: true, length: film.LENGTH },
  ];
  const FILM = 2;
  const EMPTY = { name: "Feather Player", length: 0 };

  // They come again with each feather.
  const WORDS = {
    English: [
      [3, 9, "There. Do you see it?"],
      [10, 16, "It has been falling\nsince we sat down."],
      [18, 24, "Nobody told it to hurry."],
      [27, 33, "This player works, by the way.\nPress the space bar."],
      [35, 41, "Drag the bar below,\nor jump with the arrow keys."],
      [43, 49, "Wait for it."],
      [53, 58, "And it lands."],
    ],
    Indonesian: [
      [3, 9, "Itu dia. Kamu lihat?"],
      [10, 16, "Dia sudah melayang\nsejak kita duduk."],
      [18, 24, "Tidak ada yang menyuruhnya buru-buru."],
      [27, 33, "Omong-omong, pemutar ini berfungsi.\nTekan spasi."],
      [35, 41, "Geser bilah di bawah,\natau lompat dengan tombol panah."],
      [43, 49, "Tunggu sebentar."],
      [53, 58, "Dan mendarat."],
    ],
  };
  const TRACKS = ["Off", ...Object.keys(WORDS)];
  // What F1 shows, column by column.
  const SHEET = [
    ["Space, K", "Play or pause"], ["← →", "Jump 5 seconds"], ["Home, End", "Start, near the end"], ["0 to 9", "Tenths of the file"],
    ["[ ]", "Slower, faster"], [", .", "One picture back, on"],
    ["↑ ↓", "Volume"], ["M", "Mute"], ["F", "Full screen"], ["N, P", "Next, previous file"], ["L", "Files in this folder"], ["Backspace", "Normal speed"],
    ["T", "Sound and subtitles"], ["S", "Next subtitles"], ["R", "Repeat"], ["G, H", "Subtitles earlier, later"], ["Esc", "Close or leave"], ["F1", "These keys"],
  ];
  const REPEATS = ["Repeat off", "Repeat this file", "Repeat the folder"];
  const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];
  const FRAME = 1 / 24;

  root.innerHTML = `
    <div class="view">
      <canvas></canvas>
      <div class="song" hidden><i></i><div><strong></strong><small></small><small></small></div></div>
      <div class="empty" hidden>
        <p><button type="button" class="open">Open file</button><kbd>Ctrl O</kbd> or drop it here</p>
        <button type="button" class="recent"><span>Evening flight.mkv</span><em></em></button>
        <button type="button" class="recent"><span>02 Quiet Harbour.flac</span><em>04:07</em></button>
        <button type="button" class="recent"><span>01 Rainy Terrace.flac</span><em>03:34</em></button>
      </div>
      <div class="words"></div>
    </div>
    <div class="label" role="status" hidden></div>
    <div class="list" hidden></div>
    <div class="bar caption"><b></b><i>${icon('<path d="M7 12h10"/>')}</i><i>${icon('<rect x="7" y="7" width="10" height="10" rx="1"/>')}</i><i>${icon('<path d="m7.5 7.5 9 9m0-9-9 9"/>')}</i></div>
    <div class="bar controls">
      <div class="seek" role="slider" tabindex="0" aria-label="Position" aria-valuemin="0"><span></span><u></u><em hidden></em></div>
      <div class="row">
        <button type="button" class="play"></button>
        <button type="button" class="before" aria-label="Previous file" title="Previous file  P">${ICONS.before}</button>
        <button type="button" class="after" aria-label="Next file" title="Next file  N">${ICONS.after}</button>
        <button type="button" class="mute" aria-label="Mute" title="Mute  M"></button>
        <div class="loud" role="slider" tabindex="0" aria-label="Volume" aria-valuemin="0" aria-valuemax="100"><span></span><em hidden></em></div>
        <div class="time"></div>
        <button type="button" class="speed" aria-label="Speed" title="Speed  [ ]" aria-expanded="false"></button>
        <button type="button" class="cc" aria-label="Sound and subtitles" title="Sound and subtitles  T" aria-expanded="false">${ICONS.words}</button>
        <button type="button" class="files" aria-label="Files in this folder" title="Files in this folder  L" aria-expanded="false">${ICONS.list}</button>
        <button type="button" class="full" aria-label="Full screen" title="Full screen  F">${ICONS.full}</button>
      </div>
    </div>
    <div class="menu speeds" role="menu" hidden></div>
    <div class="menu tracks" role="menu" hidden></div>
    <dl class="sheet" hidden>${SHEET.map(([key, does]) => `<div><dt>${key}</dt><dd>${does}</dd></div>`).join("")}</dl>`;

  const $ = (selector) => root.querySelector(selector);
  const canvas = $("canvas");
  const seek = $(".seek");
  const loud = $(".loud");
  const sheet = $(".sheet");
  const state = { file: FILM, time: 128, playing: !still, volume: 0.7, muted: false, speed: 1, track: 1, shift: 0, repeat: 0, seen: false, active: 0, held: false };
  /** Where the film stopped, as the empty window says it. */
  let kept = 312;

  const file = () => FILES[state.file] ?? EMPTY;
  const clock = (s) => `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
  const clamp = (v, high) => Math.min(high, Math.max(0, v));

  /** The words on the picture at a time of the film. */
  const wordsAt = (time, track, shift = 0) => {
    const at = (time - shift) % film.FALL;
    return track ? (WORDS[TRACKS[track]].find(([from, to]) => at >= from && at < to)?.[2] ?? "") : "";
  };

  let labelEnd = 0;
  let tipEnd;
  const say = (text, time = 1000) => {
    $(".label").textContent = text;
    $(".label").hidden = false;
    clearTimeout(labelEnd);
    labelEnd = setTimeout(() => {
      $(".label").hidden = true;
    }, time);
  };

  const menuOpen = () => !$(".speeds").hidden || !$(".tracks").hidden;
  const closeMenus = () => {
    for (const [which, button] of [[".speeds", ".speed"], [".tracks", ".cc"]]) {
      if ($(which).contains(document.activeElement)) {
        $(button).focus();
      }

      $(which).hidden = true;
    }
  };
  const wake = () => {
    state.active = performance.now();
  };

  // A finger leaves its hover behind.
  const onControls = matchMedia("(hover: hover)").matches ? ".bar :focus-visible, .row > :hover, .seek:hover" : ".bar :focus-visible";

  const face = (selector, name) => {
    if ($(selector).dataset.face !== name) {
      $(selector).dataset.face = name;
      $(selector).innerHTML = ICONS[name];
    }
  };

  // Everything but the picture.
  const show = () => {
    const { length, name } = file();
    const share = length ? (state.time / length) * 100 : 0;
    const quiet = file().film && state.playing && !menuOpen() && !state.held && performance.now() - state.active > 2000 && !root.querySelector(onControls);

    $(".caption b").textContent = name;
    $(".words").textContent = file().film ? wordsAt(state.time, state.track, state.shift) : "";
    $(".seek span").style.width = `${share}%`;
    $(".seek u").style.left = `${share}%`;
    seek.setAttribute("aria-valuemax", Math.round(length));
    seek.setAttribute("aria-valuenow", Math.round(state.time));
    seek.setAttribute("aria-valuetext", `${clock(state.time)} of ${clock(length)}`);
    $(".time").innerHTML = length ? `${clock(state.time)} <span>/ ${clock(length)}</span>` : "";
    $(".loud span").style.width = `${state.muted ? 0 : state.volume * 100}%`;
    loud.setAttribute("aria-valuenow", Math.round(state.volume * 100));
    $(".speed").textContent = `${state.speed}×`;
    $(".speed").setAttribute("aria-expanded", !$(".speeds").hidden);
    $(".cc").setAttribute("aria-expanded", !$(".tracks").hidden);
    $(".cc").hidden = !file().film;
    $(".files").setAttribute("aria-expanded", !$(".list").hidden);
    $(".before").disabled = !length || (state.file === 0 && state.time < 3);
    $(".after").disabled = !length || state.file === FILES.length - 1;
    root.classList.toggle("quiet", Boolean(quiet));
    root.classList.toggle("listed", !$(".list").hidden);
    root.classList.toggle("bare", !length);
    root.classList.toggle("plain", !file().film);

    face(".play", state.playing ? "pause" : "play");
    $(".play").setAttribute("aria-label", state.playing ? "Pause" : "Play");
    $(".play").title = `${state.playing ? "Pause" : "Play"}  Space`;
    face(".mute", state.muted || !state.volume ? "mute" : "loud");

    start();
  };

  const draw = () => {
    if (file().film) {
      film.fit(canvas);
      film.draw(canvas, state.time);
    }
  };

  const view = () => {
    const now = file();
    canvas.hidden = !now.film;
    $(".song").hidden = !now.title;
    $(".empty").hidden = now !== EMPTY;

    if (now.title) {
      $(".song i").innerHTML = now.cover;
      $(".song strong").textContent = now.title;
      $(".song small").textContent = now.from;
      $(".song small:last-child").textContent = now.kind;
    }

    closeMenus();
    fillList();
    wake();
    draw();
    show();
  };
  const leave = () => {
    if (file().film && state.time > 30) {
      kept = state.time;
    }
  };
  const open = (index, time = 0) => {
    leave();
    state.file = index;
    state.time = time;
    state.playing = true;
    state.shift = 0;
    view();
  };
  const resume = () => {
    open(FILM, kept);
    say(`Resumed at ${clock(kept)}  Home: from start`, 4000);
  };
  const empty = () => {
    leave();
    state.file = -1;
    state.time = 0;
    state.playing = false;
    $(".list").hidden = true;
    $(".recent em").textContent = `${clock(kept)} of ${clock(film.LENGTH)}`;
    view();
  };
  const go = (time) => {
    state.time = clamp(time, file().length);
    draw();
    show();
  };
  const toggle = () => {
    if (!file().length) {
      return;
    }

    if (!state.playing && state.time >= file().length) {
      state.time = 0;
    }

    state.playing = !state.playing;
    show();
  };
  const jump = (by) => {
    if (file().length) {
      go(state.time + by);
      say(`${by > 0 ? "+" : "−"}${Math.abs(by)} s  ${clock(state.time)}`);
    }
  };
  /** The number stands above the bar, or in the label where there is no bar. */
  const sayVolume = () => {
    const text = `Volume ${Math.round(state.volume * 100)} %`;

    if (!loud.offsetWidth || root.classList.contains("quiet")) {
      say(text);
      return;
    }

    const tip = $(".loud em");
    tip.textContent = text;
    tip.hidden = false;
    clearTimeout(tipEnd);
    tipEnd = setTimeout(() => {
      tip.hidden = true;
    }, 1000);
  };
  const setVolume = (to) => {
    state.volume = Math.round(clamp(to, 1) * 100) / 100;
    state.muted = false;
    show();
    sayVolume();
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
  const faster = (by) => setSpeed(SPEEDS[clamp(SPEEDS.indexOf(state.speed) + by, SPEEDS.length - 1)]);
  const setTrack = (track) => {
    state.track = track;
    say(track ? `Subtitles: ${TRACKS[track]}` : "Subtitles off");
    fillMenus();
    show();
  };
  const shift = (by) => {
    if (file().film && state.track) {
      state.shift = Math.round((state.shift + by) * 10) / 10;
      say(`Subtitles ${state.shift < 0 ? "−" : "+"}${Math.abs(state.shift).toFixed(1)} s`);
      show();
    }
  };
  const repeat = () => {
    state.repeat = (state.repeat + 1) % REPEATS.length;
    say(REPEATS[state.repeat]);
  };
  /** What plays after the end, or -1: music goes on with the next song, and a film stops on its last picture. */
  const afterEnd = () => {
    const same = FILES.flatMap((entry, i) => (entry.film === file().film ? [i] : []));
    const later = same[same.indexOf(state.file) + 1] ?? -1;

    return [file().film ? -1 : later, state.file, later < 0 ? same[0] : later][state.repeat];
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
  /** Closes everything that lies on the picture. */
  const tidy = () => {
    closeMenus();
    sheet.hidden = true;
    $(".list").hidden = true;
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
      closeMenus();
      act();
      show();
    });
    return button;
  };
  const heading = (text) => {
    const line = document.createElement("p");
    line.textContent = text;
    return line;
  };
  function fillMenus() {
    $(".speeds").replaceChildren(...SPEEDS.map((speed) => choice(`${speed}×`, speed === state.speed, () => setSpeed(speed))));
    $(".tracks").replaceChildren(heading("Subtitles"), ...TRACKS.map((name, i) => choice(name, i === state.track, () => setTrack(i))));
  }
  function fillList() {
    $(".list").replaceChildren(heading(`Evening · ${FILES.length} files`), ...FILES.map((entry, i) => {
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

    // Who is at the button goes on in its menu.
    if (was && root.contains(document.activeElement)) {
      $(`${which} [aria-checked="true"]`).focus();
    }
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
    $(".seek em").hidden = !file().length;
    $(".seek em").textContent = clock(share * file().length);
    $(".seek em").style.left = `${Math.min(97, Math.max(3, share * 100))}%`;
  });
  seek.addEventListener("pointerleave", () => {
    $(".seek em").hidden = true;
  });

  const [recentFilm, recentHarbour, recentRain] = root.querySelectorAll(".recent");
  const clicks = [
    [$(".play"), toggle],
    [$(".before"), previous],
    [$(".after"), next],
    [$(".mute"), mute],
    [$(".speed"), () => menu(".speeds")],
    [$(".cc"), () => menu(".tracks")],
    [$(".files"), list],
    [$(".full"), full],
    [$(".open"), () => open(FILM)],
    [recentFilm, resume],
    [recentHarbour, () => open(1)],
    [recentRain, () => open(0)],
  ];

  for (const [button, act] of clicks) {
    button.addEventListener("click", act);
  }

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
    t: () => file().film && menu(".tracks"),
    g: () => shift(-0.1),
    h: () => shift(0.1),
    r: repeat,
    l: list,
    n: next,
    p: previous,
    ",": () => step(-1),
    ".": () => step(1),
    "[": () => faster(-1),
    "]": () => faster(1),
    Backspace: () => setSpeed(1),
    Home: () => go(0),
    End: () => go(file().length - 5),
    F1: () => {
      closeMenus();
      sheet.hidden = false;
    },
    "?": () => KEYS.F1(),
    ArrowLeft: () => jump(-5),
    ArrowRight: () => jump(5),
    ArrowUp: () => setVolume(state.volume + 0.05),
    ArrowDown: () => setVolume(state.volume - 0.05),
  };

  root.addEventListener("keydown", (event) => {
    // With Shift, these letters are for chapters and the sound, which this film does not have.
    const other = event.shiftKey && /^[ghnp]$/i.test(event.key);

    if (event.ctrlKey || event.metaKey || event.altKey || event.key === "Shift" || other) {
      return;
    }

    const onButton = event.target.tagName === "BUTTON";
    const item = event.target.closest(".menu button");
    const arrow = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1 }[event.key];

    if (!sheet.hidden) {
      sheet.hidden = !event.repeat;
    } else if (item && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      const items = [...item.parentNode.querySelectorAll("button")];
      items[(items.indexOf(item) - arrow + items.length) % items.length].focus();
    } else if (arrow && event.target === loud) {
      setVolume(state.volume + arrow * 0.05);
    } else if (arrow && event.target === seek) {
      jump(arrow * 5);
    } else if (/^[0-9]$/.test(event.key)) {
      go((file().length * event.key) / 10);
    } else if (event.key === "Escape" && (menuOpen() || !$(".list").hidden)) {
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

      // Held, it would go round and round.
      if (act !== repeat || !event.repeat) {
        act();
      }
    }

    event.preventDefault();
  });
  root.addEventListener("pointermove", wake);
  root.addEventListener("pointerdown", wake);
  // A click anywhere closes the sheet of the keys, and does nothing else.
  let eaten = false;
  root.addEventListener("pointerdown", (event) => {
    eaten = !sheet.hidden;

    if (eaten) {
      sheet.hidden = true;
      event.stopPropagation();
    }
  }, true);
  root.addEventListener("click", (event) => {
    if (eaten) {
      eaten = false;
      event.stopPropagation();
    }
  }, true);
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
        const then = afterEnd();

        if (then === state.file) {
          go(0);
        } else if (then >= 0) {
          open(then);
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
  new ResizeObserver(draw).observe(canvas);

  fillMenus();
  fillList();
  wake();
  show();

  return { root, state, FILM, TRACKS, SPEEDS, REPEATS, open, empty, go, tidy, wake, press: (key) => KEYS[key](), wordsAt, clock };
})();
