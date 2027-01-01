// Ported from OpenUltron's neural orb (Apache License 2.0). See NOTICE.
in vec2 vUv;
uniform sampler2D uT;
out vec4 o;
void main() { o = texture(uT, vUv); }
