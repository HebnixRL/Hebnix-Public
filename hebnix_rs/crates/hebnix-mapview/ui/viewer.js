'use strict';
// Dependency-free WebGL2 map renderer. Geometry stays in Unreal units and axes (X forward,
// Y right, Z up, left-handed); the camera mirrors Y so the view matches the game.
// The camera stands still at centre field: drag to look around, scroll to zoom.

// Lighting follows the game: surfaces lit by baked lightmaps (per vertex or atlas textures)
// show that light; the rest get a sky/sun estimate. Shading happens in linear light.
const VS = `#version 300 es
layout(location=0) in vec3 a_pos;
layout(location=1) in vec4 a_nrm;
layout(location=8) in vec2 a_uv;
layout(location=9) in vec2 a_uv2;
layout(location=10) in vec4 a_l0; // per-vertex lightmap coefficients, bytes B G R A
layout(location=11) in vec4 a_l1;
layout(location=2) in vec3 i_r0;
layout(location=3) in vec3 i_r1;
layout(location=4) in vec3 i_r2;
layout(location=5) in vec3 i_t;
layout(location=6) in vec4 i_col;
layout(location=7) in float i_id;
layout(location=12) in vec4 i_lmuv; // atlas scale, bias
layout(location=13) in vec4 i_s0;   // coefficient 0 scale, lightmap kind
layout(location=14) in vec3 i_s1;
uniform mat4 u_vp;
uniform float u_far; // sky domes sit at the far plane, however large they are
out vec3 v_world;
out vec3 v_nrm;
out vec2 v_uv;
out vec2 v_lmuv;
out vec3 v_l0;
out vec3 v_l1;
out vec4 v_col;
flat out float v_id;
flat out float v_kind;
flat out vec3 v_s0;
flat out vec3 v_s1;
void main() {
  mat3 m = mat3(i_r0, i_r1, i_r2);
  vec3 w = m * a_pos + i_t;
  // inverse transpose by cofactors, so non-uniform and mirrored scales light correctly
  mat3 cof = mat3(cross(i_r1, i_r2), cross(i_r2, i_r0), cross(i_r0, i_r1));
  v_nrm = cof * (a_nrm.xyz * 2.0 - 1.0) * sign(dot(i_r0, cross(i_r1, i_r2)));
  v_world = w;
  v_uv = a_uv;
  v_lmuv = a_uv2 * i_lmuv.xy + i_lmuv.zw;
  v_l0 = a_l0.zyx;
  v_l1 = a_l1.zyx;
  v_col = i_col;
  v_id = i_id;
  v_kind = i_s0.w;
  v_s0 = i_s0.xyz;
  v_s1 = i_s1;
  gl_Position = u_vp * vec4(w, 1.0);
  if (u_far > 0.5) gl_Position.z = gl_Position.w * 0.99995;
}`;

// Shared by the scene and background: the sky gradient and Unreal 3's exponential height fog.
const ENV_GLSL = `
uniform vec3 u_eye, u_sun_dir, u_top, u_horizon, u_bottom;
uniform vec4 u_fog;  // density, height falloff (both per unit), fog height, start distance
uniform vec4 u_fog2; // max opacity, enabled, cos of the terminator angle
uniform vec3 u_fog_col, u_fog_in; // away from and toward the sun, linear
vec3 lin(vec3 c) { return pow(max(c, 0.0), vec3(2.2)); }
vec3 skyGradient(vec3 dir) {
  return dir.z > 0.0 ? mix(u_horizon, u_top, pow(dir.z, 0.6)) : mix(u_horizon, u_bottom, pow(-dir.z, 0.5));
}
vec3 heightFog(vec3 c, vec3 world) {
  if (u_fog2.y < 0.5) return c;
  // the engine works in powers of two throughout
  vec3 d = world - u_eye;
  float len = max(length(d), 1e-3);
  float k = clamp(u_fog.y * d.z, -125.0, 125.0);
  float along = abs(k) > 1e-3 ? (1.0 - exp2(-k)) / k : 0.693147;
  float density = u_fog.x * exp2(clamp(-u_fog.y * (u_eye.z - u_fog.z), -125.0, 125.0));
  float integral = density * along * max(len - u_fog.w, 0.0);
  float keep = max(exp2(-integral), 1.0 - u_fog2.x);
  float toward = clamp((dot(d / len, u_sun_dir) - u_fog2.z) / max(1.0 - u_fog2.z, 1e-3), 0.0, 1.0);
  return mix(mix(u_fog_col, u_fog_in, toward * toward), c, keep);
}`;

const FS = `#version 300 es
precision highp float;
in vec3 v_world;
in vec3 v_nrm;
in vec2 v_uv;
in vec2 v_lmuv;
in vec3 v_l0;
in vec3 v_l1;
in vec4 v_col; // fallback colour, swapped in when negative
flat in float v_id;
flat in float v_kind;
flat in vec3 v_s0;
flat in vec3 v_s1;
uniform sampler2D u_tex, u_lm0, u_lm1;
uniform vec3 u_sun_col, u_sky_col, u_ground_col, u_tint;
uniform vec4 u_mat;  // has texture, masked, unlit, has tint
uniform vec4 u_mat2; // texture is a mask, soft edges, surface kind (1 water, 2 sky), lit water
uniform vec4 u_look; // exposure, lightmap gain, sun on lightmaps, unlit gain
uniform vec4 u_light; // fake-light colour of an unlit material, present
uniform float u_alpha, u_sel, u_highlight, u_time;
uniform int u_pick;
${ENV_GLSL}
out vec4 o;
// small travelling ripples for water surfaces
vec2 ripple(vec2 p, float t) {
  vec2 g = vec2(0.0);
  g += vec2(0.8, 0.6) * cos(dot(p, vec2(0.8, 0.6)) * 0.004 + t * 1.1) * 0.06;
  g += vec2(-0.5, 0.85) * cos(dot(p, vec2(-0.5, 0.85)) * 0.0071 + t * 1.7) * 0.04;
  g += vec2(0.95, -0.3) * cos(dot(p, vec2(0.95, -0.3)) * 0.013 + t * 2.3) * 0.025;
  return g;
}
void main() {
  vec4 texel = u_mat.x > 0.5 ? texture(u_tex, v_uv) : vec4(1.0);
  if (u_mat.y > 0.5 && u_mat2.x < 0.5 && texel.a < 0.35) discard;
  if (u_pick == 1) {
    float id = v_id + 1.0;
    o = vec4(mod(id, 256.0), mod(floor(id / 256.0), 256.0), floor(id / 65536.0), 255.0) / 255.0;
    return;
  }
  vec3 view = normalize(u_eye - v_world);
  vec3 n = v_nrm;
  if (dot(n, n) < 1e-4) n = cross(dFdx(v_world), dFdy(v_world));
  n = normalize(n);
  if (dot(n, view) < 0.0) n = -n;
  float alpha = u_alpha;
  vec3 c;
  if (u_mat2.z > 2.5) {
    // fog sheets and cylinders: haze in the fog's colour that thins out close to the eye
    float shape = u_mat2.x > 0.5 ? max(max(texel.r, texel.g), texel.b) * texel.a : 1.0;
    c = u_fog2.y > 0.5 && u_fog2.x > 0.0 ? u_fog_col : lin(u_horizon);
    alpha *= shape * smoothstep(1500.0, 9000.0, length(u_eye - v_world));
  } else if (u_mat2.x > 0.5) {
    // a mask or gradient shapes a glow, beam or fog sheet; its colour comes from the material
    float shape = max(max(texel.r, texel.g), texel.b) * texel.a;
    c = lin(u_mat.w > 0.5 ? u_tint : v_col.rgb) * u_look.w;
    alpha *= shape;
  } else if (u_mat2.z > 1.5 && u_mat2.z < 2.5 && u_mat.x < 0.5) {
    // a sky dome without its own texture shows the map's sky
    c = lin(skyGradient(-view));
  } else {
    vec3 base = u_mat.x > 0.5 ? texel.rgb : (u_mat.w > 0.5 ? u_tint : v_col.rgb);
    if (u_mat.x > 0.5 && u_mat.w > 0.5) base *= mix(vec3(1.0), u_tint, 0.5);
    base = lin(base);
    // a lit surface whose texture lives in a package the map does not carry: its tint alone
    // would read as bright paint, so give it the reflectance of an average textured surface
    if (u_mat.x < 0.5 && u_mat.z < 0.5 && u_mat2.z < 0.5) base *= 0.35;
    float sun = max(dot(n, u_sun_dir), 0.0);
    if (u_mat.z > 0.5 || (u_mat2.z > 1.5 && u_mat2.z < 2.5)) {
      // unlit: emissive colour, scaled by the fake-light colour the game's materials use
      c = base * (u_light.w > 0.5 ? mix(vec3(1.0), u_light.rgb, 0.5) : vec3(1.0)) * u_look.w;
    } else if (v_kind > 0.5) {
      // coefficient 0: normalised average colour; 1: maximum along three basis directions,
      // which a flat tangent-space normal weights equally
      vec3 c0 = v_kind < 1.5 ? v_l0 : texture(u_lm0, v_lmuv).rgb;
      vec3 c1 = v_kind < 1.5 ? v_l1 : texture(u_lm1, v_lmuv).rgb;
      vec3 light = (c0 * v_s0) * dot(c1 * v_s1, vec3(0.57735));
      light = light * u_look.y + u_sun_col * sun * u_look.z;
      c = base * light;
    } else {
      vec3 ambient = mix(u_ground_col, u_sky_col, n.z * 0.5 + 0.5);
      c = base * (ambient + u_sun_col * sun);
    }
    if (u_mat2.z > 0.5 && u_mat2.z < 1.5) {
      // water: its body colour, the sky reflected off moving ripples, and the sun's glint
      vec3 wn = normalize(n + vec3(ripple(v_world.xy, u_time), 0.0) * (abs(n.z) > 0.5 ? 1.0 : 0.3));
      float facing = max(dot(wn, view), 0.0);
      float fresnel = 0.03 + 0.97 * pow(1.0 - facing, 5.0);
      vec3 r = reflect(-view, wn);
      r.z = abs(r.z);
      vec3 sky = lin(skyGradient(r));
      float glint = pow(max(dot(r, u_sun_dir), 0.0), 300.0) * 6.0;
      c = mix(c, sky, fresnel) + u_sun_col * glint;
      alpha = u_alpha < 1.0 ? mix(u_mat2.w > 0.5 ? 0.82 : 0.45, 1.0, fresnel) : 1.0;
    }
  }
  if (u_mat2.y > 0.5) {
    // light shafts and glows without a texture: fade toward their silhouette
    float facing = abs(dot(n, view));
    alpha *= facing * facing;
  }
  if (v_col.a < 0.0 && u_highlight > 0.5) c = mix(c, vec3(0.0, 0.32, 1.0), 0.35);
  if (abs(v_id - u_sel) < 0.5) c = mix(c, vec3(0.0, 0.32, 1.0), 0.55);
  c = heightFog(c, v_world);
  // linear light out; exposure, grading and bloom happen in the post pass
  o = vec4(c * u_look.x, u_alpha < 1.0 ? alpha * (u_mat.x > 0.5 && u_mat2.x < 0.5 ? texel.a : 1.0) : 1.0);
}`;

const SKY_VS = `#version 300 es
out vec2 v_ndc;
void main() {
  vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2) * 2.0 - 1.0;
  v_ndc = p;
  gl_Position = vec4(p, 0.9999, 1.0);
}`;

const SKY_FS = `#version 300 es
precision highp float;
in vec2 v_ndc;
uniform mat4 u_inv;
uniform float u_exposure;
${ENV_GLSL}
out vec4 o;
void main() {
  vec4 far = u_inv * vec4(v_ndc, 1.0, 1.0);
  vec3 dir = normalize(far.xyz / far.w - u_eye);
  vec3 c = heightFog(lin(skyGradient(dir)), u_eye + dir * 60000.0);
  o = vec4(c * u_exposure, 1.0);
}`;

// Post pass, after Unreal 3's uber post process: bloom above a threshold, then a soft
// shoulder, desaturation, shadows, highlights and midtones, and display gamma.
const POST_VS = `#version 300 es
out vec2 v_uv;
void main() {
  vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
  v_uv = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`;

const BRIGHT_FS = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_src;
uniform vec2 u_texel;
uniform float u_threshold;
out vec4 o;
void main() {
  vec3 c = vec3(0.0);
  for (int y = -1; y <= 1; y += 2) for (int x = -1; x <= 1; x += 2)
    c += texture(u_src, v_uv + vec2(x, y) * u_texel).rgb;
  c *= 0.25;
  o = vec4(max(c - u_threshold, 0.0), 1.0);
}`;

const BLUR_FS = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_src;
uniform vec2 u_step;
out vec4 o;
void main() {
  const float w[5] = float[](0.227, 0.194, 0.122, 0.054, 0.016);
  vec3 c = texture(u_src, v_uv).rgb * w[0];
  for (int i = 1; i < 5; i++) {
    c += texture(u_src, v_uv + u_step * float(i)).rgb * w[i];
    c += texture(u_src, v_uv - u_step * float(i)).rgb * w[i];
  }
  o = vec4(c, 1.0);
}`;

const FINAL_FS = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_scene, u_bloom;
uniform vec4 u_bloom_tint; // tint, scale
uniform vec4 u_shadows;    // shadows, desaturation
uniform vec3 u_highlights, u_midtones;
uniform float u_grade;
out vec4 o;
void main() {
  vec3 c = texture(u_scene, v_uv).rgb + texture(u_bloom, v_uv).rgb * u_bloom_tint.rgb * u_bloom_tint.w;
  c = mix(c, 1.0 - 0.25 * exp(-4.0 * (c - 0.75)), step(vec3(0.75), c));
  c = pow(clamp(c, 0.0, 1.0), vec3(1.0 / 2.2));
  if (u_grade > 0.5) {
    // on the display image: desaturate, take away the shadows, scale by the inverse
    // highlights, then bend the midtones
    c = mix(c, vec3(dot(c, vec3(0.3, 0.59, 0.11))), u_shadows.w);
    c = clamp((c - u_shadows.rgb) / u_highlights, 0.0, 1.0);
    c = pow(c, u_midtones);
  }
  o = vec4(c, 1.0);
}`;

// Particles: camera-facing sprites, one instance each.
const P_VS = `#version 300 es
layout(location=0) in vec2 a_corner;
layout(location=1) in vec4 i_pos;  // centre, size
layout(location=2) in vec4 i_col;  // linear colour, alpha
layout(location=3) in vec2 i_rot;  // angle, sub-image
uniform mat4 u_vp;
uniform vec3 u_right, u_up;
uniform vec2 u_frames;
out vec2 v_uv;
out vec4 v_col;
out vec3 v_world;
void main() {
  float c = cos(i_rot.x), s = sin(i_rot.x);
  vec2 q = vec2(c * a_corner.x - s * a_corner.y, s * a_corner.x + c * a_corner.y) * i_pos.w;
  vec3 w = i_pos.xyz + u_right * q.x + u_up * q.y;
  vec2 cell = vec2(mod(i_rot.y, u_frames.x), floor(i_rot.y / u_frames.x));
  v_uv = (cell + vec2(a_corner.x, -a_corner.y) + 0.5) / u_frames;
  v_col = i_col;
  v_world = w;
  gl_Position = u_vp * vec4(w, 1.0);
}`;

const P_FS = `#version 300 es
precision highp float;
in vec2 v_uv;
in vec4 v_col;
in vec3 v_world;
uniform sampler2D u_tex;
uniform vec4 u_mode; // has texture, cut-out, exposure, texture is a mask
${ENV_GLSL}
out vec4 o;
void main() {
  vec4 t = u_mode.x > 0.5 ? texture(u_tex, v_uv) : vec4(1.0, 1.0, 1.0, 1.0 - smoothstep(0.15, 0.5, length(fract(v_uv) - 0.5)));
  if (u_mode.w > 0.5) t = vec4(1.0, 1.0, 1.0, max(max(t.r, t.g), t.b) * t.a);
  if (u_mode.y > 0.5 && t.a < 0.35) discard;
  vec3 c = heightFog(lin(t.rgb) * v_col.rgb, v_world) * u_mode.z;
  o = vec4(c, u_mode.y > 0.5 ? 1.0 : clamp(t.a * v_col.a, 0.0, 1.0));
}`;

// per particle: position (3), velocity (3), age, life, size, angle, spin, sub-image
const PF = 12;
const PARTICLE_CAP = 6000;

/** Ambient emitters as a simple simulation: spawn, move, fade, die. */
class ParticleLayer {
  constructor(viewer) {
    const gl = viewer.gl;
    this.viewer = viewer;
    this.gl = gl;
    this.prog = compile(gl, P_VS, P_FS);
    this.emitters = [];
    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);
    const corners = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, corners);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-0.5, -0.5, 0.5, -0.5, -0.5, 0.5, 0.5, 0.5]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 8, 0);
    this.inst = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.inst);
    for (const [loc, size, off] of [[1, 4, 0], [2, 4, 16], [3, 2, 32]]) {
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 40, off);
      gl.vertexAttribDivisor(loc, 1);
    }
    gl.bindVertexArray(null);
    this.data = new Float32Array(1024 * 10);
  }

  active() { return this.emitters.length > 0; }

  /** Emitters to run: [{ scene, p }] with `p` a scene particle entry. */
  set(list) {
    let budget = PARTICLE_CAP;
    this.emitters = [];
    for (const { scene, p } of list) {
      const max = Math.min(Math.ceil(p.rate * p.life[1] * 1.1) + 1, 400, budget);
      if (max < 1) break;
      budget -= max;
      const e = { scene, p, max, count: 0, carry: 0, pool: new Float32Array(max * PF) };
      // settle into a steady state, as if the map had been running
      for (let t = 0; t < p.life[1]; t += 1 / 20) this.#stepOne(e, 1 / 20);
      this.emitters.push(e);
    }
  }

  step(dt) { for (const e of this.emitters) this.#stepOne(e, dt); }

  #spawn(e) {
    const p = e.p, m = p.m, o = e.count * PF, f = e.pool;
    const r = Math.random;
    const lerp = (a, b) => a + (b - a) * r();
    let x = lerp(p.location[0][0], p.location[1][0]);
    let y = lerp(p.location[0][1], p.location[1][1]);
    let z = lerp(p.location[0][2], p.location[1][2]);
    if (p.radius > 0) {
      const ang = r() * Math.PI * 2, rad = p.radius * Math.sqrt(r());
      x += Math.cos(ang) * rad; y += Math.sin(ang) * rad; z += (r() - 0.5) * p.height;
    }
    const vx = lerp(p.velocity[0][0], p.velocity[1][0]);
    const vy = lerp(p.velocity[0][1], p.velocity[1][1]);
    const vz = lerp(p.velocity[0][2], p.velocity[1][2]);
    // component space to world: rows r0 r1 r2, then translation
    f[o] = x * m[0] + y * m[3] + z * m[6] + m[9];
    f[o + 1] = x * m[1] + y * m[4] + z * m[7] + m[10];
    f[o + 2] = x * m[2] + y * m[5] + z * m[8] + m[11];
    f[o + 3] = vx * m[0] + vy * m[3] + vz * m[6];
    f[o + 4] = vx * m[1] + vy * m[4] + vz * m[7];
    f[o + 5] = vx * m[2] + vy * m[5] + vz * m[8];
    f[o + 6] = 0;
    f[o + 7] = lerp(p.life[0], p.life[1]);
    const scale = Math.hypot(m[0], m[1], m[2]) || 1;
    const sx = lerp(p.size[0][0], p.size[1][0]), sy = lerp(p.size[0][1], p.size[1][1]);
    f[o + 8] = Math.max(sx, sy * 0.5, 1) * scale;
    f[o + 9] = r() * Math.PI * 2;
    f[o + 10] = lerp(p.spin[0], p.spin[1]) * Math.PI * 2;
    f[o + 11] = Math.floor(r() * p.frames[0] * p.frames[1]);
    e.count++;
  }

  #stepOne(e, dt) {
    const p = e.p, f = e.pool, a = p.acceleration;
    e.carry += p.rate * dt;
    while (e.carry >= 1) { e.carry -= 1; if (e.count < e.max) this.#spawn(e); }
    for (let i = 0; i < e.count; i++) {
      const o = i * PF;
      f[o + 6] += dt;
      if (f[o + 6] >= f[o + 7]) {
        // replace the dead particle with the last one
        e.count--;
        if (i < e.count) f.copyWithin(o, e.count * PF, e.count * PF + PF);
        i--;
        continue;
      }
      f[o + 3] += a[0] * dt; f[o + 4] += a[1] * dt; f[o + 5] += a[2] * dt;
      f[o] += f[o + 3] * dt; f[o + 1] += f[o + 4] * dt; f[o + 2] += f[o + 5] * dt;
      f[o + 9] += f[o + 10] * dt;
    }
  }

  draw(gl, vp, eye, ctx) {
    if (!this.emitters.length) return;
    const v = this.viewer, pr = this.prog, u = pr.u;
    const dir = ctx.dir;
    const right = norm(cross(dir, [0, 0, 1]));
    const up = cross(right, dir);
    gl.useProgram(pr.p);
    gl.uniformMatrix4fv(u.u_vp, false, vp);
    v.envUniforms(u, eye, ctx.colors);
    gl.uniform3fv(u.u_right, right);
    gl.uniform3fv(u.u_up, up);
    gl.uniform1i(u.u_tex, 0);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindVertexArray(this.vao);
    gl.enable(gl.BLEND);
    for (const e of this.emitters) {
      if (!e.count) continue;
      const s = v.scenes.get(e.scene);
      if (!s) continue;
      const p = e.p, mat = s.materials[p.mat] || {};
      const tex = mat.tex >= 0 ? s.textures[mat.tex] : null;
      const cut = !!(mat.masked && tex && !mat.mask);
      const additive = mat.additive || (mat.unlit && !cut && !mat.translucent);
      if (this.data.length < e.count * 10) this.data = new Float32Array(e.count * 20);
      const d = this.data, f = e.pool;
      const frames = p.frames[0] * p.frames[1];
      for (let i = 0; i < e.count; i++) {
        const o = i * PF, k = i * 10;
        const t = f[o + 6] / f[o + 7];
        // colour and alpha over life: start, middle, end
        const h = t < 0.5 ? t * 2 : (t - 0.5) * 2, i0 = t < 0.5 ? 0 : 1;
        const c0 = p.color[i0], c1 = p.color[i0 + 1];
        const alpha = p.alpha[i0] + (p.alpha[i0 + 1] - p.alpha[i0]) * h;
        d[k] = f[o]; d[k + 1] = f[o + 1]; d[k + 2] = f[o + 2]; d[k + 3] = f[o + 8];
        d[k + 4] = c0[0] + (c1[0] - c0[0]) * h;
        d[k + 5] = c0[1] + (c1[1] - c0[1]) * h;
        d[k + 6] = c0[2] + (c1[2] - c0[2]) * h;
        // fade in and out a little so sprites never pop
        d[k + 7] = Math.max(alpha, 0) * Math.min(1, t * 8, (1 - t) * 6);
        d[k + 8] = f[o + 9];
        d[k + 9] = p.frames_over_life ? Math.min(Math.floor(t * frames), frames - 1) : f[o + 11];
      }
      gl.bindBuffer(gl.ARRAY_BUFFER, this.inst);
      gl.bufferData(gl.ARRAY_BUFFER, d.subarray(0, e.count * 10), gl.STREAM_DRAW);
      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.uniform2f(u.u_frames, p.frames[0], p.frames[1]);
      gl.uniform4f(u.u_mode, tex ? 1 : 0, cut ? 1 : 0, ctx.exposure, mat.mask ? 1 : 0);
      if (cut) { gl.disable(gl.BLEND); gl.depthMask(true); } else {
        gl.enable(gl.BLEND); gl.depthMask(false);
        gl.blendFunc(gl.SRC_ALPHA, additive ? gl.ONE : gl.ONE_MINUS_SRC_ALPHA);
      }
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, e.count);
    }
    gl.disable(gl.BLEND);
    gl.depthMask(true);
    gl.bindVertexArray(null);
  }
}

// r0 r1 r2 t (12), colour + fog scale (4), id (1), lightmap uv (4), scale 0 + kind (4), scale 1 (3)
const FLOATS = 28;
// eye at centre field, a little above car height
const EYE = [0, 0, 420];
const FOV = { min: 12, max: 100, start: 75 };

function compile(gl, vs, fs) {
  const p = gl.createProgram();
  for (const [type, src] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
    const s = gl.createShader(type);
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
    gl.attachShader(p, s);
  }
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p));
  const u = {};
  const n = gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS);
  for (let i = 0; i < n; i++) {
    const info = gl.getActiveUniform(p, i);
    u[info.name] = gl.getUniformLocation(p, info.name);
  }
  return { p, u };
}

// ---- column-major mat4 helpers ----
const M4 = {
  mul(a, b) {
    const o = new Float32Array(16);
    for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) {
      let s = 0;
      for (let k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k];
      o[c * 4 + r] = s;
    }
    return o;
  },
  perspective(fovy, aspect, near, far) {
    const f = 1 / Math.tan(fovy / 2), o = new Float32Array(16);
    o[0] = f / aspect; o[5] = f; o[10] = (far + near) / (near - far); o[11] = -1; o[14] = 2 * far * near / (near - far);
    return o;
  },
  lookAt(eye, at, up) {
    const z = norm(sub(eye, at)), x = norm(cross(up, z)), y = cross(z, x);
    return new Float32Array([x[0], y[0], z[0], 0, x[1], y[1], z[1], 0, x[2], y[2], z[2], 0,
      -dot(x, eye), -dot(y, eye), -dot(z, eye), 1]);
  },
  invert(m) {
    const inv = new Float32Array(16);
    inv[0] = m[5]*m[10]*m[15]-m[5]*m[11]*m[14]-m[9]*m[6]*m[15]+m[9]*m[7]*m[14]+m[13]*m[6]*m[11]-m[13]*m[7]*m[10];
    inv[4] = -m[4]*m[10]*m[15]+m[4]*m[11]*m[14]+m[8]*m[6]*m[15]-m[8]*m[7]*m[14]-m[12]*m[6]*m[11]+m[12]*m[7]*m[10];
    inv[8] = m[4]*m[9]*m[15]-m[4]*m[11]*m[13]-m[8]*m[5]*m[15]+m[8]*m[7]*m[13]+m[12]*m[5]*m[11]-m[12]*m[7]*m[9];
    inv[12] = -m[4]*m[9]*m[14]+m[4]*m[10]*m[13]+m[8]*m[5]*m[14]-m[8]*m[6]*m[13]-m[12]*m[5]*m[10]+m[12]*m[6]*m[9];
    inv[1] = -m[1]*m[10]*m[15]+m[1]*m[11]*m[14]+m[9]*m[2]*m[15]-m[9]*m[3]*m[14]-m[13]*m[2]*m[11]+m[13]*m[3]*m[10];
    inv[5] = m[0]*m[10]*m[15]-m[0]*m[11]*m[14]-m[8]*m[2]*m[15]+m[8]*m[3]*m[14]+m[12]*m[2]*m[11]-m[12]*m[3]*m[10];
    inv[9] = -m[0]*m[9]*m[15]+m[0]*m[11]*m[13]+m[8]*m[1]*m[15]-m[8]*m[3]*m[13]-m[12]*m[1]*m[11]+m[12]*m[3]*m[9];
    inv[13] = m[0]*m[9]*m[14]-m[0]*m[10]*m[13]-m[8]*m[1]*m[14]+m[8]*m[2]*m[13]+m[12]*m[1]*m[10]-m[12]*m[2]*m[9];
    inv[2] = m[1]*m[6]*m[15]-m[1]*m[7]*m[14]-m[5]*m[2]*m[15]+m[5]*m[3]*m[14]+m[13]*m[2]*m[7]-m[13]*m[3]*m[6];
    inv[6] = -m[0]*m[6]*m[15]+m[0]*m[7]*m[14]+m[4]*m[2]*m[15]-m[4]*m[3]*m[14]-m[12]*m[2]*m[7]+m[12]*m[3]*m[6];
    inv[10] = m[0]*m[5]*m[15]-m[0]*m[7]*m[13]-m[4]*m[1]*m[15]+m[4]*m[3]*m[13]+m[12]*m[1]*m[7]-m[12]*m[3]*m[5];
    inv[14] = -m[0]*m[5]*m[14]+m[0]*m[6]*m[13]+m[4]*m[1]*m[14]-m[4]*m[2]*m[13]-m[12]*m[1]*m[6]+m[12]*m[2]*m[5];
    inv[3] = -m[1]*m[6]*m[11]+m[1]*m[7]*m[10]+m[5]*m[2]*m[11]-m[5]*m[3]*m[10]-m[9]*m[2]*m[7]+m[9]*m[3]*m[6];
    inv[7] = m[0]*m[6]*m[11]-m[0]*m[7]*m[10]-m[4]*m[2]*m[11]+m[4]*m[3]*m[10]+m[8]*m[2]*m[7]-m[8]*m[3]*m[6];
    inv[11] = -m[0]*m[5]*m[11]+m[0]*m[7]*m[9]+m[4]*m[1]*m[11]-m[4]*m[3]*m[9]-m[8]*m[1]*m[7]+m[8]*m[3]*m[5];
    inv[15] = m[0]*m[5]*m[10]-m[0]*m[6]*m[9]-m[4]*m[1]*m[10]+m[4]*m[2]*m[9]+m[8]*m[1]*m[6]-m[8]*m[2]*m[5];
    const det = m[0]*inv[0]+m[1]*inv[4]+m[2]*inv[8]+m[3]*inv[12];
    for (let i = 0; i < 16; i++) inv[i] /= det || 1;
    return inv;
  },
};
const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const norm = (a) => { const l = Math.hypot(a[0], a[1], a[2]) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };
const flipY = (v) => [v[0], -v[1], v[2]];

// looking down the length of the pitch at a goal
const DEFAULT_LOOK = { yaw: Math.PI / 2, pitch: -0.08, fov: FOV.start };

class Viewer {
  constructor(canvas) {
    this.canvas = canvas;
    // the scene renders multisampled into its own target, so the canvas needs none
    const gl = canvas.getContext('webgl2', { antialias: false, alpha: false, depth: false });
    if (!gl) throw new Error('This system has no WebGL2 support.');
    this.gl = gl;
    this.s3tc = gl.getExtension('WEBGL_compressed_texture_s3tc');
    this.bptc = gl.getExtension('EXT_texture_compression_bptc');
    this.aniso = gl.getExtension('EXT_texture_filter_anisotropic');
    this.main = compile(gl, VS, FS);
    this.sky = compile(gl, SKY_VS, SKY_FS);
    this.bright = compile(gl, POST_VS, BRIGHT_FS);
    this.blur = compile(gl, POST_VS, BLUR_FS);
    this.final = compile(gl, POST_VS, FINAL_FS);
    this.skyVao = gl.createVertexArray();
    // linear light needs a float target; without one, values above white clip before bloom
    this.hdr = !!gl.getExtension('EXT_color_buffer_float');
    this.targets = null;
    this.time = 0;
    this.animate = false; // water ripples and particles keep the view redrawing
    this.scenes = new Map(); // id -> { vbo, ibo, meshes, materials, textures: [WebGLTexture|null] }
    this.buckets = new Map(); // instance groups: scene|mesh|materials|translucent
    this.items = []; // visible items, by pick id
    this.selected = -1;
    this.onSelect = null;
    this.look = { ...DEFAULT_LOOK };
    // exposure and lightmap gain, adjustable from the console while tuning
    this.tune = { exposure: 1.0, gain: 0.3, unlit: 1.0, glass: 0.12, glow: 0.25, fx: 0.45, soft: 0.2, haze: 0.18 };
    this.floor = 0;
    this.env = null;
    this.fogOn = true;
    this.gradeOn = true;
    this.highlight = true;
    this.dirty = true;
    this.pickFbo = null;
    this.particles = new ParticleLayer(this);
    this.#controls();
    new ResizeObserver(() => { this.dirty = true; }).observe(canvas);
    let last = performance.now();
    const loop = (now) => {
      const dt = Math.min((now - last) / 1000, 0.1);
      last = now;
      // only animate while visible, so a hidden viewer costs nothing
      if (this.animate && !document.hidden) { this.time += dt; this.particles?.step(dt); this.dirty = true; }
      if (this.dirty) this.#render();
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  }

  has(id) { return this.scenes.has(id); }

  /** Upload a scene's geometry. `scene` is the JSON, `buffer` the binary blob. */
  upload(id, scene, buffer) {
    const gl = this.gl;
    const vbo = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
    gl.bufferData(gl.ARRAY_BUFFER, new Uint8Array(buffer, 0, scene.vertex_bytes), gl.STATIC_DRAW);
    const ibo = gl.createBuffer();
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint8Array(buffer, scene.vertex_bytes), gl.STATIC_DRAW);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, null);
    this.scenes.set(id, { vbo, ibo, meshes: scene.meshes, materials: scene.materials, textures: [] });
  }

  /** Upload a scene's textures from the texture blob. */
  uploadTextures(id, scene, buffer) {
    const gl = this.gl, s = this.scenes.get(id);
    if (!s) return;
    const formats = {
      1: this.s3tc?.COMPRESSED_RGBA_S3TC_DXT1_EXT,
      3: this.s3tc?.COMPRESSED_RGBA_S3TC_DXT3_EXT,
      5: this.s3tc?.COMPRESSED_RGBA_S3TC_DXT5_EXT,
      7: this.bptc?.COMPRESSED_RGBA_BPTC_UNORM_EXT,
    };
    s.textures = scene.textures.map((t) => {
      const tex = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, tex);
      const levels = t.mips.map(([w, h, off, len]) => ({ w, h, data: new Uint8Array(buffer, off, len) }));
      try {
        if (t.format === 8) {
          const [l] = levels;
          gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, l.w, l.h, 0, gl.RGBA, gl.UNSIGNED_BYTE, l.data);
          gl.generateMipmap(gl.TEXTURE_2D);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
        } else if (formats[t.format]) {
          levels.forEach((l, i) => gl.compressedTexImage2D(gl.TEXTURE_2D, i, formats[t.format], l.w, l.h, 0, l.data));
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAX_LEVEL, levels.length - 1);
          gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, levels.length > 1 ? gl.LINEAR_MIPMAP_LINEAR : gl.LINEAR);
        } else {
          gl.deleteTexture(tex);
          return null;
        }
      } catch {
        gl.deleteTexture(tex);
        return null;
      }
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.REPEAT);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.REPEAT);
      if (this.aniso) gl.texParameterf(gl.TEXTURE_2D, this.aniso.TEXTURE_MAX_ANISOTROPY_EXT, 4);
      return tex;
    });
    this.dirty = true;
  }

  /** Free every scene not in `keep`. */
  retain(keep) {
    const gl = this.gl;
    for (const [id, s] of this.scenes) {
      if (keep.has(id)) continue;
      for (const [key, b] of this.buckets) if (b.scene === id) { gl.deleteVertexArray(b.vao); gl.deleteBuffer(b.buf); this.buckets.delete(key); }
      for (const t of s.textures) if (t) gl.deleteTexture(t);
      gl.deleteBuffer(s.vbo); gl.deleteBuffer(s.ibo);
      this.scenes.delete(id);
    }
  }

  // Items share a draw when they share mesh, materials and lightmap source: atlas items
  // instance together, per-vertex lightmapped items each read their own samples.
  #bucket(sceneId, meshIndex, mats, soft, kind, lm) {
    const lmKey = !lm ? '' : lm.kind === 1 ? `v${lm.off}` : `t${lm.tex[0]},${lm.tex[1]}`;
    const key = `${sceneId}|${meshIndex}|${mats.join(',')}|${soft ? 1 : 0}|${kind}|${lmKey}`;
    let b = this.buckets.get(key);
    if (b) return b;
    const gl = this.gl, s = this.scenes.get(sceneId), m = s.meshes[meshIndex];
    const vao = gl.createVertexArray();
    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, s.vbo);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 12, m.pos);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribPointer(1, 4, gl.UNSIGNED_BYTE, true, 4, m.nrm);
    gl.enableVertexAttribArray(8);
    gl.vertexAttribPointer(8, 2, gl.HALF_FLOAT, false, 4, m.uv);
    gl.enableVertexAttribArray(9);
    gl.vertexAttribPointer(9, 2, gl.HALF_FLOAT, false, 4, m.uv2);
    if (lm?.kind === 1) {
      gl.enableVertexAttribArray(10);
      gl.vertexAttribPointer(10, 4, gl.UNSIGNED_BYTE, true, 8, lm.off);
      gl.enableVertexAttribArray(11);
      gl.vertexAttribPointer(11, 4, gl.UNSIGNED_BYTE, true, 8, lm.off + 4);
    } else {
      gl.disableVertexAttribArray(10);
      gl.disableVertexAttribArray(11);
    }
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, s.ibo);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    for (const [loc, size, off] of [[2, 3, 0], [3, 3, 12], [4, 3, 24], [5, 3, 36], [6, 4, 48], [7, 1, 64],
      [12, 4, 68], [13, 4, 84], [14, 3, 100]]) {
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, size, gl.FLOAT, false, FLOATS * 4, off);
      gl.vertexAttribDivisor(loc, 1);
    }
    gl.bindVertexArray(null);
    const lmTex = lm?.kind === 2 ? lm.tex : null;
    b = { scene: sceneId, mesh: m, mats, soft, kind, lmTex, vao, buf, count: 0, data: [] };
    this.buckets.set(key, b);
    return b;
  }

  /**
   * Show these items: [{ scene, item, color: [r,g,b], soft, kind: 0 | 1 water | 2 sky, swapped }].
   * `soft` draws untextured glows of the item as fading light shafts. Item order gives the pick id.
   */
  setItems(list) {
    const gl = this.gl;
    this.items = list;
    for (const b of this.buckets.values()) b.data = [];
    let water = false;
    list.forEach((entry, id) => {
      if (!this.scenes.has(entry.scene)) return;
      const lm = entry.item.lm;
      const kind = entry.kind || 0;
      if (kind === 1) water = true;
      const b = this.#bucket(entry.scene, entry.item.mesh, entry.item.mats, entry.soft, kind, lm);
      const m = entry.item.m;
      b.data.push(m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9], m[10], m[11],
        entry.color[0], entry.color[1], entry.color[2], entry.swapped ? -1 : 1, id);
      if (lm) b.data.push(...lm.uv, ...lm.s0, lm.kind, ...lm.s1);
      else b.data.push(1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    });
    for (const [key, b] of this.buckets) {
      b.count = b.data.length / FLOATS;
      if (!b.count) { gl.deleteVertexArray(b.vao); gl.deleteBuffer(b.buf); this.buckets.delete(key); continue; }
      gl.bindBuffer(gl.ARRAY_BUFFER, b.buf);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(b.data), gl.DYNAMIC_DRAW);
      b.data = null;
    }
    this.hasWater = water;
    this.#animation();
    // pick ids change with the list, so an old selection would point at another item
    if (this.selected >= 0) this.select(-1);
    this.dirty = true;
  }

  #animation() { this.animate = !!(this.hasWater || this.particles?.active()); }

  /** Ambient particle emitters to run: [{ scene, p }]. */
  setParticles(list) { this.particles.set(list); this.#animation(); this.dirty = true; }

  /** Floor height under centre field; the eye stands a car's height above it. */
  setFloor(z) { this.floor = z; this.dirty = true; }

  setEnv(env) { this.env = env; this.dirty = true; }
  setFog(on) { this.fogOn = on; this.dirty = true; }
  setGrading(on) { this.gradeOn = on; this.dirty = true; }
  setHighlight(on) { this.highlight = on; this.dirty = true; }

  select(id) {
    this.selected = id;
    this.dirty = true;
    if (this.onSelect) this.onSelect(id >= 0 ? this.items[id] : null);
  }

  resetView() { this.look = { ...DEFAULT_LOOK }; this.dirty = true; this.onLook?.(); }

  #dir() {
    const l = this.look;
    return [Math.cos(l.pitch) * Math.cos(l.yaw), Math.cos(l.pitch) * Math.sin(l.yaw), Math.sin(l.pitch)];
  }

  #matrices() {
    const canvas = this.canvas;
    const eye = [EYE[0], EYE[1], EYE[2] + (this.floor || 0)];
    const proj = M4.perspective(this.look.fov * Math.PI / 180, canvas.width / Math.max(canvas.height, 1), 25, 2.5e6);
    // build the view in mirrored space, then mirror world Y into it
    const at = [eye[0] + this.#dir()[0], eye[1] + this.#dir()[1], eye[2] + this.#dir()[2]];
    const view = M4.lookAt(flipY(eye), flipY(at), [0, 0, 1]);
    const mirror = new Float32Array([1, 0, 0, 0, 0, -1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
    return { eye, vp: M4.mul(proj, M4.mul(view, mirror)) };
  }

  #resize() {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const w = Math.max(1, Math.round(this.canvas.clientWidth * dpr));
    const h = Math.max(1, Math.round(this.canvas.clientHeight * dpr));
    if (this.canvas.width !== w || this.canvas.height !== h) { this.canvas.width = w; this.canvas.height = h; }
  }

  #envColors() {
    const e = this.env || {};
    const scale = (l, k, fallback) => l ? l.color.map((c) => Math.min(c * Math.max(l.brightness, 0.25) * k, 1.6)) : fallback;
    const sunDir = e.sun?.dir || norm([-0.4, 0.3, 0.85]);
    const sunCol = scale(e.sun, 1, [1, 0.97, 0.9]);
    const skyCol = e.sky ? scale(e.sky, 0.45, [0.55, 0.62, 0.72]) : [0.55, 0.62, 0.72];
    const groundCol = e.sky_lower && e.sky_lower.brightness > 0 ? scale(e.sky_lower, 0.45, [0.3, 0.28, 0.26]) : skyCol.map((c) => c * 0.45);
    const fog = e.fog;
    // Unreal stores fog colours in sRGB and multiplies them by their brightness in linear
    const linear = (c, k) => c.map((v) => Math.pow(v, 2.2) * k);
    const fogCol = fog ? linear(fog.color, fog.brightness) : [0, 0, 0];
    const fogIn = fog ? linear(fog.inscatter, fog.inscatter_brightness) : [0, 0, 0];
    // sky gradient for maps whose sky dome the viewer cannot draw: the fog's colour at the
    // horizon (map makers match it to the sky), deepening overhead
    const horizon = fog ? fog.color.map((c) => Math.min(c, 1)) : [0.72, 0.82, 0.92];
    const top = horizon.map((c) => Math.pow(c, 1.8) * 0.95);
    const bottom = horizon.map((c) => c * 0.55);
    return { sunDir, sunCol, skyCol, groundCol, fog, fogCol, fogIn, top, horizon, bottom, sunDynamic: !!e.sun?.dominant };
  }

  /** Sky gradient and height fog uniforms, shared by the scene, background and particles. */
  envUniforms(u, eye, colors) {
    const gl = this.gl, f = colors.fog;
    gl.uniform3fv(u.u_eye, eye);
    gl.uniform3fv(u.u_sun_dir, colors.sunDir);
    gl.uniform3fv(u.u_top, colors.top);
    gl.uniform3fv(u.u_horizon, colors.horizon);
    gl.uniform3fv(u.u_bottom, colors.bottom);
    // Unreal 3 scales density and falloff by 1/1000 before use
    gl.uniform4f(u.u_fog, f ? f.density / 1000 : 0, f ? f.falloff / 1000 : 0, f ? f.height : 0, f ? f.start : 0);
    const cosT = f ? Math.min(Math.max(Math.cos((f.terminator || 0) * Math.PI / 180), -0.999), 0.999) : 0.999;
    gl.uniform4f(u.u_fog2, f ? f.max_opacity : 0, f && this.fogOn ? 1 : 0, cosT, 0);
    gl.uniform3fv(u.u_fog_col, colors.fogCol);
    gl.uniform3fv(u.u_fog_in, colors.fogIn);
  }

  #draw(pick, vp, eye, colors) {
    const gl = this.gl, u = this.main.u;
    gl.useProgram(this.main.p);
    gl.uniformMatrix4fv(u.u_vp, false, vp);
    this.envUniforms(u, eye, colors);
    gl.uniform3fv(u.u_sun_col, colors.sunCol);
    gl.uniform3fv(u.u_sky_col, colors.skyCol);
    gl.uniform3fv(u.u_ground_col, colors.groundCol);
    gl.uniform1f(u.u_time, this.time);
    gl.uniform1i(u.u_pick, pick ? 1 : 0);
    gl.uniform1f(u.u_sel, pick ? -10 : this.selected);
    gl.uniform1f(u.u_highlight, this.highlight ? 1 : 0);
    gl.uniform1i(u.u_tex, 0);
    gl.uniform1i(u.u_lm0, 1);
    gl.uniform1i(u.u_lm1, 2);
    const t = this.tune;
    gl.uniform4f(u.u_look, t.exposure, t.gain, colors.sunDynamic ? 1 : 0, t.unlit);
    // opaque first, then translucent without depth writes; picking ignores see-through surfaces
    for (const pass of pick ? [0] : [0, 1]) {
      gl.uniform1f(u.u_alpha, pass ? 0.45 : 1);
      if (pass && !pick) { gl.enable(gl.BLEND); gl.depthMask(false); }
      for (const b of this.buckets.values()) {
        const s = this.scenes.get(b.scene);
        if (!s || !b.count) continue;
        gl.bindVertexArray(b.vao);
        gl.uniform1f(u.u_far, b.kind === 2 ? 1 : 0);
        if (b.lmTex) {
          gl.activeTexture(gl.TEXTURE1);
          gl.bindTexture(gl.TEXTURE_2D, s.textures[b.lmTex[0]] || null);
          gl.activeTexture(gl.TEXTURE2);
          gl.bindTexture(gl.TEXTURE_2D, s.textures[b.lmTex[1]] || null);
        }
        gl.activeTexture(gl.TEXTURE0);
        b.mesh.sections.forEach((section, k) => {
          const mat = s.materials[b.mats[k]] || {};
          const tex = mat.tex >= 0 ? s.textures[mat.tex] : null;
          const mask = !!(mat.mask && tex);
          // fog sheets the viewer cannot rebuild become haze, effects become soft shafts
          const haze = mat.unlit && ((b.kind === 3 && (!tex || mask)) || (b.kind === 2 && (mask || (!tex && mat.translucent))));
          const soft = !haze && b.soft && mat.unlit && !tex;
          const water = b.kind === 1 && (!tex || mask);
          const translucent = mat.translucent || mask || soft || haze;
          if (translucent !== !!pass) return;
          if (pass && !pick) {
            // unlit see-through surfaces (nets, glows, light shafts) add light in game
            const additive = !haze && (mat.additive || (mat.unlit && (tex || soft) && !water));
            gl.blendFunc(gl.SRC_ALPHA, additive ? gl.ONE : gl.ONE_MINUS_SRC_ALPHA);
            // the arena glass and nets are barely visible in game; anything stronger veils the view
            const t = this.tune;
            gl.uniform1f(u.u_alpha, haze ? t.haze : mask ? t.fx : soft ? t.soft : water ? 0.99 : additive ? t.glow : t.glass);
          }
          gl.bindTexture(gl.TEXTURE_2D, tex);
          gl.uniform4f(u.u_mat, tex ? 1 : 0, tex && mat.masked ? 1 : 0, mat.unlit ? 1 : 0, mat.color ? 1 : 0);
          gl.uniform4f(u.u_mat2, mask ? 1 : 0, soft ? 1 : 0, haze ? 3 : water ? 1 : b.kind === 2 ? 2 : 0, mat.unlit ? 0 : 1);
          if (mat.color) gl.uniform3fv(u.u_tint, mat.color.map((c) => Math.min(c, 1.4)));
          if (mat.light) gl.uniform4f(u.u_light, mat.light[0], mat.light[1], mat.light[2], 1);
          else gl.uniform4f(u.u_light, 1, 1, 1, 0);
          gl.drawElementsInstanced(gl.TRIANGLES, section.count, gl.UNSIGNED_INT, section.idx, b.count);
        });
      }
      gl.disable(gl.BLEND); gl.depthMask(true);
    }
    gl.bindVertexArray(null);
  }

  // Render targets: a multisampled linear-light scene, its resolved copy, and two
  // quarter-size bloom buffers.
  #targets(w, h) {
    const gl = this.gl;
    if (this.targets && this.targets.w === w && this.targets.h === h) return this.targets;
    if (this.targets) {
      const t = this.targets;
      for (const f of [t.msFb, t.sceneFb, t.bloomFb[0], t.bloomFb[1]]) gl.deleteFramebuffer(f);
      for (const r of [t.msColor, t.msDepth]) gl.deleteRenderbuffer(r);
      for (const x of [t.scene, t.bloom[0], t.bloom[1]]) gl.deleteTexture(x);
    }
    const format = this.hdr ? gl.RGBA16F : gl.RGBA8;
    const samples = Math.min(4, gl.getParameter(gl.MAX_SAMPLES) || 0);
    const texture = (tw, th) => {
      const t = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texStorage2D(gl.TEXTURE_2D, 1, format, tw, th);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      return t;
    };
    const framebuffer = (t) => {
      const f = gl.createFramebuffer();
      gl.bindFramebuffer(gl.FRAMEBUFFER, f);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0);
      return f;
    };
    const msColor = gl.createRenderbuffer();
    gl.bindRenderbuffer(gl.RENDERBUFFER, msColor);
    gl.renderbufferStorageMultisample(gl.RENDERBUFFER, samples, format, w, h);
    const msDepth = gl.createRenderbuffer();
    gl.bindRenderbuffer(gl.RENDERBUFFER, msDepth);
    gl.renderbufferStorageMultisample(gl.RENDERBUFFER, samples, gl.DEPTH_COMPONENT24, w, h);
    const msFb = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, msFb);
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, msColor);
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, msDepth);
    const scene = texture(w, h);
    const bw = Math.max(1, w >> 2), bh = Math.max(1, h >> 2);
    const bloom = [texture(bw, bh), texture(bw, bh)];
    this.targets = { w, h, bw, bh, msFb, msColor, msDepth, scene, sceneFb: framebuffer(scene), bloom, bloomFb: bloom.map(framebuffer) };
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    return this.targets;
  }

  #render() {
    this.dirty = false;
    this.#resize();
    const gl = this.gl;
    const w = this.canvas.width, h = this.canvas.height;
    const t = this.#targets(w, h);
    const { eye, vp } = this.#matrices();
    const colors = this.#envColors();
    gl.bindFramebuffer(gl.FRAMEBUFFER, t.msFb);
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    gl.disable(gl.CULL_FACE);

    // background: the sky gradient seen through the fog, behind any sky dome
    const s = this.sky;
    gl.useProgram(s.p);
    gl.uniformMatrix4fv(s.u.u_inv, false, M4.invert(vp));
    this.envUniforms(s.u, eye, colors);
    gl.uniform1f(s.u.u_exposure, this.tune.exposure);
    gl.depthMask(false);
    gl.bindVertexArray(this.skyVao);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.depthMask(true);

    this.#draw(false, vp, eye, colors);
    this.particles.draw(gl, vp, eye, { exposure: this.tune.exposure, colors, dir: this.#dir() });

    // resolve, then bloom and grading
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, t.msFb);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, t.sceneFb);
    gl.blitFramebuffer(0, 0, w, h, 0, 0, w, h, gl.COLOR_BUFFER_BIT, gl.NEAREST);
    gl.disable(gl.DEPTH_TEST);
    gl.bindVertexArray(this.skyVao);
    const g = (this.env && this.env.grading) || null;
    const bloomOn = !!(this.gradeOn && g && g.bloom && g.bloom_scale > 0 && this.hdr);
    if (bloomOn) {
      gl.viewport(0, 0, t.bw, t.bh);
      gl.bindFramebuffer(gl.FRAMEBUFFER, t.bloomFb[0]);
      gl.useProgram(this.bright.p);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, t.scene);
      gl.uniform1i(this.bright.u.u_src, 0);
      gl.uniform2f(this.bright.u.u_texel, 1 / w, 1 / h);
      gl.uniform1f(this.bright.u.u_threshold, g.bloom_threshold);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      gl.useProgram(this.blur.p);
      gl.uniform1i(this.blur.u.u_src, 0);
      for (const [from, to, step] of [[0, 1, [1 / t.bw, 0]], [1, 0, [0, 1 / t.bh]], [0, 1, [2 / t.bw, 0]], [1, 0, [0, 2 / t.bh]]]) {
        gl.bindFramebuffer(gl.FRAMEBUFFER, t.bloomFb[to]);
        gl.bindTexture(gl.TEXTURE_2D, t.bloom[from]);
        gl.uniform2f(this.blur.u.u_step, step[0], step[1]);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
      }
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, w, h);
    const f = this.final;
    gl.useProgram(f.p);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, t.scene);
    gl.uniform1i(f.u.u_scene, 0);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, t.bloom[0]);
    gl.uniform1i(f.u.u_bloom, 1);
    const tint = g ? g.bloom_tint : [1, 1, 1];
    gl.uniform4f(f.u.u_bloom_tint, tint[0], tint[1], tint[2], bloomOn ? g.bloom_scale : 0);
    const grade = !!(this.gradeOn && g);
    gl.uniform1f(f.u.u_grade, grade ? 1 : 0);
    if (grade) {
      gl.uniform4f(f.u.u_shadows, g.shadows[0], g.shadows[1], g.shadows[2], g.desaturation);
      gl.uniform3fv(f.u.u_highlights, g.highlights);
      gl.uniform3fv(f.u.u_midtones, g.midtones);
    }
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindVertexArray(null);
    gl.enable(gl.DEPTH_TEST);
  }

  /** Pick id of the item under a canvas pixel, or -1. */
  pick(x, y) {
    const gl = this.gl;
    this.#resize();
    const w = this.canvas.width, h = this.canvas.height;
    if (!this.pickFbo || this.pickFbo.w !== w || this.pickFbo.h !== h) {
      if (this.pickFbo) { gl.deleteFramebuffer(this.pickFbo.fb); gl.deleteRenderbuffer(this.pickFbo.c); gl.deleteRenderbuffer(this.pickFbo.d); }
      const fb = gl.createFramebuffer(), c = gl.createRenderbuffer(), d = gl.createRenderbuffer();
      gl.bindRenderbuffer(gl.RENDERBUFFER, c); gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA8, w, h);
      gl.bindRenderbuffer(gl.RENDERBUFFER, d); gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT24, w, h);
      gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
      gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, c);
      gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, d);
      this.pickFbo = { fb, c, d, w, h };
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.pickFbo.fb);
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    const { eye, vp } = this.#matrices();
    this.#draw(true, vp, eye, this.#envColors());
    const px = new Uint8Array(4);
    const dpr = w / this.canvas.clientWidth;
    gl.readPixels(Math.round(x * dpr), Math.round(h - y * dpr - 1), 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    this.dirty = true;
    return px[0] + px[1] * 256 + px[2] * 65536 - 1;
  }

  zoom(factor) {
    this.look.fov = Math.min(FOV.max, Math.max(FOV.min, this.look.fov * factor));
    this.dirty = true;
    this.onLook?.();
  }

  #controls() {
    const c = this.canvas;
    c.tabIndex = 0;
    let drag = null;
    c.addEventListener('contextmenu', (e) => e.preventDefault());
    c.addEventListener('pointerdown', (e) => {
      c.focus();
      c.setPointerCapture(e.pointerId);
      drag = { x: e.clientX, y: e.clientY, moved: 0 };
      c.classList.add('dragging');
    });
    c.addEventListener('pointermove', (e) => {
      if (!drag) return;
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
      drag.x = e.clientX; drag.y = e.clientY;
      drag.moved += Math.abs(dx) + Math.abs(dy);
      // grab-the-world feel, slower when zoomed in
      const k = 0.0042 * (this.look.fov / FOV.start);
      this.look.yaw += dx * k;
      this.look.pitch = Math.min(1.5, Math.max(-1.5, this.look.pitch + dy * k));
      this.dirty = true;
    });
    const end = (e) => {
      if (drag && drag.moved < 4 && e.button === 0) {
        const r = c.getBoundingClientRect();
        const id = this.pick(e.clientX - r.left, e.clientY - r.top);
        this.select(id >= 0 && id < this.items.length ? id : -1);
      }
      drag = null;
      c.classList.remove('dragging');
    };
    c.addEventListener('pointerup', end);
    c.addEventListener('pointercancel', () => { drag = null; c.classList.remove('dragging'); });
    c.addEventListener('wheel', (e) => {
      e.preventDefault();
      this.zoom(Math.exp(e.deltaY * 0.0012));
    }, { passive: false });
    c.addEventListener('keydown', (e) => {
      if (e.key === 'r' || e.key === 'R') this.resetView();
      if (e.key === '+' || e.key === '=') this.zoom(0.85);
      if (e.key === '-') this.zoom(1 / 0.85);
      if (e.key === 'Escape') this.select(-1);
    });
  }
}

window.Viewer = Viewer;
