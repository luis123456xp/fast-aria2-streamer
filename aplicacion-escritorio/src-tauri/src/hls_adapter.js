(() => {
  const settingsMessage = "fast-aria-hls-settings";
  const metricsMessage = "fast-aria-hls-metrics";
  const readyMessage = "fast-aria-hls-ready";
  const downloadMessage = "fast-aria-hls-download";
  const providerOrigin = "https://pervl10.xtremestream.xyz";
  const hostOrigin = "https://tube.perverzija.com";
  const megabyte = 1024 * 1024;
  const development = /* fixture */ null;
  const providers = new Set(development ? [development.provider] :
    [providerOrigin, "https://j2.xtremestream.xyz"]);
  const actualHost = development?.host ?? hostOrigin;
  const wrapperClass = Symbol();
  const linked = new Map();
  let maxParallel = 0;
  let maxBytes = 0;
  let topSettings;

  if (window === window.top) {
    if (location.origin !== actualHost) return;
    const frames = new WeakMap();
    let stream = null;
    Object.defineProperty(window, "__fastAriaHlsStatus", {
      value: (page) => {
        if (location.href !== page) return null;
        for (const frame of document.querySelectorAll("iframe")) {
          const sample = frames.get(frame);
          if (sample && sample.src === frame.src && performance.now() - sample.time < 2500) {
            return sample.stats;
          }
        }
        return null;
      },
    });
    function sendSettings(frame) {
      const origin = URL.parse(frame.src)?.origin;
      if (topSettings && providers.has(origin)) {
        frame.contentWindow?.postMessage(topSettings, origin);
      }
    }
    addEventListener("message", (event) => {
      if (!topSettings || !providers.has(event.origin)) return;
      for (const frame of document.querySelectorAll("iframe")) {
        if (frame.contentWindow !== event.source || URL.parse(frame.src)?.origin !== event.origin) continue;
        if (event.data === readyMessage) {
          frames.delete(frame);
          sendSettings(frame);
        } else if (event.data?.type === metricsMessage) {
          frames.set(frame, { src: frame.src, time: performance.now(), stats: event.data.stats });
        } else if (stream && event.data?.id === stream.id && !stream.frame) {
          stream.frame = frame;
          if (event.data.type === "fast-aria-hls-chunk" && event.data.data instanceof ArrayBuffer) {
            stream.data = new Uint8Array(event.data.data);
            stream.offset = 0;
          } else if (event.data.type === "fast-aria-hls-end") {
            stream.end = event.data.error || "ok";
          } else stream.frame = null;
        }
      }
    });
    Object.defineProperty(window, "__fastAriaHlsConfigure", {
      value: (page, provider, concurrency, bytes) => {
        if (location.href !== page) return;
        topSettings = { type: settingsMessage, provider, concurrency, bytes };
        for (const frame of document.querySelectorAll("iframe")) sendSettings(frame);
      },
    });
    Object.defineProperty(window, "__fastAriaHlsDownload", {
      value: (page, cancel, id) => {
        if (location.href !== page || !topSettings) return;
        if (!cancel) stream = { id, frame: null, data: null, offset: 0, end: null };
        for (const frame of document.querySelectorAll("iframe")) {
          const origin = URL.parse(frame.src)?.origin;
          if (providers.has(origin)) {
            frame.contentWindow?.postMessage({ type: downloadMessage, cancel, id }, origin);
          }
        }
      },
    });
    Object.defineProperty(window, "__fastAriaHlsTake", {
      value: (page, id) => {
        if (location.href !== page || !stream || stream.id !== id) return { error: "La pestaña ya no está disponible." };
        if (stream.end) return { end: stream.end };
        if (!stream.data) return null;
        const bytes = stream.data.subarray(stream.offset, stream.offset + 128 * 1024);
        let text = "";
        for (let i = 0; i < bytes.length; i += 8192) text += String.fromCharCode(...bytes.subarray(i, i + 8192));
        stream.offset += bytes.length;
        if (stream.offset === stream.data.length) {
          stream.data = null;
          const origin = URL.parse(stream.frame.src)?.origin;
          if (providers.has(origin)) stream.frame.contentWindow?.postMessage({ type: "fast-aria-hls-ack", id }, origin);
          stream.frame = null;
        }
        return { data: btoa(text) };
      },
    });
    return;
  }

  // The loopback fixture values are supplied only by the debug WebView builder.
  const parentOrigin = location.ancestorOrigins?.[0];
  if (window.parent !== window.top || !providers.has(location.origin) || parentOrigin !== actualHost
      || !/^\/player(?:\/|$)/.test(location.pathname)) return;
  const metrics = { instances: 0, eligible: 0, scheduled: 0, cached: 0, hits: 0, fallback: 0 };
  let download = null;
  let downloadJob = null;
  let downloadSource = null;
  if (/* trace */ false) {
    Object.defineProperty(window, "__fastAriaHlsMetrics", { get: () => ({ ...metrics }) });
  }

  function segmentUrl(value) {
    const url = URL.parse(value);
    if (!url || url.username || url.password) return false;
    if (url.origin === location.origin) return true;
    const expectedPrefix = location.hostname === "j2.xtremestream.xyz" ? "j2" : "pervl10";
    return url.protocol === "https:" && !url.port &&
      new RegExp(`^${expectedPrefix}\\.xspcdn\\d{2}\\.click$`).test(url.hostname);
  }

  function eligible(fragment) {
    return fragment?.type === "main" && Number.isInteger(fragment.sn) && !fragment.gap &&
      !fragment.encrypted && !fragment.decryptdata && !fragment.byteRange?.length && segmentUrl(fragment.url);
  }

  function connect(hls) {
    const config = hls.config;
    if (!config || typeof config.loader !== "function" || config.progressive || config.emeEnabled) return;
    const original = config.fLoader || config.loader;
    if (original[wrapperClass]) return;
    metrics.instances++;
    const cache = new Map();
    const pending = new Map();
    let cached = 0;
    let level;
    let details;

    const clear = () => {
      for (const loader of pending.values()) loader.destroy();
      pending.clear();
      cache.clear();
      cached = 0;
    };
    linked.set(clear, () => ({ connections: pending.size, cachedBytes: cached }));
    hls.once(window.Hls.Events.DESTROYING, () => {
      clear();
      if (downloadSource?.hls === hls) downloadSource = null;
      linked.delete(clear);
    });

    function prime(fragment, context, options) {
      const url = fragment.url;
      const loader = new original(config);
      const finish = (result, stats, _, response) => {
        if (!pending.delete(url)) return;
        const size = result?.data?.byteLength;
        // Some provider loaders return the decoded fragment without HTTP metadata.
        // Honor an explicit status when one is available and keep the URL and payload checks.
        const status = result?.code || response?.status || 0;
        if (result?.data instanceof ArrayBuffer && size > 0 && cached + size <= maxBytes &&
            (status === 0 || status === 200) && segmentUrl(result.url)) {
          // Preserve the original timings so a memory hit doesn't inflate ABR estimates.
          cache.set(url, { result, stats: { ...stats, loading: { ...stats.loading } }, response });
          cached += size;
          metrics.cached++;
        }
        loader.destroy();
      };
      pending.set(url, loader);
      metrics.scheduled++;
      try {
        loader.load({ ...context, frag: fragment, url }, { ...options }, {
          onSuccess: finish,
          onError: () => finish(),
          onTimeout: () => finish(),
          onAbort: () => finish(),
        });
      } catch {
        finish();
      }
    }

    class ParallelLoader extends original {
      #cancelled = false;
      #cachedAbort;

      abort() {
        this.#cancelled = true;
        if (this.#cachedAbort) this.#cachedAbort();
        else super.abort();
      }

      destroy() {
        this.#cancelled = true;
        super.destroy();
      }

      load(context, options, callbacks) {
        const current = context.frag;
        const nextDetails = hls.levels?.[current?.level]?.details;
        const media = hls.media;
        if (level !== current?.level || details !== nextDetails) {
          clear();
          if (downloadSource?.hls === hls) downloadSource = null;
          level = current?.level;
          details = nextDetails;
        }
        const supported = !media?.mediaKeys && eligible(current) && !context.part &&
            context.responseType === "arraybuffer" && !context.rangeEnd && !context.rangeStart &&
            details && details.live === false && !details.encryptedFragments?.length &&
            details.fragments?.[current.sn - details.startSN]?.url === context.url;
        if (supported) downloadSource = { hls, original, config, details, context, options };
        else if (downloadSource?.hls === hls) downloadSource = null;
        if (!maxParallel || !supported) {
          metrics.fallback++;
          clear();
          return super.load(context, options, callbacks);
        }
        metrics.eligible++;

        const index = current.sn - details.startSN;
        const ahead = details.fragments.slice(index + 1, index + 1 + maxParallel * 2).filter(eligible);
        const needed = new Set(ahead.map((fragment) => fragment.url));
        for (const [url, loader] of pending) {
          if (url === context.url || !needed.has(url)) {
            pending.delete(url);
            loader.destroy();
          }
        }
        for (const [url, entry] of cache) {
          if (url !== context.url && !needed.has(url)) {
            cached -= entry.result.data.byteLength;
            cache.delete(url);
          }
        }

        const hit = cache.get(context.url);
        if (hit) {
          metrics.hits++;
          cache.delete(context.url);
          cached -= hit.result.data.byteLength;
          this.#cachedAbort = () => {
            this.stats.aborted = true;
            callbacks.onAbort?.(this.stats, context, hit.response);
          };
          queueMicrotask(() => {
            if (this.#cancelled) return;
            Object.assign(this.stats, hit.stats, { retry: this.stats.retry });
            callbacks.onProgress?.(this.stats, context, hit.result.data, hit.response);
            if (!this.#cancelled) callbacks.onSuccess(hit.result, this.stats, context, hit.response);
          });
        } else {
          super.load(context, options, callbacks);
        }

        const slots = Math.max(0, maxParallel - 1 - pending.size);
        if (cached < maxBytes && slots) {
          for (const fragment of ahead.filter(({ url }) => !pending.has(url) && !cache.has(url)).slice(0, slots)) {
            prime(fragment, context, options);
          }
        }
      }
    }

    ParallelLoader[wrapperClass] = true;
    config.fLoader = ParallelLoader;
  }

  async function saveVideo(id) {
    if (downloadJob) return;
    const source = downloadSource;
    const details = source?.details;
    const fragments = details?.fragments;
    if (!source || source.hls.media?.mediaKeys || details.live !== false ||
        details.encryptedFragments?.length || !fragments?.length ||
        fragments.some((f) => !eligible(f) || f.initSegment || f.cc !== fragments[0].cc) ||
        source.hls.audioTracks?.length > 0) {
      download = { state: "error", completed: 0, total: 0,
        message: "Este video no se puede guardar en este formato." };
      parent.postMessage({ type: "fast-aria-hls-end", id, error: download.message }, actualHost);
      report();
      return;
    }
    const job = { cancelled: false, loader: null, id };
    downloadJob = job;
    download = { state: "active", completed: 0, total: fragments.length, message: "Descargando segmentos…" };
    report();
    try {
      for (const frag of fragments) {
        if (job.cancelled) throw new Error("Descarga cancelada.");
        const loadFragment = () => new Promise((resolve, reject) => {
          const loader = job.loader = new source.original(source.config);
          const finish = (error, result, response) => {
            if (job.loader !== loader) return;
            job.loader = null;
            loader.destroy();
            const status = result?.code || response?.status || 0;
            if (error || !(result?.data instanceof ArrayBuffer) || !result.data.byteLength ||
                !segmentUrl(result.url) || (status !== 0 && status !== 200)) reject(new Error("No se pudo descargar un segmento."));
            else resolve(result.data);
          };
          job.reject = () => finish(true);
          try {
            loader.load({ ...source.context, frag, url: frag.url }, { ...source.options }, {
              onSuccess: (result, _stats, _context, response) => finish(false, result, response),
              onError: () => finish(true), onTimeout: () => finish(true), onAbort: () => finish(true),
            });
          } catch { finish(true); }
        });
        let data;
        for (let attempt = 0; attempt < 4; attempt++) {
          if (job.cancelled) throw new Error("Descarga cancelada.");
          try { data = await loadFragment(); break; }
          catch (error) {
            if (job.cancelled || attempt === 3) throw error;
            await new Promise((resolve) => setTimeout(resolve, 500 * (attempt + 1)));
          }
        }
        const bytes = new Uint8Array(data);
        if (bytes.length < 188 || bytes[0] !== 0x47 || (bytes.length >= 376 && bytes[188] !== 0x47))
          throw new Error("El formato de los segmentos no es compatible con TS.");
        await new Promise((resolve, reject) => {
          job.ack = resolve;
          job.reject = () => reject(new Error("Descarga cancelada."));
          parent.postMessage({ type: "fast-aria-hls-chunk", id, data }, actualHost, [data]);
        });
        download.completed++;
        report();
      }
      if (job.cancelled) throw new Error("Descarga cancelada.");
      parent.postMessage({ type: "fast-aria-hls-end", id }, actualHost);
      download.state = "complete";
      download.message = "Segmentos recibidos; finalizando archivo.";
    } catch (error) {
      download.state = job.cancelled ? "cancelled" : "error";
      download.message = job.cancelled ? "Descarga cancelada." : String(error.message || "No se pudo descargar el video.");
      parent.postMessage({ type: "fast-aria-hls-end", id, error: download.message }, actualHost);
    } finally {
      downloadJob = null;
      report();
    }
  }

  addEventListener("message", (event) => {
    const value = event.data;
    if (event.source === parent && event.origin === actualHost && value?.type === "fast-aria-hls-ack" &&
        downloadJob?.id === value.id) { downloadJob.ack?.(); downloadJob.ack = null; return; }
    if (event.source === parent && event.origin === actualHost && value?.type === downloadMessage) {
      if (value.cancel && downloadJob) {
        downloadJob.cancelled = true;
        downloadJob.reject?.();
      } else if (!value.cancel) void saveVideo(value.id);
      return;
    }
    if (event.source !== parent || event.origin !== actualHost || value?.type !== settingsMessage) return;
    const concurrency = Math.min(6, Math.max(0, Number(value.concurrency) || 0));
    const bytes = Math.min(32 * megabyte, Math.max(0, Number(value.bytes) || 0));
    const parallel = concurrency >= 2 && bytes > 0 ? concurrency : 0;
    if (parallel === maxParallel && bytes === maxBytes) return;
    for (const clear of linked.keys()) clear();
    maxParallel = parallel;
    maxBytes = bytes;
    report();
  });
  addEventListener("pagehide", () => {
    if (downloadJob) { downloadJob.cancelled = true; downloadJob.reject?.(); }
    for (const clear of linked.keys()) clear();
  });

  // hls.js is bundled by the provider and uses its own xhr configuration.
  // Keep a per-instance fragment loader and leave its playlist/key loaders intact.
  if (typeof window.Hls === "undefined") {
    Object.defineProperty(window, "Hls", {
      configurable: true,
      set(constructor) {
        const wrapped = typeof constructor === "function" ? new Proxy(constructor, {
          construct(original, args, target) {
            const hls = Reflect.construct(original, args, target);
            try { connect(hls); } catch {}
            return hls;
          },
        }) : constructor;
        Object.defineProperty(window, "Hls", { value: wrapped, writable: true, configurable: true });
      },
    });
  }
  function report() {
    const stats = { enabled: maxParallel > 0, compatible: Boolean(downloadSource),
      attempted: metrics.eligible + metrics.fallback > 0, hits: metrics.hits,
      cachedBytes: 0, connections: 0, bufferSeconds: 0, download };
    for (const read of linked.values()) {
      const active = read();
      stats.cachedBytes += active.cachedBytes;
      stats.connections += active.connections;
    }
    const video = document.querySelector("video");
    if (video) {
      for (let i = 0; i < video.buffered.length; i++) {
        if (video.buffered.start(i) <= video.currentTime && video.currentTime <= video.buffered.end(i)) {
          stats.bufferSeconds = video.buffered.end(i) - video.currentTime;
          break;
        }
      }
    }
    parent.postMessage({ type: metricsMessage, stats }, actualHost);
  }
  const reporter = setInterval(report, 500);
  addEventListener("pagehide", () => clearInterval(reporter));
  parent.postMessage(readyMessage, actualHost);
})();
