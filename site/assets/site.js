(() => {
  const html = document.documentElement;
  const root = html.dataset.root;
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const systemDark = matchMedia("(prefers-color-scheme: dark)");
  const $ = selector => document.querySelector(selector);
  const label = (button, text) => {
    button.title = text;
    button.setAttribute("aria-label", text);
  };
  const save = select => {
    try { localStorage.setItem(`jetman.${select.id}`, select.value); } catch { /* storage disabled */ }
  };

  function setupNavigation() {
    const language = $("#language");
    const bar = $(".bar");
    const menu = $(".menu-toggle");
    const nav = $("#navigation");
    language.value = html.lang;
    window.addEventListener("pageshow", () => {
      language.value = html.lang;
      $("#theme").value = html.dataset.theme;
      toggle(false);
    });
    language.onchange = () => {
      save(language);
      location.assign(`${root}${language.value}/${location.hash}`);
    };

    function toggle(open) {
      bar.classList.toggle("open", open);
      menu.setAttribute("aria-expanded", String(open));
    }
    menu.onclick = () => {
      toggle(!bar.classList.contains("open"));
      if (bar.classList.contains("open")) nav.querySelector("a").focus();
    };
    nav.onclick = () => toggle(false);
    document.addEventListener("pointerdown", event => {
      if (!bar.contains(event.target)) toggle(false);
    });
    document.addEventListener("focusin", event => {
      if (!bar.contains(event.target)) toggle(false);
    });
    bar.addEventListener("keydown", event => {
      if (event.key === "Escape" && bar.classList.contains("open")) {
        toggle(false);
        menu.focus();
      }
    });
    matchMedia("(max-width: 940px)").onchange = () => toggle(false);
  }

  function setupOptics() {
    const hero = $(".hero");
    const prism = $(".prism");
    const lens = $(".lens");
    const motion = $(".motion");
    const pointer = matchMedia("(hover: hover) and (pointer: fine) and (min-width: 781px)");
    let visible = true;
    let paused = false;

    function tilt(x, y) {
      prism.style.setProperty("--tilt-x", `${-y * 4}deg`);
      prism.style.setProperty("--tilt-y", `${x * 6}deg`);
    }
    function follow(event) {
      const box = hero.getBoundingClientRect();
      tilt((event.clientX - box.left) / box.width - .5, (event.clientY - box.top) / box.height - .5);
    }
    function refract() {
      if (prism.classList.contains("excited")) return;
      // Cue the light just before impact, leaving the dial and float uninterrupted.
      for (const animation of prism.getAnimations({ subtree: true })) {
        const timing = animation.effect.getTiming();
        if (timing.iterations === Infinity) animation.currentTime = timing.duration * .19;
      }
      prism.classList.add("excited");
    }
    $(".burst").onanimationend = () => prism.classList.remove("excited");
    function sync() {
      const playing = !paused && !document.hidden && visible && !reduced.matches;
      hero.classList.toggle("moving", !reduced.matches);
      hero.style.setProperty("--play-state", playing ? "running" : "paused");
      hero.onpointermove = playing && pointer.matches ? follow : null;
      lens.onpointerenter = hero.onpointermove ? refract : null;
      lens.onpointerup = playing && !pointer.matches ? refract : null;
      if (reduced.matches) prism.classList.remove("excited");
      if (!hero.onpointermove) tilt(0, 0);
    }
    hero.onpointerleave = () => tilt(0, 0);
    motion.onclick = () => {
      paused = !paused;
      motion.classList.toggle("paused", paused);
      label(motion, paused ? motion.dataset.play : motion.dataset.pause);
      sync();
    };
    reduced.onchange = pointer.onchange = sync;
    document.addEventListener("visibilitychange", sync);
    sync();

    if ("IntersectionObserver" in window) {
      new IntersectionObserver(([entry]) => {
        visible = entry.isIntersecting;
        sync();
      }).observe(hero);
      const reveal = new IntersectionObserver(entries => {
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          entry.target.classList.add("entered");
          reveal.unobserve(entry.target);
        }
      }, { threshold: .3 });
      reveal.observe($(".trace"));
      reveal.observe($(".workflow ol"));
    }
  }

  function setupPreview() {
    const theme = $("#theme");
    const locale = $("#preview").dataset.language;
    const choices = [...document.querySelectorAll("[data-shot]")];
    const frame = $(".frame");
    const zoom = $(".zoom");
    const caption = $("#caption");
    const dialog = $("dialog");
    const canvas = $(".canvas");
    const title = $(".controls [role=status]");
    const size = $(".size");
    let selected = 0;
    let revision = 0;

    function setActual(actual) {
      canvas.classList.toggle("actual", actual);
      size.classList.toggle("actual", actual);
      label(size, actual ? size.dataset.fit : size.dataset.actual);
      canvas.scrollTo(0, 0);
    }

    function showInDialog(image) {
      title.textContent = image.alt;
      canvas.replaceChildren(image.cloneNode());
      setActual(false);
    }

    // Fetch just the requested screenshot. A slow decode must not replace a
    // newer choice when the user switches theme or navigates quickly.
    async function select(index) {
      selected = (index + choices.length) % choices.length;
      const current = ++revision;
      const choice = choices[selected];
      const dark = theme.value === "system" ? systemDark.matches : theme.value === "dark";
      const url = `${root}assets/shots/${choice.dataset.shot}-${dark ? "dark" : "light"}-${locale}.png`;
      choices.forEach(button => button.setAttribute("aria-pressed", String(button === choice)));
      const strip = $(".switch");
      const offset = choice.getBoundingClientRect().left - strip.getBoundingClientRect().left;
      if (offset < 0 || offset + choice.offsetWidth > strip.clientWidth) {
        strip.scrollBy({
          left: offset + (choice.offsetWidth - strip.clientWidth) / 2,
          behavior: reduced.matches ? "instant" : "smooth",
        });
      }
      frame.setAttribute("aria-busy", "true");
      canvas.setAttribute("aria-busy", "true");
      // Keep both launchers focusable so Escape can return to the opener even
      // if another screenshot is still decoding.
      frame.setAttribute("aria-disabled", "true");
      zoom.setAttribute("aria-disabled", "true");
      const image = new Image();
      image.alt = `JetMan · ${choice.textContent}`;
      image.decoding = "async";
      image.src = url;
      try {
        await image.decode();
        if (current !== revision) return;
        frame.replaceChildren(image);
        if (dialog.open) showInDialog(image);
        caption.textContent = choice.dataset.caption;
        frame.removeAttribute("aria-disabled");
        zoom.removeAttribute("aria-disabled");
      } catch {
        if (current !== revision) return;
        if (dialog.open) {
          dialog.close();
          choice.focus({ preventScroll: true });
        }
        frame.replaceChildren();
        caption.textContent = caption.dataset.error;
      } finally {
        if (current === revision) {
          frame.removeAttribute("aria-busy");
          canvas.removeAttribute("aria-busy");
        }
      }
    }
    choices.forEach((button, index) => {
      button.onclick = () => select(index);
      button.onkeydown = event => {
        const actions = { ArrowRight: index + 1, ArrowLeft: index - 1, Home: 0, End: choices.length - 1 };
        if (!(event.key in actions)) return;
        event.preventDefault();
        select(actions[event.key]);
        choices[selected].focus({ preventScroll: true });
      };
    });

    frame.onclick = zoom.onclick = () => {
      if (frame.hasAttribute("aria-disabled")) return;
      showInDialog(frame.querySelector("img"));
      dialog.showModal();
    };
    $(".close").onclick = () => dialog.close();
    $(".prev").onclick = () => select(selected - 1);
    $(".next").onclick = () => select(selected + 1);
    size.onclick = () => setActual(!canvas.classList.contains("actual"));
    canvas.onclick = event => {
      if (event.target.tagName === "IMG") size.click();
    };
    dialog.onkeydown = event => {
      if (canvas.classList.contains("actual") && event.target === canvas) return;
      if (event.key === "ArrowLeft") select(selected - 1);
      if (event.key === "ArrowRight") select(selected + 1);
    };
    dialog.onclick = event => {
      if (event.target === dialog) dialog.close();
    };
    dialog.onclose = () => canvas.replaceChildren();

    theme.value = html.dataset.theme;
    theme.onchange = () => {
      html.dataset.theme = theme.value;
      save(theme);
      select(selected);
    };
    systemDark.onchange = () => {
      if (theme.value === "system") select(selected);
    };
    select(0);
  }

  function setupCommand() {
    const copy = $(".copy");
    const feedback = $(".feedback");
    let reset;
    copy.onclick = async () => {
      clearTimeout(reset);
      try {
        await navigator.clipboard.writeText($(".command code").textContent);
        feedback.textContent = feedback.dataset.success;
        copy.classList.add("copied");
      } catch {
        feedback.textContent = feedback.dataset.failure;
        copy.classList.remove("copied");
      }
      reset = setTimeout(() => {
        feedback.textContent = "";
        copy.classList.remove("copied");
      }, 2400);
    };
  }

  html.classList.add("enhanced");
  setupNavigation();
  setupOptics();
  setupPreview();
  setupCommand();
})();
