// Ported from OpenUltron's neural orb (Apache License 2.0). See NOTICE.
const float TAU = 6.28318530718;
const float PI = 3.14159265359;

float sstep(float x) { x = clamp(x, 0.0, 1.0); return x * x * x * (x * (6.0 * x - 15.0) + 10.0); }

vec3 rot(vec3 p, float yaw, float pitch) {
  float x1 = p.x * cos(yaw) + p.z * sin(yaw);
  float z1 = -p.x * sin(yaw) + p.z * cos(yaw);
  float y2 = p.y * cos(pitch) - z1 * sin(pitch);
  float z2 = p.y * sin(pitch) + z1 * cos(pitch);
  return vec3(x1, y2, z2);
}

// coherent fold: flatten into a sail, twist, curl into a crescent, sweep
vec3 warp(vec3 p, float phi, float T, float th) {
  float ax = cos(th * 2.0 + 0.6), az = sin(th * 2.0 + 0.6);
  float d = p.x * ax + p.z * az;
  float k = 1.0 - 0.5 * T;
  float x = p.x - d * ax * (1.0 - k), y = p.y, z = p.z - d * az * (1.0 - k);
  float a = T * (2.6 * y + 1.1 * sin(phi + 1.8 * x));
  float ca = cos(a), sa = sin(a);
  float x2 = x * ca + z * sa; z = -x * sa + z * ca; x = x2;
  float b = T * (1.5 * sin(phi + 1.4 * y) + 0.9 * x);
  float cb = cos(b), sb = sin(b);
  x2 = x * cb - y * sb; y = x * sb + y * cb; x = x2;
  x = x + T * 0.42 * sin(1.3 * y + phi + 0.7 * z);
  y = y + T * 0.22 * sin(1.1 * z - phi + x);
  z = z + T * 0.42 * sin(1.2 * x + phi * 2.0 + 0.5);
  return vec3(x, y, z);
}

vec3 scatterf(vec3 p, float phi, float s) {
  float dx = sin(3.1 * p.y + 1.7 * p.z + phi) + 0.5 * sin(7.3 * p.z - 5.1 * p.x + 2.0 * phi);
  float dy = sin(2.7 * p.z + 2.3 * p.x - phi) + 0.5 * sin(6.7 * p.x + 4.3 * p.y - phi);
  float dz = sin(3.3 * p.x + 1.9 * p.y + 0.5 * phi) + 0.5 * sin(5.9 * p.y - 6.1 * p.z + phi);
  return p + s * 0.22 * vec3(dx, dy, dz);
}
