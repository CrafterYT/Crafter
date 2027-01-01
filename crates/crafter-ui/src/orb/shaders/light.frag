// Ported from OpenUltron's neural orb (Apache License 2.0). See NOTICE.
in vec4 vW;
uniform float uScale;  // below 1 only where light is added up in 8 bits
out vec4 o;
void main() { o = vW * uScale; }
