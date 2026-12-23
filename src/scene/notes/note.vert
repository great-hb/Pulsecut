#version 330 compatibility
layout(location=0) in vec3 local;
layout(location=1) in vec3 normal;
layout(location=2) in vec4 originAlpha;
layout(location=3) in vec4 xAxis;
layout(location=4) in vec4 yAxis;
layout(location=5) in vec4 zAxis;
layout(location=6) in vec4 tint;
uniform vec3 eye;
uniform int part;
out vec3 worldNormal;
out vec3 toEye;
out vec2 uv;
out vec3 pattern;
flat out float cutout;
flat out vec4 color;

void main() {
    mat3 basis = mat3(xAxis.xyz, yAxis.xyz, zAxis.xyz);
    vec3 size = vec3(xAxis.w, yAxis.w, zAxis.w);
    vec3 world = originAlpha.xyz + basis * (local * size);
    worldNormal = basis * (normal * sign(size) / max(abs(size), vec3(1e-6)));
    toEye = eye - world;
    pattern = ((world - originAlpha.xyz) * vec3(1., 1., -1.) + tint.xyz) * 2.;
    cutout = tint.w;
    uv = normal.xy;
    color = vec4(tint.rgb, originAlpha.w);
    if (part == 6) {
        // Accuracy dot. It is the outline of a sphere around the scoring center,
        // moved along the line of sight to the near side of its own block. The
        // size shrinks to match, so it looks the same but nearer notes cover it.
        // A negative radius asks for a dark rim outside the dot, for use over arrows.
        float radius = abs(tint.w);
        vec3 center = originAlpha.xyz;
        float away = length(eye - center);
        vec3 f = (eye - center) / max(away, 1e-4);
        vec3 side = normalize(cross(vec3(0., 1., 0.), f) + vec3(1e-6, 0., 0.));
        vec3 reach = 0.2532 * abs(size) / max(abs(transpose(basis) * f), vec3(1e-4));
        float lift = min(min(reach.x, min(reach.y, reach.z)) + 0.02 + radius * 0.5, away * 0.8);
        float rim = tint.w < 0. ? 0.006 + away * 0.0015 : 0.;
        float extent = (radius + rim) * 1.2 + away * 0.003;
        uv = normal.xy * extent / radius;
        cutout = 1. + rim / radius;
        world = center + f * lift
            + (side * normal.x + cross(f, side) * normal.y) * extent * (1. - lift / away);
    }
    gl_Position = gl_ModelViewProjectionMatrix * vec4(world, 1.0);
}
