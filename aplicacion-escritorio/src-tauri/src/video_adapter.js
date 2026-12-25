(() => {
  const managed = new Map();
  const encrypted = new WeakSet();
  let offer;
  let progressive;
  let attempted = false;
  const urlOf = (value) => {
    try { const parsed = new URL(value, location.href); parsed.hash = ""; return parsed.href; }
    catch { return ""; }
  };

  function removeOffer() {
    offer?.remove();
    offer = undefined;
  }

  function offerProgressive(documentUrl) {
    if (window !== window.top || urlOf(location.href) !== urlOf(documentUrl) || offer) return;
    const container = document.querySelector("#player.video-js");
    const video = container?.querySelector("video");
    const metadata = document.getElementById("video_data");
    const id = new URL(location.href).searchParams.get("v");
    const player = window.videojs?.getPlayer?.("player");
    if (!video || !metadata || !id || !player || video.mediaKeys || encrypted.has(video)) return;
    let data;
    try { data = JSON.parse(metadata.textContent); } catch { return; }
    if (data.id !== id || data.live_now || data.params?.listen) return;
    const dash = player.currentSource();
    if (dash?.type !== "application/dash+xml") return;
    const sources = [...player.currentSources(), ...video.querySelectorAll("source")];
    const fallback = sources.find(({src, type}) => {
      if (!src || !/^video\/mp4(?:;|$)/i.test(type) || !video.canPlayType(type)) return false;
      const address = URL.parse(src, location.href);
      if (!address) return false;
      return /^https?:$/.test(address.protocol) && !address.username && !address.password &&
        address.pathname === "/latest_version" && address.searchParams.get("id") === id &&
        /^\d+$/.test(address.searchParams.get("itag") ?? "");
    });

    const button = document.createElement(fallback ? "button" : "span");
    button.dataset.fastAriaProgressive = "";
    button.textContent = fallback ? "Acelerar MP4" : "El reproductor no ofrece MP4 compatible";
    button.title = fallback ? "Cambia de DASH al MP4 disponible. La resolución puede bajar." : "";
    button.style.cssText = "position:fixed;top:12px;right:12px;z-index:2147483647;padding:8px 12px;" +
      "border:1px solid #536172;border-radius:6px;background:#172231;color:white;font:14px system-ui";
    if (fallback) {
      button.type = "button";
      button.addEventListener("click", (event) => {
        if (!event.isTrusted || attempted || video.mediaKeys || encrypted.has(video) ||
            urlOf(player.currentSource()?.src) !== urlOf(dash.src)) return;
        attempted = true;
        button.disabled = true;
        button.textContent = "Preparando MP4…";
        const original = urlOf(fallback.src);
        const playing = !player.paused();
        const position = player.currentTime();
        const speed = player.playbackRate();
        const preload = video.preload;
        const resume = () => {
          if (Number.isFinite(position) && position > 0) player.currentTime(position);
          player.playbackRate(speed);
        };
        const failed = () => fallbackProgressive(original, playing);
        const timer = setTimeout(failed, 20000);
        progressive = { original, dash, player, video, failed, timer, resume, preload };
        player.one("loadedmetadata", resume);
        player.on("error", failed);
        video.preload = "auto";
        player.src({src: original, type: fallback.type});
        player.load();
        if (playing) void player.play()?.catch(() => {});
      });
    }
    offer = button;
    document.body.append(button);
  }

  function fallbackProgressive(original, wasPlaying) {
    if (!progressive || progressive.original !== original) return;
    const { player, video, dash, failed, timer, resume, preload } = progressive;
    progressive = undefined;
    clearTimeout(timer);
    player.off("error", failed);
    player.off("loadedmetadata", resume);
    if (offer) offer.textContent = "Se mantuvo la reproducción DASH";
    if (!video.isConnected || urlOf(player.currentSource()?.src) !== original) return;
    video.preload = preload;
    const position = player.currentTime();
    const speed = player.playbackRate();
    const playing = wasPlaying ?? !player.paused();
    player.one("loadedmetadata", () => {
      if (Number.isFinite(position) && position > 0) player.currentTime(position);
      player.playbackRate(speed);
    });
    player.src(dash);
    if (playing) void player.play()?.catch(() => {});
  }

  function restore(local) {
    for (const [url, entry] of managed) {
      if (local && local !== url) continue;
      managed.delete(url);
      entry.cacheBar?.remove();
      if (entry.cacheContainer && entry.cachePosition !== undefined &&
          entry.cacheContainer.style.position === 'relative') {
        entry.cacheContainer.style.position = entry.cachePosition;
      }
      clearTimeout(entry.timer);
      const { video, src, failed, loaded } = entry;
      video.removeEventListener("error", failed);
      video.removeEventListener("loadedmetadata", loaded);
      if (video.src !== url) continue;
      if (progressive?.video === video) {
        fallbackProgressive(progressive.original);
        continue;
      }
      const position = video.currentTime || entry.position;
      const paused = entry.ready ? video.paused : entry.paused;
      if (src === null) video.removeAttribute("src");
      else video.setAttribute("src", src);
      video.addEventListener("loadedmetadata", () => {
        try { video.currentTime = position; } catch {}
        if (!paused) void video.play().catch(() => {});
      }, { once: true });
      video.load();
    }
  }

  document.addEventListener("encrypted", ({target}) => {
    encrypted.add(target);
    for (const [url, entry] of managed) {
      if (entry.video === target) restore(url);
    }
  }, true);

  function matches(urls, origin) {
    if (window !== window.top || location.origin !== origin) return null;
    for (const [url, entry] of managed) {
      if (!entry.video.isConnected || entry.video.src !== url) restore(url);
    }
    if (managed.size) return null;
    return [...document.querySelectorAll("video")].find((element) =>
      !element.mediaKeys && !encrypted.has(element) &&
      urls.includes(urlOf(element.currentSrc || element.getAttribute("src"))));
  }

  function candidate(urls, origin) {
    const video = matches(urls, origin);
    return video ? urlOf(video.currentSrc || video.getAttribute("src")) : null;
  }

  function apply(original, local, origin) {
    const video = matches([original], origin);
    if (!video) return false;

    const entry = {
      video, src: video.getAttribute("src"), position: video.currentTime,
      paused: video.paused && !video.autoplay, ready: false,
      failed: () => restore(local),
      loaded: () => {
        if (video.currentSrc !== local) return;
        entry.ready = true;
        clearTimeout(entry.timer);
        if (progressive?.original === original) {
          clearTimeout(progressive.timer);
          removeOffer();
        }
        try { if (entry.position > 0) video.currentTime = entry.position; } catch {}
        if (!entry.paused) void video.play().catch(() => {});
      },
      timer: setTimeout(() => restore(local), 12000),
    };
    managed.set(local, entry);
    video.addEventListener("loadedmetadata", entry.loaded);
    video.addEventListener("error", entry.failed);
    video.src = local;
    video.load();
    return true;
  }

  function status(local, progress) {
    const entry = managed.get(local);
    if (!entry || !entry.video.isConnected || entry.video.src !== local) {
      restore(local);
      return "gone";
    }
    if (entry.ready && Number.isFinite(progress)) {
      if (!entry.cacheBar) {
        const container = entry.video.closest('.kt-player, .video-js, .jwplayer') || entry.video.parentElement;
        if (container) {
          entry.cacheContainer = container;
          if (getComputedStyle(container).position === 'static') {
            entry.cachePosition = container.style.position;
            container.style.position = 'relative';
          }
          entry.cacheBar = document.createElement('div');
          entry.cacheBar.setAttribute('role', 'progressbar');
          entry.cacheBar.setAttribute('aria-label', 'Video guardado en caché');
          entry.cacheBar.setAttribute('aria-valuemin', '0');
          entry.cacheBar.setAttribute('aria-valuemax', '100');
          entry.cacheBar.title = 'Porcentaje del archivo en caché; no indica posiciones exactas del video';
          entry.cacheBar.style.cssText = 'position:absolute;top:0;left:0;height:3px;background:#38d77a;z-index:2147483646;pointer-events:none';
          container.append(entry.cacheBar);
        }
      }
      if (entry.cacheBar) {
        const percent = Math.min(100, Math.max(0, progress * 100));
        entry.cacheBar.style.width = `${percent}%`;
        entry.cacheBar.setAttribute('aria-valuenow', String(Math.floor(percent)));
      }
    }
    return entry.ready ? "active" : "pending";
  }

  Object.defineProperty(window, "__fastAriaVideo", {
    value: Object.freeze({ apply, status, restore, candidate, offerProgressive, fallbackProgressive, removeOffer }),
  });
})();

