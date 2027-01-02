// DarkHub GPU stress test renderer (classic script, runs in the sandboxed test window).
// fur / knot: WebGL2 shell-rendered fur over a torus or a torus knot plus an fbm background, drawn into an offscreen
// target at the preset's resolution, so the frame count (the benchmark score) does not depend on the window size.
// vram: WebGPU storage buffers filled with a per-pass pattern and verified on the GPU; mismatches are memory errors.
'use strict';

(() => {
  const cfg = JSON.parse(decodeURIComponent(location.hash.slice(1) || '%7B%7D'));
  const report = (msg) => { try { window.gpuStress.report(msg); } catch (_) { /* not in the test window */ } };
  const osd = document.getElementById('osd');
  const bar = document.getElementById('bar');
  const canvas = document.getElementById('c');
  const NAMES = { fur: 'Fur torus', knot: 'Torus knot', vram: 'VRAM test' };
  const fmtTime = (ms) => { const s = Math.floor(ms / 1000); return `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`; };
  const durationMs = (cfg.durationS || 0) * 1000;
  let finished = false;
  let finish = () => {};
  window.addEventListener('beforeunload', () => finish('stopped'));

  // ---------------------------------------------------------------- frame-time histogram (0.05 ms buckets, 1 s)
  const HIST_RES = 20;
  const HIST_MAX = 20000;
  const hist = new Uint32Array(HIST_MAX + 1);
  const sparse = () => { const out = []; for (let i = 0; i <= HIST_MAX; i++) if (hist[i]) out.push([i, hist[i]]); return out; };

  if (cfg.test === 'vram') runVram(); else runFur();

  // ================================================================ WebGL2 fur
  function runFur() {
    const gl = canvas.getContext('webgl2', { antialias: false, depth: false, alpha: false, powerPreference: 'high-performance', desynchronized: true });
    if (!gl) { report({ type: 'error', error: 'WebGL2 indisponível neste sistema.' }); report({ type: 'done', status: 'error' }); return; }
    const dbg = gl.getExtension('WEBGL_debug_renderer_info');
    const rendererName = dbg ? gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER);

    const compile = (type, src) => {
      const s = gl.createShader(type); gl.shaderSource(s, src); gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
      return s;
    };
    const program = (vs, fs) => {
      const p = gl.createProgram();
      gl.attachShader(p, compile(gl.VERTEX_SHADER, vs)); gl.attachShader(p, compile(gl.FRAGMENT_SHADER, fs)); gl.linkProgram(p);
      if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p));
      const u = {}; const n = gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS);
      for (let i = 0; i < n; i++) { const name = gl.getActiveUniform(p, i).name; u[name] = gl.getUniformLocation(p, name); }
      return { p, u };
    };
    const HASH = `
      float hash(vec2 p) { p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
      float vnoise(vec2 p) { vec2 i = floor(p), f = fract(p); f = f * f * (3.0 - 2.0 * f);
        return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y); }`;

    const bg = program(`#version 300 es
      out vec2 vP;
      void main() { vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); vP = p; gl_Position = vec4(p * 2.0 - 1.0, 0.999, 1.0); }`,
    `#version 300 es
      precision highp float;
      in vec2 vP; uniform float uTime; uniform float uAspect; out vec4 o;
      ${HASH}
      void main() {
        vec2 p = (vP - 0.5) * vec2(uAspect, 1.0) * 3.0; float t = uTime * 0.12; float n = 0.0, a = 0.5;
        for (int i = 0; i < 8; i++) { n += a * vnoise(p + vec2(t, -t * 0.7) * float(i + 1)); p = mat2(1.6, 1.2, -1.2, 1.6) * p; a *= 0.5; }
        float v = 1.0 - smoothstep(0.2, 1.1, length(vP - 0.5));
        o = vec4(mix(vec3(0.008, 0.014, 0.026), vec3(0.05, 0.11, 0.2), n) * (0.45 + 0.55 * v), 1.0);
      }`);

    const fur = program(`#version 300 es
      layout(location = 0) in vec3 aPos; layout(location = 1) in vec3 aNor; layout(location = 2) in vec2 aUv;
      uniform mat4 uMVP; uniform mat4 uModel; uniform float uShells; uniform float uFurLen; uniform float uTime;
      out vec3 vNor; out vec2 vUv; out float vH; out vec3 vWPos;
      void main() {
        float h = float(gl_InstanceID) / uShells;
        vec3 n = normalize(aNor);
        vec3 windWorld = vec3(sin(uTime * 1.7 + aPos.x * 3.0) * 0.35, -0.55, cos(uTime * 1.3 + aPos.z * 3.0) * 0.35);
        vec3 p = aPos + n * (uFurLen * h) + (transpose(mat3(uModel)) * windWorld) * (uFurLen * h * h);
        vNor = mat3(uModel) * n; vUv = aUv; vH = h; vWPos = (uModel * vec4(p, 1.0)).xyz;
        gl_Position = uMVP * vec4(p, 1.0);
      }`,
    `#version 300 es
      precision highp float;
      in vec3 vNor; in vec2 vUv; in float vH; in vec3 vWPos;
      uniform float uDensity; uniform vec3 uCamPos; uniform vec3 uColorA; uniform vec3 uColorB; out vec4 o;
      ${HASH}
      void main() {
        vec2 g = vUv * uDensity; vec2 cell = floor(g); vec2 f = fract(g) - 0.5;
        float len = 0.55 + 0.45 * hash(cell + 17.0);
        if (vH > 0.0) { float radius = 0.45 * (1.0 - vH / len); if (vH > len || length(f) > radius) discard; }
        vec3 N = normalize(vNor); vec3 V = normalize(uCamPos - vWPos); vec3 L = normalize(vec3(0.5, 0.8, 0.45));
        vec3 T = normalize(N + vec3(0.0, -0.35, 0.0));
        float tl = dot(T, L), tv = dot(T, V);
        float sl = sqrt(max(0.0, 1.0 - tl * tl)), sv = sqrt(max(0.0, 1.0 - tv * tv));
        float spec = pow(max(0.0, tl * tv + sl * sv), 48.0);
        float n = 0.0, a = 0.5; vec2 q = vUv * 3.0;
        for (int i = 0; i < 6; i++) { n += a * vnoise(q + float(i) * 7.1); q *= 2.03; a *= 0.5; }
        vec3 base = mix(uColorA, uColorB, clamp(n * 1.2 + hash(cell) * 0.25, 0.0, 1.0));
        float ao = mix(0.22, 1.0, vH);
        o = vec4(base * (0.22 + 0.78 * sl) * ao + vec3(0.85, 0.93, 1.0) * spec * 0.4 * vH, 1.0);
      }`);

    // ---------------------------------------------------------------- geometry
    const mesh = cfg.test === 'knot' ? torusKnot(2, 3, 768, 64, 0.62, 0.2) : torus(1.0, 0.44, 256, 96);
    const vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    const vbuf = (data, loc, size) => { const b = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, b); gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW); gl.enableVertexAttribArray(loc); gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 0, 0); };
    vbuf(mesh.pos, 0, 3); vbuf(mesh.nor, 1, 3); vbuf(mesh.uv, 2, 2);
    const ib = gl.createBuffer(); gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ib); gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, mesh.idx, gl.STATIC_DRAW);
    gl.bindVertexArray(null);
    const SHELLS = cfg.test === 'knot' ? 40 : 48;
    const FUR = cfg.test === 'knot'
      ? { len: 0.13, density: 7.0, a: [0.10, 0.22, 0.38], b: [0.58, 0.80, 0.98] }
      : { len: 0.2, density: 7.0, a: [0.30, 0.14, 0.06], b: [0.95, 0.72, 0.42] };

    // ---------------------------------------------------------------- render targets
    const target = (w, h) => {
      const fb = gl.createFramebuffer(); gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
      const color = gl.createRenderbuffer(); gl.bindRenderbuffer(gl.RENDERBUFFER, color); gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA8, w, h);
      gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, color);
      const depth = gl.createRenderbuffer(); gl.bindRenderbuffer(gl.RENDERBUFFER, depth); gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT24, w, h);
      gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, depth);
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      return { fb, w, h };
    };
    const main = target(cfg.width, cfg.height);
    const REF_W = 384; const REF_H = 216;
    const ref = cfg.artifacts ? target(REF_W, REF_H) : null;

    const resize = () => { const dpr = window.devicePixelRatio || 1; canvas.width = Math.max(1, Math.round(innerWidth * dpr)); canvas.height = Math.max(1, Math.round(innerHeight * dpr)); };
    window.addEventListener('resize', resize); resize();

    const proj = mat4Perspective(Math.PI / 4.2, cfg.width / cfg.height, 0.1, 50);
    const eye = [0, 0.55, cfg.test === 'knot' ? 3.6 : 3.1];
    const view = mat4LookAt(eye, [0, 0, 0], [0, 1, 0]);

    function drawScene(t, tgt) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, tgt.fb);
      gl.viewport(0, 0, tgt.w, tgt.h);
      gl.disable(gl.BLEND);
      gl.enable(gl.DEPTH_TEST); gl.depthFunc(gl.LEQUAL);
      gl.clear(gl.DEPTH_BUFFER_BIT);
      gl.useProgram(bg.p); gl.uniform1f(bg.u.uTime, t); gl.uniform1f(bg.u.uAspect, tgt.w / tgt.h);
      gl.bindVertexArray(null); gl.drawArrays(gl.TRIANGLES, 0, 3);
      const model = mat4Mul(mat4RotY(t * 0.55), mat4RotX(0.45 + Math.sin(t * 0.4) * 0.25));
      const mvp = mat4Mul(proj, mat4Mul(view, model));
      gl.useProgram(fur.p);
      gl.uniformMatrix4fv(fur.u.uMVP, false, mvp); gl.uniformMatrix4fv(fur.u.uModel, false, model);
      gl.uniform1f(fur.u.uShells, SHELLS); gl.uniform1f(fur.u.uFurLen, FUR.len); gl.uniform1f(fur.u.uTime, t);
      gl.uniform1f(fur.u.uDensity, FUR.density); gl.uniform3fv(fur.u.uCamPos, eye);
      gl.uniform3fv(fur.u.uColorA, FUR.a); gl.uniform3fv(fur.u.uColorB, FUR.b);
      gl.bindVertexArray(vao);
      gl.drawElementsInstanced(gl.TRIANGLES, mesh.idx.length, gl.UNSIGNED_INT, 0, SHELLS + 1);
      gl.bindVertexArray(null);
    }

    // ---------------------------------------------------------------- artifact scanner
    // A frozen frame is rendered again every 2 s and compared with the first one, byte for byte. A healthy GPU gives the
    // same bytes every time; any difference is a rendering error (unstable clocks, overheating, failing VRAM).
    let refPixels = null; let artifacts = 0; let artifactChecks = 0; let lastScan = 0;
    const scan = () => {
      drawScene(1.234, ref);
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, ref.fb);
      const px = new Uint8Array(REF_W * REF_H * 4);
      gl.readPixels(0, 0, REF_W, REF_H, gl.RGBA, gl.UNSIGNED_BYTE, px);
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, null);
      if (!refPixels) { refPixels = px; return; }
      let bad = 0;
      for (let i = 0; i < px.length; i += 4) if (px[i] !== refPixels[i] || px[i + 1] !== refPixels[i + 1] || px[i + 2] !== refPixels[i + 2]) bad++;
      artifactChecks++;
      if (bad) { artifacts += bad; report({ type: 'artifact', pixels: bad, elapsedMs: performance.now() - start }); }
    };

    // ---------------------------------------------------------------- loop
    let lost = false;
    canvas.addEventListener('webglcontextlost', (e) => { e.preventDefault(); lost = true; report({ type: 'error', error: 'O driver reiniciou a GPU (contexto WebGL perdido).' }); finish('error'); });

    const start = performance.now();
    let last = start; let frames = 0; let secFrames = 0; let secStart = start; let fps = 0;
    let minFt = Infinity; let maxFt = 0; let lastOsd = 0;
    if (ref) scan();

    finish = (status) => {
      if (finished) return; finished = true;
      const elapsedMs = performance.now() - start;
      report({ type: 'done', status, test: cfg.test, preset: cfg.preset, benchmark: cfg.benchmark, frames, elapsedMs,
        minFt: Number.isFinite(minFt) ? minFt : null, maxFt, hist: sparse(), artifacts, artifactChecks, renderer: rendererName });
    };

    const loop = (now) => {
      if (finished || lost) return;
      const ft = now - last; last = now;
      if (frames > 0) { hist[Math.min(HIST_MAX, Math.round(ft * HIST_RES))]++; if (ft < minFt) minFt = ft; if (ft > maxFt) maxFt = ft; }
      const t = (now - start) / 1000;
      drawScene(t, main);
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, main.fb); gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, null);
      gl.blitFramebuffer(0, 0, main.w, main.h, 0, 0, canvas.width, canvas.height, gl.COLOR_BUFFER_BIT, main.w === canvas.width && main.h === canvas.height ? gl.NEAREST : gl.LINEAR);
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, null);
      frames++; secFrames++;
      if (ref && now - lastScan >= 2000) { lastScan = now; scan(); }
      if (now - secStart >= 1000) {
        fps = (secFrames * 1000) / (now - secStart); secFrames = 0; secStart = now;
        report({ type: 'tick', elapsedMs: now - start, fps, frames, artifacts });
      }
      if (now - lastOsd >= 250) {
        lastOsd = now;
        const elapsed = now - start;
        osd.innerHTML = `<b>DarkHub GPU Stress</b>  ${NAMES[cfg.test]}${cfg.benchmark ? ' · benchmark' : ''}\n`
          + `${cfg.width}x${cfg.height} · ${rendererName}\n`
          + `FPS ${fps.toFixed(0).padStart(5)}   frames ${frames}\n`
          + `time ${fmtTime(elapsed)}${durationMs ? ' / ' + fmtTime(durationMs) : ''}`
          + (ref ? `   artifacts ${artifacts}` : '') + `\nEsc to stop`;
        bar.style.width = durationMs ? `${Math.min(100, (elapsed / durationMs) * 100)}%` : '0';
      }
      if (durationMs && now - start >= durationMs) { finish('completed'); return; }
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  }

  // ================================================================ WebGPU VRAM test
  async function runVram() {
    const MB = 1024 * 1024; const GB = 1024 * MB;
    const start = performance.now();
    let passes = 0; let errors = 0; let allocated = 0; let lastGBps = 0; let totalBytes = 0; let adapterName = '';
    finish = (status, error) => {
      if (finished) return; finished = true;
      const elapsedMs = performance.now() - start;
      report({ type: 'done', status, test: 'vram', elapsedMs, passes, errors, allocatedBytes: allocated, avgGBps: elapsedMs > 0 ? totalBytes / GB / (elapsedMs / 1000) : 0, renderer: adapterName, error });
    };
    const fail = (msg) => { report({ type: 'error', error: msg }); finish('error', msg); };
    const show = (line) => { osd.innerHTML = `<b>DarkHub GPU Stress</b>  VRAM test\n${line}\nEsc to stop`; };
    try {
      if (!navigator.gpu) return fail('WebGPU indisponível neste sistema.');
      const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
      if (!adapter) return fail('Nenhuma GPU com WebGPU encontrada.');
      adapterName = [adapter.info?.vendor, adapter.info?.description || adapter.info?.architecture].filter(Boolean).join(' ');
      const lim = adapter.limits;
      const device = await adapter.requestDevice({ requiredLimits: { maxBufferSize: lim.maxBufferSize, maxStorageBufferBindingSize: lim.maxStorageBufferBindingSize } });
      device.lost.then((info) => { if (!finished) fail(`GPU perdida pelo driver: ${info.message || info.reason}`); });

      const chunk = Math.floor(Math.min(lim.maxStorageBufferBindingSize, lim.maxBufferSize, 512 * MB) / 256) * 256;
      const want = cfg.vramGb * GB;
      const buffers = [];
      show(`allocating ${cfg.vramGb} GB...`);
      while (allocated < want) {
        const size = Math.floor(Math.min(chunk, want - allocated) / 256) * 256;
        if (size <= 0) break;
        device.pushErrorScope('out-of-memory');
        const buf = device.createBuffer({ size, usage: GPUBufferUsage.STORAGE });
        if (await device.popErrorScope()) { buf.destroy(); break; }
        buffers.push(buf); allocated += size;
      }
      if (!buffers.length) return fail('Não foi possível alocar memória na GPU.');
      report({ type: 'vram-allocated', allocatedBytes: allocated });

      const module = device.createShaderModule({ code: `
        struct Params { count: u32, base: u32, seed: u32, stride: u32 };
        @group(0) @binding(0) var<storage, read_write> data: array<u32>;
        @group(0) @binding(1) var<uniform> p: Params;
        @group(0) @binding(2) var<storage, read_write> errs: array<atomic<u32>, 1>;
        fn pat(i: u32) -> u32 {
          var x = (i + p.base) ^ (p.seed * 0x9E3779B9u);
          x ^= x >> 16u; x *= 0x7feb352du; x ^= x >> 15u; x *= 0x846ca68bu; x ^= x >> 16u;
          return x;
        }
        @compute @workgroup_size(256) fn fill(@builtin(global_invocation_id) g: vec3u) {
          var i = g.x; loop { if (i >= p.count) { break; } data[i] = pat(i); i += p.stride; }
        }
        @compute @workgroup_size(256) fn verify(@builtin(global_invocation_id) g: vec3u) {
          var bad = 0u; var i = g.x;
          loop { if (i >= p.count) { break; } if (data[i] != pat(i)) { bad += 1u; } i += p.stride; }
          if (bad > 0u) { atomicAdd(&errs[0], bad); }
        }` });
      const layout = device.createBindGroupLayout({ entries: [
        { binding: 0, visibility: GPUShaderStage.COMPUTE, buffer: { type: 'storage' } },
        { binding: 1, visibility: GPUShaderStage.COMPUTE, buffer: { type: 'uniform' } },
        { binding: 2, visibility: GPUShaderStage.COMPUTE, buffer: { type: 'storage' } }
      ] });
      const pl = device.createPipelineLayout({ bindGroupLayouts: [layout] });
      const fill = device.createComputePipeline({ layout: pl, compute: { module, entryPoint: 'fill' } });
      const verify = device.createComputePipeline({ layout: pl, compute: { module, entryPoint: 'verify' } });
      const errBuf = device.createBuffer({ size: 4, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST });
      const readBuf = device.createBuffer({ size: 4, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
      let base = 0;
      const jobs = buffers.map((buf) => {
        const count = buf.size / 4;
        const groups = Math.min(65535, Math.ceil(count / 256));
        const params = device.createBuffer({ size: 16, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
        const job = { count, groups, params, base: base >>> 0, bind: device.createBindGroup({ layout, entries: [
          { binding: 0, resource: { buffer: buf } }, { binding: 1, resource: { buffer: params } }, { binding: 2, resource: { buffer: errBuf } }] }) };
        base += count;
        return job;
      });

      let lastTick = start;
      while (!finished) {
        const t0 = performance.now();
        const seed = passes + 1;
        for (const j of jobs) device.queue.writeBuffer(j.params, 0, new Uint32Array([j.count, j.base, seed, j.groups * 256]));
        device.queue.writeBuffer(errBuf, 0, new Uint32Array([0]));
        const enc = device.createCommandEncoder();
        for (const pipe of [fill, verify]) {
          const passEnc = enc.beginComputePass(); passEnc.setPipeline(pipe);
          for (const j of jobs) { passEnc.setBindGroup(0, j.bind); passEnc.dispatchWorkgroups(j.groups); }
          passEnc.end();
        }
        enc.copyBufferToBuffer(errBuf, 0, readBuf, 0, 4);
        device.queue.submit([enc.finish()]);
        await readBuf.mapAsync(GPUMapMode.READ);
        const bad = new Uint32Array(readBuf.getMappedRange().slice(0))[0];
        readBuf.unmap();
        if (finished) break;
        passes++; errors += bad; totalBytes += allocated * 2;
        const dt = (performance.now() - t0) / 1000; lastGBps = dt > 0 ? (allocated * 2) / GB / dt : 0;
        if (bad) report({ type: 'vram-error', pass: passes, errors: bad, elapsedMs: performance.now() - start });
        const now = performance.now();
        if (now - lastTick >= 1000) {
          lastTick = now;
          report({ type: 'tick', elapsedMs: now - start, passes, errors, gbps: lastGBps });
          show(`${(allocated / GB).toFixed(2)} GB allocated · ${adapterName}\npass ${passes} · ${lastGBps.toFixed(1)} GB/s · errors ${errors}\ntime ${fmtTime(now - start)}${durationMs ? ' / ' + fmtTime(durationMs) : ''}`);
          bar.style.width = durationMs ? `${Math.min(100, ((now - start) / durationMs) * 100)}%` : '0';
        }
        if (durationMs && now - start >= durationMs) { finish('completed'); break; }
      }
      for (const b of buffers) b.destroy();
    } catch (e) {
      fail(String(e && e.message || e));
    }
  }

  // ================================================================ geometry and math
  function torus(R, r, seg, side) {
    const pos = []; const nor = []; const uv = []; const idx = [];
    for (let i = 0; i <= seg; i++) {
      const u = (i / seg) * Math.PI * 2;
      for (let j = 0; j <= side; j++) {
        const v = (j / side) * Math.PI * 2;
        const cx = Math.cos(u); const sx = Math.sin(u); const cv = Math.cos(v); const sv = Math.sin(v);
        pos.push((R + r * cv) * cx, r * sv, (R + r * cv) * sx);
        nor.push(cv * cx, sv, cv * sx);
        uv.push((i / seg) * 2 * Math.PI * R * 3.2, (j / side) * 2 * Math.PI * r * 3.2);
      }
    }
    grid(seg, side, idx);
    return { pos: new Float32Array(pos), nor: new Float32Array(nor), uv: new Float32Array(uv), idx: new Uint32Array(idx) };
  }

  function torusKnot(p, q, seg, side, scale, tube) {
    const curve = (t) => { const c = Math.cos(q * t); return [(2 + c) * Math.cos(p * t) * scale * 0.5, Math.sin(q * t) * scale * 0.5, (2 + c) * Math.sin(p * t) * scale * 0.5]; };
    const pos = []; const nor = []; const uv = []; const idx = [];
    for (let i = 0; i <= seg; i++) {
      const t = (i / seg) * Math.PI * 2;
      const p1 = curve(t); const p2 = curve(t + 0.01);
      const T = sub(p2, p1); let N = add(p2, p1); const B = norm(cross(T, N)); N = norm(cross(B, T));
      for (let j = 0; j <= side; j++) {
        const v = (j / side) * Math.PI * 2;
        const cx = -tube * Math.cos(v); const cy = tube * Math.sin(v);
        const vert = [p1[0] + cx * N[0] + cy * B[0], p1[1] + cx * N[1] + cy * B[1], p1[2] + cx * N[2] + cy * B[2]];
        pos.push(...vert); nor.push(...norm(sub(vert, p1)));
        uv.push((i / seg) * 64, (j / side) * 4.2);
      }
    }
    grid(seg, side, idx);
    return { pos: new Float32Array(pos), nor: new Float32Array(nor), uv: new Float32Array(uv), idx: new Uint32Array(idx) };
  }

  function grid(seg, side, idx) {
    for (let i = 0; i < seg; i++) {
      for (let j = 0; j < side; j++) {
        const a = i * (side + 1) + j; const b = (i + 1) * (side + 1) + j;
        idx.push(a, b, a + 1, b, b + 1, a + 1);
      }
    }
  }
  function sub(a, b) { return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]; }
  function add(a, b) { return [a[0] + b[0], a[1] + b[1], a[2] + b[2]]; }
  function cross(a, b) { return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]; }
  function norm(a) { const l = Math.hypot(a[0], a[1], a[2]) || 1; return [a[0] / l, a[1] / l, a[2] / l]; }

  // column-major 4x4 matrices
  function mat4Mul(a, b) {
    const o = new Float32Array(16);
    for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) {
      o[c * 4 + r] = a[r] * b[c * 4] + a[4 + r] * b[c * 4 + 1] + a[8 + r] * b[c * 4 + 2] + a[12 + r] * b[c * 4 + 3];
    }
    return o;
  }
  function mat4Perspective(fovy, aspect, near, far) {
    const f = 1 / Math.tan(fovy / 2); const nf = 1 / (near - far);
    return new Float32Array([f / aspect, 0, 0, 0, 0, f, 0, 0, 0, 0, (far + near) * nf, -1, 0, 0, 2 * far * near * nf, 0]);
  }
  function mat4LookAt(e, c, up) {
    const z = norm(sub(e, c)); const x = norm(cross(up, z)); const y = cross(z, x);
    return new Float32Array([x[0], y[0], z[0], 0, x[1], y[1], z[1], 0, x[2], y[2], z[2], 0,
      -(x[0] * e[0] + x[1] * e[1] + x[2] * e[2]), -(y[0] * e[0] + y[1] * e[1] + y[2] * e[2]), -(z[0] * e[0] + z[1] * e[1] + z[2] * e[2]), 1]);
  }
  function mat4RotY(a) { const c = Math.cos(a); const s = Math.sin(a); return new Float32Array([c, 0, -s, 0, 0, 1, 0, 0, s, 0, c, 0, 0, 0, 0, 1]); }
  function mat4RotX(a) { const c = Math.cos(a); const s = Math.sin(a); return new Float32Array([1, 0, 0, 0, 0, c, s, 0, 0, -s, c, 0, 0, 0, 0, 1]); }
})();
