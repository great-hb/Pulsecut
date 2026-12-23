#version 330 compatibility
uniform samplerCube environment;
uniform sampler3D noiseMap;
uniform int part;
in vec3 worldNormal;
in vec3 toEye;
in vec2 uv;
in vec3 pattern;
flat in float cutout;
flat in vec4 color;
out vec4 result;

vec3 srgb(vec3 x) {
    return mix(1.055 * pow(x, vec3(1.0/2.4)) - 0.055,
               x * 12.92, lessThanEqual(x, vec3(0.0031308)));
}
vec3 tone(vec3 x) {
    return clamp(x * (2.505*x + 0.031) / (x * (2.425*x + 0.592) + 0.141), 0., 1.);
}
float arrow(vec2 p) {
    const vec2 edge[5] = vec2[](vec2(-.535714,.334286),vec2(.535714,.334286),
        vec2(.535714,.423571),vec2(0.,.655714),vec2(-.535714,.423571));
    p = vec2(p.x*2.-1.,1.-p.y);
    float d2 = 1.;
    bool inside = true;
    for(int i=0; i<5; ++i) {
        vec2 a = p-edge[i], b = edge[(i+1)%5]-edge[i];
        vec2 v = a-b*clamp(dot(a,b)/dot(b,b),0.,1.);
        d2 = min(d2, dot(v,v));
        inside = inside && b.x*a.y >= b.y*a.x;
    }
    float d = sqrt(d2);
    return inside ? 1. : exp(-10.76*d)*(1.-smoothstep(.08,.34,d));
}
float circle(vec2 p, float glow) {
    float r = length(p-.5);
    float width = max(.0025, .5*fwidth(r));
    return max(1.-smoothstep(.1555-width,.1555+width,r),
       glow*.46*exp(-20.25*max(r-.158,0.))*(1.-smoothstep(.269,.316,r)));
}
void main() {
    if (part == 6) {
        float r = length(uv);
        float width = max(.02, .5*fwidth(r));
        float inner = 1.-smoothstep(1.-width,1.+width,r);
        float edge = 1.-smoothstep(cutout-width,cutout+width,r);
        // Fades at the same rate as the normal dot.
        float fade = color.a * color.a;
        result = vec4(srgb(color.rgb * fade) * inner, fade * edge);
        return;
    }
    if (cutout > 0. && textureLod(noiseMap, pattern, 0.).r + 0.1 < 1.1 * cutout) discard;
    if (part == 2 || part == 5) {
        float intensity = (part == 2 ? circle(uv, cutout < 0. ? 0. : 1.) : arrow(uv)) * color.a;
        float alpha = intensity * intensity;
        // The white boost uses the squared output alpha, after the glow fade.
        float white = part == 2 ? alpha * alpha : 0.;
        result = vec4(srgb(min(vec3(1.),color.rgb * alpha + white)), alpha);
    } else if (part == 1) {
        result = vec4(srgb(tone(vec3(1.71875))), color.a);
    } else {
        vec3 n = normalize(worldNormal);
        float dist = max(.0001, length(toEye));
        vec3 v = toEye / dist;
        vec3 dir = reflect(-v,n)*vec3(-1.,1.,-1.);
        float edge = part == 3 ? 0. : clamp((.9-dot(v,n))*2.+max(0.,dist-5.)*.03,0.,1.);
        float r = (part == 3 ? 0. : .05) + edge + clamp(dist*.01-.3,0.,1.);
        float mip = max(.9,r*(1.7-.7*r)*8.-.6);
        float reflected = textureLod(environment,dir,mip).r;
        float gain = part == 3 ? .2 : .92*(1.-edge*.2);
        result = vec4(srgb(tone(color.rgb * reflected * gain)),color.a);
    }
}
