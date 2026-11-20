#ifdef GL_ES
    #if defined(GL_FRAGMENT_PRECISION_HIGH) && GL_FRAGMENT_PRECISION_HIGH == 1
        precision highp float;
    #else
        precision mediump float;
    #endif
#endif

#if NEW_SHADER_INTERFACE
    in vec2 v_uv;
    out vec4 f_color;
    #define BACKDROP_OUT f_color
#else
    varying vec2 v_uv;
    #define BACKDROP_OUT gl_FragColor
#endif

uniform vec2 u_resolution;
uniform float u_time;
uniform float u_dark;
uniform float u_intensity;
uniform vec3 u_page_color;
uniform float u_in_session;

float bd_hash21(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float bd_vnoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    vec2 u = f * f * (3.0 - 2.0 * f);
    float a = bd_hash21(i);
    float b = bd_hash21(i + vec2(1.0, 0.0));
    float c = bd_hash21(i + vec2(0.0, 1.0));
    float d = bd_hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

float bd_fbm(vec2 p) {
    float v = 0.0;
    float a = 0.5;
    mat2 rot = mat2(0.80, -0.60, 0.60, 0.80);
    for (int i = 0; i < 4; i++) {
        v += a * bd_vnoise(p);
        p = rot * p * 2.03 + vec2(13.7, 7.3);
        a *= 0.5;
    }
    return v;
}

float bd_ign(vec2 n) {
    float f = 0.06711056 * n.x + 0.00583715 * n.y;
    return fract(52.9829189 * fract(f));
}

vec3 bd_dither(vec3 rgb) {
    float n = (bd_ign(gl_FragCoord.xy) - 0.5) * 0.95;
    return clamp(rgb + n / 255.0, 0.0, 1.0);
}

vec4 bd_finalize(vec3 art_dark, vec3 art_light) {
    vec3 art = mix(art_light, art_dark, u_dark);
    // Na conversa ativa, atenua um degrau para manter contraste confortável sobre texto e código.
    float session_scale = mix(1.0, 0.68, u_in_session);
    float amt = clamp(u_intensity * session_scale, 0.0, 1.0);
    vec3 col = mix(u_page_color, art, amt);
    return vec4(bd_dither(col), 1.0);
}
