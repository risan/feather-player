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
    table.classList.toggle("moves", wanted === table);

    for (const button of all("[data-pause]")) {
      $("span", button).textContent = paused && !wanted ? "Play animations" : "Pause animations";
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
  const makeSteps = (element) => {
    let run = 0;
    let left = 0;
    let done = null;
    const start = animate(element, (time) => {
      left -= time;

      if (done && left <= 0) {
        const next = done;
        done = null;
        next();
      }

      return done !== null;
    });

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
  const tabs = all("#tour button");
  const tourSteps = makeSteps(table);
  const tour = { on: false, seconds: [9, 12, 12, 9] };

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
    pick(tabs, index);
    tabs[index].style.setProperty("--time", `${tour.seconds[index]}s`);
    chip.hidden = true;
    $("#player .list").hidden = true;
    const began = tour.seconds[index] * 1000;
    let spent = 0;
    tourSteps.play(async (wait) => {
      const counted = async (seconds) => {
        spent += seconds * 1000;
        await wait(seconds);
      };
      await SCENES[index](counted);
      await wait(Math.max(0.5, (began - spent) / 1000));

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
      pick(tabs, -1);
      chip.hidden = true;
      table.classList.remove("toured");
      told.textContent = own;

      if (wanted === table) {
        pause(true);
      }
    }
  };

  tabs.forEach((tab, index) => {
    tab.addEventListener("click", () => {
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
  perch.append(makeFeather(Math.round(perch.clientWidth * Math.min(2, devicePixelRatio))));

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

  uses.forEach((button, index) => button.addEventListener("click", () => use(index)));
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
  const pair = $("#pair");
  const wire = $("#wire");
  const moves = all("#moves button");
  const picture = $("canvas", screen);
  const label = $(".label", screen);

  // What each key does, by the name that the browser gives it.
  const DOES = {
    " ": "plays and pauses", k: "plays and pauses too", ArrowLeft: "goes back 5 seconds", ArrowRight: "goes on 5 seconds",
    ArrowUp: "makes it louder", ArrowDown: "makes it softer", Home: "goes to the start", m: "mutes", f: "fills the screen",
    n: "opens the next file", p: "opens the file before", l: "lists the files of the folder", s: "takes the next subtitles",
    a: "takes the next sound track", t: "opens the menu of sound and subtitles, or keeps the window on top with Ctrl",
    r: "repeats the file, then the folder", g: "shows subtitles earlier",
    h: "shows subtitles later", ",": "goes back one picture", ".": "goes on one picture", "[": "plays slower", "]": "plays faster",
    Backspace: "plays at normal speed", o: "opens a file, with Ctrl", v: "plays the link that you copied, with Ctrl", w: "closes the window, with Ctrl",
    End: "goes to the last 5 seconds", F1: "shows all of these keys",
    ...Object.fromEntries([..."0123456789"].map((digit) => [digit, digit === "0" ? "goes to the start too" : `goes to ${digit}0 % of the file`])),
  };
  const ROWS = [
    ["F1:1.2", ..."1234567890", "Home:1.5", "End:1.5"],
    ["Tab:1.5", ..."qwertyuiop[]", "Backspace:1.5:⌫"],
    ["Caps:1.8", ..."asdfghjkl;'", "Enter:2.2"],
    ["Shift:2.3", ..."zxcvbnm,./", "ArrowUp:1:↑", "Shift:1.7"],
    ["Control:1.5:Ctrl", "Meta:1.2:⊞", "Alt:1.2", " :6.3:Space", "Alt:1.2", "ArrowLeft:1:←", "ArrowDown:1:↓", "ArrowRight:1.6:→"],
  ];
  const caps = new Map();

  for (const row of ROWS) {
    const line = document.createElement("div");

    for (const entry of row) {
      const [name, wide = 1, text = name] = entry.length > 1 ? entry.split(":") : [entry];
      const cap = document.createElement("span");
      cap.textContent = text.length === 1 ? text.toUpperCase() : text;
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
  pair.after(spoken);

  const explain = (name) => {
    if (name in DOES) {
      const cap = document.createElement("kbd");
      cap.textContent = caps.get(name).textContent;
      $("#does").replaceChildren(cap, ` ${DOES[name]}.`);
    }
  };
  board.addEventListener("pointerover", (event) => explain(event.target.dataset.key));

  const shown = { time: 258.2, speed: 1, track: 1, shift: 0, playing: true };
  const showScreen = () => {
    film.fit(picture);
    film.draw(picture, shown.time);
    $(".words", screen).textContent = player.wordsAt(shown.time, shown.track, shown.shift);
    $(".line i", screen).style.width = `${(shown.time / film.LENGTH) * 100}%`;
  };
  const say = (text) => {
    label.textContent = text;
    label.hidden = !text;
  };
  const hit = async (wait, name, act) => {
    const cap = caps.get(name);
    cap.classList.add("down");
    explain(name);
    act();
    showScreen();
    roll();
    await wait(0.22);
    cap.classList.remove("down");
    await wait(0.75);
  };
  const jump = (by) => () => {
    shown.time += by;
    say(`${by > 0 ? "+" : "−"}${Math.abs(by)} s  ${player.clock(shown.time)}`);
  };
  const play = (on) => {
    shown.playing = on;
    say(on ? "Playing" : "Paused");
  };
  const speed = (to) => () => {
    shown.speed = to;
    say(`${to}×`);
  };
  const later = (to) => () => {
    shown.shift = to;
    say(`Subtitles +${to.toFixed(1)} s`);
  };
  const track = (to) => () => {
    shown.track = to;
    say(to ? `Subtitles: ${player.TRACKS[to]}` : "Subtitles off");
  };

  // For each feature: the key at the end of the line, and what happens.
  const MOVES = [
    ["ArrowRight", [["ArrowRight", jump(5)], ["ArrowRight", jump(5)], ["ArrowRight", jump(5)], ["ArrowLeft", jump(-5)], ["ArrowLeft", jump(-5)]]],
    [".", [[" ", () => play(false)], ...[1, 1, 1, -1, -1].map((by) => [by > 0 ? "." : ",", () => {
      say("");
      // More than one picture, so that the step can be seen in a drawing this small.
      shown.time += by / 4;
    }])]],
    ["]", [["]", speed(1.25)], ["]", speed(1.5)], ["]", speed(2)], ["Backspace", speed(1)], ["[", speed(0.75)], ["[", speed(0.5)]]],
    ["h", [["h", later(0.1)], ["h", later(0.2)], ["h", later(0.3)], ["h", later(0.4)], ["g", later(0.3)]]],
    ["s", [["s", track(2)], ["s", track(0)], ["s", track(1)], ["a", () => say("Sound: Commentary")], ["a", () => say("Sound: English")]]],
    ["f", [["f", () => screen.classList.add("whole")], [" ", () => play(false)], [" ", () => play(true)], ["f", () => screen.classList.remove("whole")]]],
  ];
  let current = 0;

  /** The line from the chosen feature to its key, around the keys above or below it. */
  const connect = () => {
    const box = pair.getBoundingClientRect();
    const from = moves[current].getBoundingClientRect();
    const cap = caps.get(MOVES[current][0]);
    const to = cap.getBoundingClientRect();
    const frame = board.getBoundingClientRect();
    const above = cap.parentNode !== board.lastChild && cap.parentNode !== board.children[3];
    const x1 = from.right - box.left;
    const y1 = from.top + from.height / 2 - box.top;
    const x2 = to.left + to.width / 2 - box.left;
    const y2 = (above ? to.top + 3 : to.bottom - 5) - box.top;
    const mid = (x1 + frame.left - box.left) / 2;
    const lane = (above ? frame.top - 13 : frame.bottom + 13) - box.top;
    const r = Math.min(10, Math.abs(lane - y1) / 2);
    const down = Math.sign(lane - y1) || 1;
    const turn = Math.sign(y2 - lane);
    $("path", wire).setAttribute("d", `M${x1} ${y1}H${mid - r}q${r} 0 ${r} ${r * down}V${lane - r * down}q0 ${r * down} ${r} ${r * down}H${x2 - 10}q10 0 10 ${10 * turn}V${y2}`);
    const [start, end] = all("circle", wire);
    start.setAttribute("cx", x1);
    start.setAttribute("cy", y1);
    end.setAttribute("cx", x2);
    end.setAttribute("cy", y2);
  };

  const keySteps = makeSteps(pair);
  const show = (index) => {
    current = index;
    pick(moves, index);
    connect();
    all(".down", board).forEach((cap) => cap.classList.remove("down"));
    screen.classList.remove("whole");
    say("");
    Object.assign(shown, { time: 258.2, speed: 1, track: 1, shift: 0, playing: true });
    showScreen();
    keySteps.play(async (wait) => {
      await wait(0.7);

      for (const [name, act] of MOVES[index][1]) {
        await hit(wait, name, act);
      }

      await wait(0.9);

      if (paused) {
        pause(true);
      } else {
        show((index + 1) % MOVES.length);
      }
    });
  };
  moves.forEach((button, index) => button.addEventListener("click", () => {
    if (paused) {
      pause(true, pair);
    }

    show(index);
  }));
  const roll = animate(picture, (time) => {
    if (shown.playing) {
      shown.time += time * shown.speed;
      showScreen();
    }

    return shown.playing;
  }, pair);
  show(0);
  new ResizeObserver(() => {
    connect();
    showScreen();
  }).observe(pair);

  let near = false;
  new IntersectionObserver(([entry]) => {
    near = entry.isIntersecting;
  }).observe(board);
  addEventListener("keydown", (event) => {
    const name = event.key.length === 1 ? event.key.toLowerCase() : event.key;

    if (near && caps.has(name)) {
      caps.get(name).classList.add("down");
      explain(name);

      // The page would scroll the keyboard away, and the browser would open its help.
      if (name === "F1" || (name === " " && event.target === document.body)) {
        event.preventDefault();
      }
    }
  });
  addEventListener("keyup", (event) => {
    const name = event.key.length === 1 ? event.key.toLowerCase() : event.key;
    caps.get(name)?.classList.remove("down");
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
    if (field.clientWidth && Math.abs(field.width / Math.min(2, devicePixelRatio) - field.clientWidth) > 1) {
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
