// The moving parts of the homepage around the player: the guided tour, the feather on the window, the
// memory of a PC, the keyboard, and the lake at the end. Each one draws only while somebody can see it.
"use strict";

(() => {
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const $ = (selector, from = document) => from.querySelector(selector);
  const all = (selector, from = document) => [...from.querySelectorAll(selector)];
  const clamp = (v, low, high) => Math.min(high, Math.max(low, v));
  const { state } = player;

  /** Set by the pause buttons. Somebody who wants no motion starts with a page that stands still. */
  let paused = still;
  /** The one part that a visitor asked for on a page that stands still. */
  let wanted = null;
  /** The pause stopped the film, so that the end of the pause starts it again. */
  let held = still;
  const waiting = new Set();

  /**
   * Calls `draw(seconds since the last picture)` for each picture while `element` is on the screen.
   * `part` is what a visitor can ask for on its own. `draw` returns false when there is nothing more to move, and the returned function starts it again.
   */
  const animate = (element, draw, part = element) => {
    let frame = 0;
    let last = 0;
    let seen = false;
    const tick = (now) => {
      frame = 0;
      const more = draw(last ? Math.min(0.1, (now - last) / 1000) : 0);
      last = more === false ? 0 : now;

      if (more !== false) {
        start();
      }
    };
    const start = () => {
      if (!seen || (paused && wanted !== part) || document.hidden) {
        last = 0;
      } else if (!frame) {
        frame = requestAnimationFrame(tick);
      }
    };
    new IntersectionObserver(([entry]) => {
      seen = entry.isIntersecting;
      start();
    }).observe(element);
    document.addEventListener("visibilitychange", start);
    waiting.add(start);
    return start;
  };

  const pause = (to, only = null) => {
    paused = to;
    wanted = only;
    document.documentElement.classList.toggle("paused", paused);
    const off = paused && !wanted;

    for (const button of all("[data-pause]")) {
      button.classList.toggle("off", off);
      $("span", button).textContent = off ? "Play animations" : "Pause animations";
    }

    for (const start of waiting) {
      start();
    }
  };

  for (const button of all("[data-pause]")) {
    button.addEventListener("click", () => {
      pause(!paused || Boolean(wanted));

      if (paused ? state.playing : held) {
        held = paused;

        if (state.playing === paused) {
          player.press("k");
        }
      }
    });
  }

  /** Marks one button of a group. */
  const pick = (buttons, index) => {
    buttons.forEach((button, i) => button.setAttribute("aria-pressed", i === index));
  };

  // Steps that wait for each other: `wait` counts only while its element is seen and nothing is paused.
  // `part` is what a visitor can ask for on its own, and `spend` gets the seconds that went by.
  const makeSteps = (element, part, spend = () => {}) => {
    let run = 0;
    let left = 0;
    let done = null;
    const start = animate(element, (time) => {
      left -= time;
      spend(time);

      if (done && left <= 0) {
        const next = done;
        done = null;
        next();
      }

      return done !== null;
    }, part);

    return {
      /** Runs `steps(wait)` in place of what runs now. */
      play: async (steps) => {
        const mine = ++run;
        done = null;
        const wait = (seconds) => new Promise((resolve) => {
          left = seconds;
          done = () => {
            if (mine === run) {
              resolve();
            }
          };
          start();
        });
        await steps(wait);
      },
      stop: () => {
        run++;
        done = null;
      },
    };
  };

  // ---- The tour of the player ----
  const table = $(".table");
  const hand = $("#hand");
  const chip = $("#chip");
  const told = $("#told");
  const own = told.textContent;
  const chapters = all("#tour button");
  const tour = { on: false, seconds: [9, 12, 12, 9], index: 0, spent: 0 };
  const fill = (time) => {
    tour.spent += time;
    chapters[tour.index].style.setProperty("--done", Math.min(1, tour.spent / tour.seconds[tour.index]));
  };
  const tourSteps = makeSteps(table, table, fill);

  const tell = (html) => {
    told.innerHTML = html;
  };

  /** Moves the drawn pointer to a control of the player, or to a place in per cent of it. */
  const move = async (wait, to, seconds = 0.9) => {
    const box = table.getBoundingClientRect();
    let [x, y] = to;

    if (typeof to === "string") {
      const target = $(to, player.root).getBoundingClientRect();
      x = ((target.left + target.width / 2 - box.left) / box.width) * 100;
      y = ((target.top + target.height / 2 - box.top) / box.height) * 100;
    }

    for (const thing of [hand, chip]) {
      thing.style.transitionDuration = `${seconds}s`;
      thing.style.left = `${x}%`;
      thing.style.top = `${y}%`;
    }

    player.wake();
    await wait(seconds + 0.15);
    player.wake();
  };
  const click = async (wait, to) => {
    await move(wait, to);
    hand.classList.add("down");
    await wait(0.15);
    hand.classList.remove("down");
    $(to, player.root).click();
    player.wake();
  };
  const strike = async (wait, key) => {
    player.press(key);
    await wait(0.6);
  };

  const SCENES = [
    async (wait) => {
      tell("Drop a file or a whole folder on the window.");
      player.empty();
      await move(wait, [104, 12], 0);
      chip.hidden = false;
      await wait(0.6);
      await move(wait, [52, 50], 1.6);
      await wait(0.25);
      chip.hidden = true;
      player.open(player.FILM, 126);
      tell("It plays, and the next time it goes on from the same place.");
      await move(wait, [70, 70], 0.8);
    },
    async (wait) => {
      tell("Pick another language in the menu…");

      if (state.file !== player.FILM) {
        player.open(player.FILM, 0);
      }

      state.track = 1;
      player.go(Math.floor(state.time / film.FALL) * film.FALL + 9.6);
      await move(wait, [60, 60], 0.6);
      await click(wait, ".cc");
      await wait(0.7);
      await click(wait, ".tracks button:nth-of-type(3)");
      await move(wait, [70, 60], 0.7);
      await wait(1);
      tell("…or press <kbd>S</kbd>.");
      await strike(wait, "s");
      await strike(wait, "s");
      await wait(0.7);
      tell("They come too soon? <kbd>H</kbd> shows them later, <kbd>G</kbd> earlier.");

      for (let i = 0; i < 4; i++) {
        await strike(wait, "h");
      }
    },
    async (wait) => {
      tell("<kbd>L</kbd> shows the files of the folder, in the order of Explorer.");

      if (state.file !== player.FILM) {
        player.open(player.FILM, 12);
      }

      await move(wait, [70, 60], 0.4);
      await click(wait, ".files");
      await wait(1);
      await click(wait, ".list button:nth-of-type(1)");
      await wait(2);
      tell("At the end of a song, the next one starts by itself.");
      await click(wait, ".files");
      await move(wait, [75, 60], 0.6);
      state.repeat = 0;
      player.go(214 - 1.5);
      await wait(2.5);
    },
    async (wait) => {
      tell("The empty window lists what you played last.");
      player.empty();
      await move(wait, [70, 75], 0.4);
      await wait(1.2);
      await click(wait, ".recent");
      tell("A long film goes on where you stopped. <kbd>Home</kbd> starts it again.");
      await move(wait, [70, 70], 0.8);
    },
  ];

  const scene = (index) => {
    tour.on = true;
    table.classList.add("toured");
    pick(chapters, index);
    Object.assign(tour, { index, spent: 0 });
    fill(0);
    // The scene before may have been cut off in the middle.
    chip.hidden = true;
    hand.classList.remove("down");
    player.tidy();
    tourSteps.play(async (wait) => {
      await SCENES[index](wait);
      await wait(Math.max(0.5, tour.seconds[index] - tour.spent));

      if (!paused) {
        scene((index + 1) % SCENES.length);
        return;
      }

      // Only this one was asked for.
      pause(true);

      if (state.playing) {
        player.press("k");
      }
    });
  };
  const leave = () => {
    if (tour.on) {
      tour.on = false;
      tourSteps.stop();
      pick(chapters, -1);
      chip.hidden = true;
      table.classList.remove("toured");
      told.textContent = own;

      if (wanted === table) {
        pause(true);
      }
    }
  };

  chapters.forEach((chapter, index) => {
    chapter.addEventListener("click", () => {
      if (paused) {
        pause(true, table);
      }

      scene(index);
    });
  });

  // The visitor takes over.
  player.root.addEventListener("pointerdown", leave);
  player.root.addEventListener("keydown", leave);

  if (!still) {
    scene(0);
  }

  // ---- The feather that rests on the window ----
  const perch = $("#perch");
  const bird = { height: still ? 0 : 430, speed: 0, side: 0, push: 0, phase: 0.4 };
  // A narrow window hides it, so it is drawn when it first has a width.
  new ResizeObserver((_, observer) => {
    if (perch.clientWidth) {
      observer.disconnect();
      perch.append(makeFeather(Math.round(perch.clientWidth * Math.min(2, devicePixelRatio))));
    }
  }).observe(perch);

  const hang = () => {
    const free = clamp(bird.height / 130, 0, 1);
    const x = bird.side + Math.sin(bird.phase) * 70 * free;
    const angle = Math.cos(bird.phase) * 26 * free - 4;
    perch.style.transform = `translate(${x}px, ${-bird.height}px) rotate(${angle}deg) scaleY(${0.55 + 0.35 * free})`;
  };
  const fall = animate(table, (time) => {
    // Air holds it: it soon falls at the same speed.
    bird.speed += (-88 - bird.speed) * Math.min(1, time * 2.4);
    bird.height = Math.max(0, bird.height + bird.speed * time);
    bird.push *= 1 - Math.min(1, time * 1.6);
    bird.side = clamp(bird.side + bird.push * time, -260, 40);
    bird.phase += time * 2.1;
    hang();
    return bird.height > 0;
  });
  hang();

  addEventListener("pointermove", (event) => {
    const box = perch.getBoundingClientRect();
    const x = event.clientX - (box.left + box.width / 2);
    const y = event.clientY - (box.top + box.height / 2);

    if (!paused && Math.abs(x) < box.width / 2 && Math.abs(y) < 45 && bird.speed < 60) {
      bird.speed = 300;
      bird.push = -Math.sign(x || 1) * 130;
      fall();
    }
  }, { passive: true });

  // ---- The memory of a PC, 1 MB for each dot ----
  const field = $("#field");
  const found = $("#found");
  const uses = all("#uses button");
  const DOTS = 8192;
  const pen = field.getContext("2d");
  const memory = { mb: 7, dots: [], clock: 0, step: 8, glow: 0, x: -999, y: -999 };

  const lay = () => {
    const w = field.clientWidth;
    // As many rows as fit a band of a pleasant height.
    const step = Math.max(4.2, Math.sqrt((w * clamp(w * 0.28, 260, 400)) / DOTS));
    const columns = Math.floor(w / step);

    // A page that opens out of sight can have no size yet. The observer below calls again.
    if (!columns) {
      return;
    }

    const rows = Math.ceil(DOTS / columns);
    const scale = Math.min(2, devicePixelRatio);
    field.style.height = `${rows * step + step}px`;
    field.width = w * scale;
    field.height = (rows * step + step) * scale;
    pen.setTransform(scale, 0, 0, scale, 0, 0);
    memory.step = step;

    // The player's dots lie together, in the shape of a feather.
    const cx = columns * (w < 640 ? 0.3 : 0.64);
    const cy = rows * 0.52;
    const near = (x, y) => {
      const along = (x - cx) * 0.8 - (y - cy) * 0.6;
      const across = (x - cx) * 0.6 + (y - cy) * 0.8;
      return Math.hypot(along / 2.3, across);
    };
    memory.dots = Array.from({ length: DOTS }, (_, i) => {
      const column = i % columns;
      const row = Math.floor(i / columns);
      return { x: (column + 0.75) * step, y: (row + 0.75) * step, near: near(column, row), order: 0 };
    });
    [...memory.dots].sort((a, b) => a.near - b.near).forEach((dot, order) => {
      dot.order = order;
    });
    found.style.left = `${cx * step}px`;
    found.style.top = `${cy * step}px`;
  };

  const SHADES = ["#2b3565", "#364279", "#43518f", "#5363a8", "#6679c4"];
  const paint = () => {
    const { step, clock: t, mb } = memory;
    const size = step * 0.42;
    pen.clearRect(0, 0, field.clientWidth, field.clientHeight);
    const shades = SHADES.map(() => new Path2D());
    const lit = new Path2D();

    for (const dot of memory.dots) {
      // A gust that runs over the dots, and the pointer that blows them aside.
      const gust = Math.sin(dot.x * 0.008 - t * 1.1 + Math.sin(dot.y * 0.02 + t * 0.4)) * 0.5 + 0.5;
      let x = dot.x + gust * step * 0.5;
      let y = dot.y - gust * step * 0.35;
      const dx = x - memory.x;
      const dy = y - memory.y;
      const far = dx * dx + dy * dy;

      if (far < 6400) {
        const push = ((1 - far / 6400) * 22) / Math.sqrt(far + 1);
        x += dx * push;
        y += dy * push;
      }

      if (dot.order < mb) {
        const large = step * 0.8;
        lit.rect(x - large / 2, y - large / 2, large, large);
      } else {
        shades[Math.min(4, Math.floor(gust * 5))].rect(x - size / 2, y - size / 2, size, size);
      }
    }

    shades.forEach((path, i) => {
      pen.fillStyle = SHADES[i];
      pen.fill(path);
    });
    pen.fillStyle = "#ffb84a";
    pen.shadowColor = "#ffb84a";
    pen.shadowBlur = 14;
    pen.fill(lit);
    pen.shadowBlur = 0;
  };
  const use = (index) => {
    memory.mb = Number(uses[index].dataset.mb);
    pick(uses, index);
    field.setAttribute("aria-label", `8,192 dots, of which ${memory.mb} are amber`);
    found.textContent = `Here: ${memory.mb} of 8,192 MB`;
    paint();
  };

  uses.forEach((button, index) => {
    const mb = Number(button.dataset.mb);
    const rows = Math.ceil(mb / 10);
    // The full rows lie at the bottom, as in a real pile.
    const pile = Array.from({ length: mb }, (_, i) => `M${(i % 10) * 6} ${(rows - 1 - Math.floor(i / 10)) * 6}h4v4h-4z`).join("");
    button.insertAdjacentHTML("afterbegin", `<svg viewBox="0 0 58 ${rows * 6 - 2}" aria-hidden="true"><path d="${pile}"/></svg>`);
    button.addEventListener("click", () => use(index));
  });
  field.addEventListener("pointermove", (event) => {
    const box = field.getBoundingClientRect();
    memory.x = event.clientX - box.left;
    memory.y = event.clientY - box.top;
  });
  field.addEventListener("pointerleave", () => {
    memory.x = -999;
  });
  lay();
  use(1);
  animate(field, (time) => {
    memory.clock += time;
    paint();
  });

  // ---- The keyboard ----
  const board = $("#board");
  const screen = $("#screen");
  const trio = $("#trio");
  const tips = all(".tips button", trio);
  const picture = $("canvas", screen);
  const label = $(".label", screen);

  // What each key does, by the name that the browser gives it.
  const DOES = {
    " ": "plays and pauses", k: "plays and pauses too", ArrowLeft: "goes back 5 seconds", ArrowRight: "goes on 5 seconds",
    ArrowUp: "makes it louder", ArrowDown: "makes it softer", Home: "goes to the start", m: "mutes", f: "fills the screen",
    n: "opens the next file, or goes to the next chapter with Shift", p: "opens the file before, or goes a chapter back with Shift", l: "lists the files of the folder", s: "takes the next subtitles, or saves the picture with Ctrl",
    a: "takes the next sound track", t: "opens the menu of sound and subtitles, or keeps the window on top with Ctrl",
    r: "repeats the file, then the folder", g: "shows subtitles earlier, or plays the sound earlier with Shift",
    h: "shows subtitles later, or plays the sound later with Shift", ",": "goes back one picture", ".": "goes on one picture", "[": "plays slower", "]": "plays faster",
    Backspace: "plays at normal speed", o: "opens a file, with Ctrl", v: "plays the link that you copied, with Ctrl", w: "closes the window, with Ctrl",
    End: "goes to the last 5 seconds", F1: "shows all of these keys",
    ...Object.fromEntries([..."0123456789"].map((digit) => [digit, digit === "0" ? "goes to the start too" : `goes to ${digit}0 % of the file`])),
  };
  const ROWS = [
    ["F1:1.2", ..."1234567890", "Home:1.75", "End:1.4"],
    ["Tab:1.5", ..."qwertyuiop[]", "Backspace:1.5"],
    ["Caps:1.8", ..."asdfghjkl;'", "Enter:2.2"],
    ["Shift:2.3", ..."zxcvbnm,./", "ArrowUp", "Shift:1.7"],
    ["Control:1.5:Ctrl", "Meta:1.2", "Alt:1.2", " :6.3:Space", "Alt:1.2", "ArrowLeft", "ArrowDown", "ArrowRight:1.6"],
  ];
  // Drawn, because the font has none of these signs.
  const SIGNS = {
    ArrowLeft: "M20 12H4m6-6-6 6 6 6", ArrowRight: "M4 12h16m-6-6 6 6-6 6", ArrowUp: "M12 20V4m-6 6 6-6 6 6", ArrowDown: "M12 4v16m-6-6 6 6 6-6",
    Backspace: "M21 5H9l-6 7 6 7h12zM12 9.5l5 5m0-5-5 5", Meta: "M4 4h7v7H4zm9 0h7v7h-7zm-9 9h7v7H4zm9 0h7v7h-7z",
  };
  const caps = new Map();

  for (const row of ROWS) {
    const line = document.createElement("div");

    for (const entry of row) {
      const [name, wide = 1, text = name] = entry.length > 1 ? entry.split(":") : [entry];
      const cap = document.createElement("span");

      if (name in SIGNS) {
        cap.innerHTML = `<svg class="sign" viewBox="0 0 24 24"><path d="${SIGNS[name]}"/></svg>`;
      } else {
        cap.textContent = text.length === 1 ? text.toUpperCase() : text;
      }

      cap.style.flexGrow = wide;
      cap.classList.toggle("used", name in DOES);
      cap.dataset.key = name;
      caps.set(name, cap);
      line.append(cap);
    }

    board.append(line);
  }

  // The keyboard is a picture, so this says it to a screen reader.
  const NAMES = { ",": "Comma", ".": "Full stop", "[": "Left bracket", "]": "Right bracket", Backspace: "Backspace", ArrowLeft: "Left", ArrowRight: "Right", ArrowUp: "Up", ArrowDown: "Down" };
  const spoken = document.createElement("ul");
  spoken.className = "unseen";
  spoken.append(...Object.keys(DOES).map((name) => {
    const line = document.createElement("li");
    line.textContent = `${NAMES[name] ?? caps.get(name).textContent} ${DOES[name]}.`;
    return line;
  }));
  trio.after(spoken);

  const explain = (name) => {
    if (name in DOES) {
      const cap = document.createElement("kbd");
      cap.innerHTML = caps.get(name).innerHTML;
      $("#does").replaceChildren(cap, ` ${DOES[name]}.`);
    }
  };

  const START = { time: 258.2, speed: 1, track: 1, shift: 0, playing: true, volume: 70, muted: false, comment: false, repeat: 0 };
  const shown = { ...START };
  const showScreen = () => {
    film.fit(picture);
    film.draw(picture, shown.time);
    $(".words", screen).textContent = player.wordsAt(shown.time, shown.track, shown.shift);
    $(".line i", screen).style.width = `${(shown.time / film.LENGTH) * 100}%`;
  };
  let labelEnd = 0;
  const say = (text) => {
    label.textContent = text;
    label.hidden = !text;
    clearTimeout(labelEnd);
    labelEnd = setTimeout(() => {
      label.hidden = true;
    }, 1500);
  };
  const go = (time) => {
    shown.time = clamp(time, 0, film.LENGTH);
  };
  const seek = (time) => {
    go(time);
    say(player.clock(shown.time));
  };
  const jump = (by) => {
    go(shown.time + by);
    say(`${by > 0 ? "+" : "−"}${Math.abs(by)} s  ${player.clock(shown.time)}`);
  };
  const toggle = () => {
    if (!shown.playing && shown.time >= film.LENGTH) {
      go(0);
    }

    shown.playing = !shown.playing;
    say(shown.playing ? "Playing" : "Paused");
  };
  const step = (by) => {
    shown.playing = false;
    // More than one picture, so that the step can be seen in a drawing this small.
    go(shown.time + by / 4);
    say("");
  };
  const setSpeed = (speed) => {
    shown.speed = speed;
    say(`${speed}×`);
  };
  const faster = (by) => setSpeed(player.SPEEDS[clamp(player.SPEEDS.indexOf(shown.speed) + by, 0, player.SPEEDS.length - 1)]);
  const shift = (by) => {
    shown.shift = Math.round((shown.shift + by) * 10) / 10;
    say(`Subtitles ${shown.shift < 0 ? "−" : "+"}${Math.abs(shown.shift).toFixed(1)} s`);
  };
  const setVolume = (by) => {
    shown.volume = clamp(shown.volume + by, 0, 100);
    shown.muted = false;
    say(`Volume ${shown.volume} %`);
  };

  const whole = (on) => {
    screen.classList.toggle("whole", on);
    say("");
  };

  // What the small screen shows for a key. The others only say what they do.
  const ACTS = {
    " ": toggle, k: toggle,
    ArrowLeft: () => jump(-5), ArrowRight: () => jump(5), ArrowUp: () => setVolume(5), ArrowDown: () => setVolume(-5),
    ",": () => step(-1), ".": () => step(1), "[": () => faster(-1), "]": () => faster(1), Backspace: () => setSpeed(1),
    g: () => shift(-0.1), h: () => shift(0.1), f: () => whole(),
    p: () => seek(0),
    m: () => {
      shown.muted = !shown.muted;
      say(shown.muted ? "Muted" : `Volume ${shown.volume} %`);
    },
    s: () => {
      shown.track = (shown.track + 1) % player.TRACKS.length;
      say(shown.track ? `Subtitles: ${player.TRACKS[shown.track]}` : "Subtitles off");
    },
    a: () => {
      shown.comment = !shown.comment;
      say(`Sound: ${shown.comment ? "Commentary" : "English"}`);
    },
    r: () => {
      shown.repeat = (shown.repeat + 1) % player.REPEATS.length;
      say(player.REPEATS[shown.repeat]);
    },
    Home: () => seek(0), End: () => seek(film.LENGTH - 5),
    ...Object.fromEntries([..."0123456789"].map((digit) => [digit, () => seek((film.LENGTH * digit) / 10)])),
  };
  /** The key on the keyboard, and beside the tip that is about it. */
  const alike = (name) => all("[data-key]", trio).filter((cap) => cap.dataset.key === name);
  const down = (name) => alike(name).forEach((cap) => cap.classList.add("down"));
  const up = (name) => alike(name).forEach((cap) => cap.classList.remove("down"));
  const act = (name) => {
    explain(name);
    ACTS[name]?.();
    showScreen();
    roll();
  };

  // The keys that each tip presses.
  const PRESSES = [
    ["s", "s", "s", "a", "a"],
    ["h", "h", "h", "h", "g"],
    ["f", " ", " ", "f"],
    ["]", "]", "]", "Backspace", "[", "["],
    [".", ".", ".", ",", ","],
    ["ArrowRight", "ArrowRight", "ArrowRight", "ArrowLeft", "ArrowLeft"],
  ];
  const keySteps = makeSteps(picture, trio);
  /** Marks the keys of a tip, or of none. */
  const mark = (index) => {
    pick(tips, index);
    all(".down, .now", trio).forEach((cap) => cap.classList.remove("down", "now"));

    if (index >= 0) {
      all("kbd", tips[index]).forEach((cap) => caps.get(cap.dataset.key).classList.add("now"));
    }
  };
  const show = (index) => {
    mark(index);
    screen.classList.remove("whole");
    say("");
    Object.assign(shown, START);
    showScreen();
    roll();
    keySteps.play(async (wait) => {
      await wait(0.7);

      for (const name of PRESSES[index]) {
        down(name);
        act(name);
        await wait(0.22);
        up(name);
        await wait(0.75);
      }

      await wait(0.9);

      if (paused) {
        pause(true);
      } else {
        show((index + 1) % PRESSES.length);
      }
    });
  };
  tips.forEach((button, index) => button.addEventListener("click", () => {
    if (paused) {
      pause(true, trio);
    }

    // On a phone, the film may be above what is seen.
    $(".win", screen).scrollIntoView({ block: "nearest" });
    show(index);
  }));
  const roll = animate(picture, (time) => {
    if (shown.playing) {
      go(shown.time + time * shown.speed);

      if (shown.time >= film.LENGTH) {
        // The folder has only this film, so both kinds of repeat start it again.
        shown.playing = shown.repeat > 0;
        go(shown.playing ? 0 : film.LENGTH);
      }

      showScreen();
    }

    return shown.playing;
  }, trio);
  show(0);
  new ResizeObserver(showScreen).observe(picture);

  // The keyboard and its film are a picture, so this says to a screen reader what a visitor changed.
  const heard = document.createElement("p");
  heard.className = "unseen";
  heard.setAttribute("role", "status");
  trio.after(heard);

  /** The visitor takes over, so the tips stop. */
  const take = (change) => {
    keySteps.stop();
    mark(-1);

    // On a page that stands still the film stands still too, until somebody plays it.
    if (paused && wanted !== trio) {
      shown.playing = false;
    }

    say("");
    change();

    if (paused) {
      pause(true, shown.playing ? trio : null);
    }

    heard.textContent = label.textContent;
  };
  // `event` knows which of Ctrl, Shift and the like were held.
  const press = (name, event) => take(() => {
    const long = event.ctrlKey && { ArrowLeft: -60, ArrowRight: 60 }[name];
    // This film has no chapters, and its sound is made up.
    const other = event.ctrlKey || event.metaKey || event.altKey || (event.shiftKey && "ghnp".includes(name));
    down(name);

    if (long) {
      jump(long);
      showScreen();
    } else if (other) {
      explain(name);
    } else {
      act(name);
    }
  });
  board.addEventListener("pointerover", (event) => {
    if (event.pointerType === "mouse") {
      explain(event.target.closest("[data-key]")?.dataset.key);
    }
  });
  const tap = (name, event) => {
    if (name in DOES) {
      press(name, event);
      setTimeout(up, 160, name);
    }
  };
  // A click and not the first touch, which may be the start of a scroll.
  board.addEventListener("click", (event) => tap(event.target.closest("[data-key]")?.dataset.key, event));

  $(".win", screen).addEventListener("dblclick", () => take(() => whole()));

  // The other keys act once for each press, as in the program.
  const HELD = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "g", "h", "[", "]", ",", "."];
  let near = false;
  new IntersectionObserver(([entry]) => {
    near = entry.isIntersecting;
  }).observe(board);
  addEventListener("keydown", (event) => {
    const name = event.key.length === 1 ? event.key.toLowerCase() : event.key;

    // The player at the top has taken its keys already, and a strip of film scrolls with them.
    if (!near || event.defaultPrevented || event.target.closest?.(".strip")) {
      return;
    }

    if (name === "Escape" && screen.classList.contains("whole")) {
      take(() => whole(false));
      return;
    }

    if (!(name in DOES)) {
      if (caps.has(name)) {
        down(name);
      }

      return;
    }

    // On a button or a question, the space bar belongs to that.
    if (name === " " && event.target !== document.body) {
      return;
    }

    if (!event.repeat || HELD.includes(name)) {
      press(name, event);
    }

    // The page would scroll the keyboard away, and the browser would open its help or a window for files.
    if (name === "F1" || name === " " || (event.ctrlKey && "so".includes(name))) {
      event.preventDefault();
    }
  });
  addEventListener("keyup", (event) => {
    up(event.key.length === 1 ? event.key.toLowerCase() : event.key);
  });

  // ---- The laptop, in place of the flat scene ----
  new IntersectionObserver(async ([entry], observer) => {
    if (!entry.isIntersecting) {
      return;
    }

    observer.disconnect();
    const canvas = document.createElement("canvas");
    let laptop;

    try {
      const { makeLaptop } = await import("/laptop.js");
      await document.fonts.ready;
      laptop = await makeLaptop(screen, canvas, () => {
        const index = tips.findIndex((tip) => tip.getAttribute("aria-pressed") === "true");

        // The tip has pressed its keys under the closed lid, so it starts again.
        if (index >= 0) {
          show(index);
        }
      });
    } catch {
      // The file did not come, or this PC cannot draw it fast: the flat scene stays.
      return;
    }

    screen.append(canvas);
    screen.classList.add("solid");
    let slow = 0;
    animate(canvas, (time) => {
      if (still) {
        laptop?.settle();
        return;
      }

      laptop?.move(time);
      slow = time >= 0.1 ? slow + 1 : 0;

      // Two seconds with less than 10 pictures each: this PC is too slow for it.
      if (slow > 20) {
        flat();
      }
    }, trio);
    // On a page that stands still, each change is one new picture.
    const settle = () => {
      if (paused && wanted !== trio) {
        laptop.settle();
      }
    };
    const changes = new MutationObserver(settle);
    const flat = () => {
      changes.disconnect();
      waiting.delete(settle);
      canvas.remove();
      screen.classList.remove("solid");
      laptop?.dispose();
      laptop = null;
    };

    for (const part of [screen, ...all(".tips", trio)]) {
      changes.observe(part, { subtree: true, childList: true, attributes: true });
    }

    waiting.add(settle);
    settle();
    canvas.addEventListener("webglcontextlost", flat);

    canvas.addEventListener("click", (event) => tap(laptop.keyAt(event), event));
    canvas.addEventListener("dblclick", (event) => {
      if (laptop.onPlayer(event)) {
        take(() => whole());
      }
    });
    let over;
    canvas.addEventListener("pointermove", (event) => {
      const name = event.pointerType === "mouse" ? laptop.keyAt(event) : over;

      if (name !== over) {
        over = name;
        canvas.style.cursor = name in DOES ? "pointer" : "";
        explain(name);
      }
    });
  }, { rootMargin: "1200px" }).observe(screen);

  // ---- The strips of film with all features ----
  // A finger leaves its hover behind.
  const looked = matchMedia("(hover: hover)").matches ? ":hover, :focus-visible" : ":focus-visible";
  all(".strip").forEach((strip, index) => {
    const stock = strip.firstElementChild;
    const speed = index ? -26 : 26;
    let at = 0;
    /** Seconds until it moves on after somebody moved it. */
    let rest = 0;
    let held = false;

    // The same film two times more, so that it has no end on the widest screen.
    const parts = [...stock.children];

    for (const part of [...parts, ...parts]) {
      const copy = part.cloneNode(true);
      copy.setAttribute("aria-hidden", "true");
      stock.append(copy);
    }

    const put = (to) => {
      const round = stock.offsetWidth / 3;
      at = ((to % round) + round) % round;
      strip.scrollLeft = at;
      // What is left of a pixel, or a slow strip would move in jerks.
      stock.style.translate = `${strip.scrollLeft - at}px`;
    };

    animate(strip, (time) => {
      rest = Math.max(0, rest - time);

      if (!held && !rest && !strip.matches(looked)) {
        // Somebody may have moved it, also while everything was paused.
        put((Math.abs(strip.scrollLeft - at) > 1 ? strip.scrollLeft : at) + speed * time);
      }
    });

    for (const [name, seconds] of [["touchstart", Infinity], ["touchend", 2], ["touchcancel", 2], ["wheel", 2], ["keydown", 2]]) {
      strip.addEventListener(name, () => {
        rest = seconds;
      }, { passive: true });
    }

    // A mouse pulls it, as a finger does by itself.
    strip.addEventListener("pointerdown", (event) => {
      if (event.pointerType === "mouse") {
        held = true;
        strip.setPointerCapture(event.pointerId);
      }
    });
    strip.addEventListener("pointermove", (event) => {
      if (held) {
        put(strip.scrollLeft - event.movementX);
      }
    });
    strip.addEventListener("lostpointercapture", () => {
      held = false;
    });
  });

  // ---- The lake at night ----
  const lake = $("#lake");
  const night = { time: film.FALL * 7 + 26 };
  const drawLake = () => {
    film.fit(lake);
    film.draw(lake, night.time);
  };
  new ResizeObserver(drawLake).observe(lake);
  animate(lake, (time) => {
    night.time += time;

    // One feather after another, and it never gets morning.
    if (night.time >= film.LENGTH) {
      night.time -= film.FALL;
    }

    drawLake();
  });

  new ResizeObserver(() => {
    if (!memory.dots.length || Math.abs(field.width / Math.min(2, devicePixelRatio) - field.clientWidth) > 1) {
      lay();
      paint();
    }
  }).observe(field);

  // A link to an answer opens it.
  const answer = () => {
    const target = location.hash && document.getElementById(location.hash.slice(1));

    if (target instanceof HTMLDetailsElement) {
      target.open = true;
    }
  };
  addEventListener("hashchange", answer);
  answer();

  if (still) {
    pause(true);
  }
})();
