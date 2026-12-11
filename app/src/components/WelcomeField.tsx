import { useEffect, useRef } from "react";

const VS = `#version 300 es
precision highp float;
const vec2 POS[3] = vec2[3](vec2(-1., -1.), vec2(3., -1.), vec2(-1., 3.));
out vec2 uv;
void main() {
  vec2 p = POS[gl_VertexID];
  uv = p * 0.5 + 0.5;
  gl_Position = vec4(p, 0., 1.);
}`;

const FS = `#version 300 es
precision highp float;
in vec2 uv;
uniform vec2 res;
uniform float time;
uniform float light;
out vec4 color;

void main() {
  vec2 aspect = vec2(res.x / max(res.y, 1.0), 1.0);
  vec2 p = (uv - vec2(0.72, 0.62)) * aspect;
  float r = length(p);
  float a = atan(p.y, p.x);

  // Subtle concentric orbital & acoustic resonance rings
  float wave = sin(r * 28.0 - time * 0.55 + sin(a * 3.0 + time * 0.2) * 0.35);
  float rings = smoothstep(0.955, 0.998, wave) * exp(-r * 1.45);

  // Fine radial harmonic ticks
  float grid = smoothstep(0.992, 1.0, cos(r * 64.0)) * exp(-r * 2.1) * 0.45;
  float glow = exp(-r * 2.4) * (0.045 + 0.015 * sin(time * 0.6));

  vec3 copper = light > 0.5 ? vec3(0.68, 0.38, 0.20) : vec3(0.84, 0.56, 0.34);
  vec3 lineCol = light > 0.5 ? vec3(0.18, 0.16, 0.14) : vec3(0.88, 0.85, 0.80);

  float alpha = rings * 0.11 + grid * 0.06 + glow;
  vec3 col = mix(lineCol, copper, clamp(rings * 1.4 + glow * 4.0, 0.0, 1.0));
  color = vec4(col, alpha);
}`;

/** Ultra-lightweight WebGL2 acoustic resonance field; halts completely when hidden or reduced-motion. */
export function WelcomeField() {
  const ref = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const cv = ref.current;
    if (!cv) return;
    const gl = cv.getContext("webgl2", { alpha: true, antialias: false, powerPreference: "low-power" });
    if (!gl) return;

    const compile = (type: number, src: string) => {
      const sh = gl.createShader(type)!;
      gl.shaderSource(sh, src);
      gl.compileShader(sh);
      return sh;
    };
    const prog = gl.createProgram()!;
    const vs = compile(gl.VERTEX_SHADER, VS);
    const fs = compile(gl.FRAGMENT_SHADER, FS);
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fs);
    gl.linkProgram(prog);
    gl.useProgram(prog);

    const uRes = gl.getUniformLocation(prog, "res");
    const uTime = gl.getUniformLocation(prog, "time");
    const uLight = gl.getUniformLocation(prog, "light");

    const mqReduce = matchMedia("(prefers-reduced-motion: reduce)");
    const mqLight = matchMedia("(prefers-color-scheme: light)");

    let raf = 0;
    const draw = (t: number) => {
      const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
      const w = Math.max(1, Math.round(cv.clientWidth * dpr));
      const h = Math.max(1, Math.round(cv.clientHeight * dpr));
      if (cv.width !== w || cv.height !== h) {
        cv.width = w;
        cv.height = h;
      }
      gl.viewport(0, 0, w, h);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
      gl.uniform2f(uRes, w, h);
      gl.uniform1f(uTime, mqReduce.matches ? 0 : t / 1000);
      gl.uniform1f(uLight, mqLight.matches ? 1 : 0);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    };

    const tick = (t: number) => {
      if (document.hidden || mqReduce.matches) {
        raf = 0;
        return;
      }
      draw(t);
      raf = requestAnimationFrame(tick);
    };

    const start = () => {
      if (document.hidden) return;
      if (mqReduce.matches) {
        draw(0);
      } else if (!raf) {
        raf = requestAnimationFrame(tick);
      }
    };

    const onVis = () => {
      if (document.hidden && raf) {
        cancelAnimationFrame(raf);
        raf = 0;
      } else {
        start();
      }
    };

    const ro = new ResizeObserver(() => start());
    ro.observe(cv);
    document.addEventListener("visibilitychange", onVis);
    mqReduce.addEventListener("change", onVis);
    mqLight.addEventListener("change", () => draw(performance.now()));
    start();

    return () => {
      if (raf) cancelAnimationFrame(raf);
      ro.disconnect();
      document.removeEventListener("visibilitychange", onVis);
      mqReduce.removeEventListener("change", onVis);
      gl.deleteProgram(prog);
      gl.deleteShader(vs);
      gl.deleteShader(fs);
    };
  }, []);

  return <canvas ref={ref} className="pointer-events-none absolute inset-0 size-full" aria-hidden />;
}
