// Ported from OpenUltron's neural orb (Apache License 2.0). See NOTICE.
// The reference moves the neurons and draws their links as points on the processor. Here
// one instance is one link, and the graphics card does both.
layout(location=0) in vec4 aFrom;     // position, seed
layout(location=1) in vec4 aTo;       // position, seed
layout(location=2) in vec4 aFromJit;  // jitter, offset of the impulse
layout(location=3) in vec4 aToJit;    // jitter, speed of the impulse
layout(location=4) in vec4 aLink;     // rank, bend, index
uniform int uKind;                    // 0 links, 1 impulses, 2 flashes at the ends, 3 neurons
uniform float uTh, uPhi, uYaw, uPitch, uAmp, uMorph, uRing, uHeat, uScatter;
uniform float uFire, uPulse, uSettle, uR;
uniform vec2 uC, uRes;
out vec4 vW;

const float WIRE_STEPS = 16.0;
const float TAIL_STEPS = 12.0;

vec3 node(vec4 at, vec3 jit) {
  float s = at.w, th = uTh;
  float k = 0.72 + 0.1 * max(uMorph, uRing) + 0.04 * sin(12.0 * th + s) + 0.05 * uAmp * sin(66.0 * th + s * 2.0);
  vec3 p = at.xyz * k + uSettle * jit;
  p.x += 0.035 * sin(th * 2.0 + s) + 0.02 * sin(th * 5.0 + s * 3.0);
  p.y += 0.035 * sin(th * 3.0 + s * 2.0) + 0.02 * cos(th * 4.0 + s);
  p.z += 0.035 * cos(th * 2.0 + s * 1.7);
  p = warp(p, uPhi, uMorph, th);
  if (uScatter > 0.001) p = scatterf(p, uPhi, uScatter * 0.8);
  p = rot(p, uYaw, uPitch);
  float pp = 3.4 / (3.4 - p.z);
  return vec3(uC + p.xy * uR * pp, clamp((p.z + 1.2) / 2.4, 0.0, 1.0));
}

void show(vec2 s, vec2 w) {
  gl_Position = vec4(s.x / uRes.x * 2.0 - 1.0, 1.0 - s.y / uRes.y * 2.0, 0.0, 1.0);
  vW = vec4(w, 0.0, 0.0);
}

void main() {
  float vis = 0.35 + 0.65 * max(uMorph, uRing);
  float i = float(gl_VertexID);
  gl_PointSize = 1.0;
  vec3 A = node(aFrom, aFromJit.xyz);
  if (uKind == 3) {
    show(A.xy, vec2(0.0, 0.3 * (0.6 + 1.6 * A.z * A.z) * vis));
    return;
  }
  vec3 B = node(aTo, aToJit.xyz);
  float gate = sstep((uFire - aLink.x) * 3.0);
  float head = fract(aFromJit.w + aToJit.w * uPulse);
  if (uKind == 2) {
    vec3 N = i < 0.5 ? A : B;
    float near = (i < 0.5 ? head : 1.0 - head) / 0.12;
    float flash = gate * (i < 0.5 ? 0.5 : 1.0) * exp(-near * near);
    show(N.xy, vec2(0.0, 0.75 * (0.6 + 1.6 * N.z * N.z) * flash * vis));
    return;
  }
  vec2 d = B.xy - A.xy;
  float bend = aLink.y * (1.0 + 0.35 * sin(uTh * 3.0 + aLink.z)) + uSettle * 0.6 * sin(aLink.z * 1.7);
  vec2 M = (A.xy + B.xy) * 0.5 + vec2(-d.y, d.x) * bend;
  float depth = (A.z + B.z) * 0.5;
  float u, w;
  vec2 light;
  if (uKind == 0) {
    u = i / WIRE_STEPS;
    light = vec2(4.0 * (0.05 + 0.16 * depth * depth) * (vis + 0.4 * uAmp + 0.3 * uHeat), 0.0);
  } else {
    if (gate <= 0.0) { show(vec2(-9.0), vec2(0.0)); return; }
    float tail = 0.18 + 0.1 * uHeat, back = i / TAIL_STEPS;
    u = max(0.0, head - back * tail);
    w = gate * (0.6 + 1.4 * depth) * 0.55 * (0.45 + 0.55 * vis) * pow(sin(PI * head), 0.6);
    light = vec2(0.0, 60.0 * w * (1.0 - back) * (1.0 - back) / (tail * max(length(d), 4.0)));
  }
  vec2 s = (1.0 - u) * (1.0 - u) * A.xy + 2.0 * (1.0 - u) * u * M + u * u * B.xy;
  // A sloping line has fewer pixels than its length, so each one is brighter.
  vec2 along = abs((1.0 - u) * (M - A.xy) + u * (B.xy - M)) + 1e-4;
  show(s, light * length(along) / max(along.x, along.y));
}
