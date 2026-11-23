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
uniform float u_agent_state;
uniform vec4 u_beat;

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

    // Estado aguardando aprovação ou entrada: leve deslocamento âmbar quente e calmo.
    if (u_agent_state > 1.5) {
        float breathe = 0.88 + 0.12 * sin(u_time * 1.4);
        float spatial = mix(0.72, 1.12, v_uv.y);
        vec3 amber = mix(vec3(0.95, 0.74, 0.38), vec3(0.95, 0.68, 0.30), u_dark);
        float wait_amt = mix(0.034, 0.042, u_dark) * amt * breathe * spatial;
        col = mix(col, amber, wait_amt);
    }

    // Pulsos sutis ligados aos marcos da conversa (enviar, concluir e falhar).
    if (u_beat.x > 0.5) {
        float aspect = u_resolution.x / max(u_resolution.y, 1.0);
        vec2 delta = (v_uv - u_beat.zw) * vec2(aspect, 1.0);
        float dist = length(delta);
        float age = max(u_beat.y, 0.0);

        if (u_beat.x < 1.5) {
            // Envio: crista radial fina e suave expandindo a partir da origem.
            float t = clamp(age / 1.35, 0.0, 1.0);
            float inv = 1.0 - t;
            float ease = 1.0 - inv * inv * inv;
            float radius = mix(0.02, 1.35, ease);
            float width = mix(0.055, 0.13, t);
            float d = (dist - radius) / width;
            float ring = exp(-(d * d));
            float env = smoothstep(0.0, 0.08, t) * inv * inv;
            vec3 crest = mix(vec3(0.42, 0.56, 0.82), vec3(0.78, 0.88, 1.0), u_dark);
            float strength = mix(0.10, 0.14, u_dark) * amt * ring * env;
            col = mix(col, crest, strength);
        } else if (u_beat.x < 2.5) {
            // Conclusão: brilho suave convergindo para o ponto de assentamento.
            float t = clamp(age / 1.50, 0.0, 1.0);
            float inv = 1.0 - t;
            float ease = 1.0 - inv * inv;
            float radius = mix(0.85, 0.04, ease);
            float d = (dist - radius) / 0.18;
            float band = exp(-(d * d));
            float settle = exp(-dist * dist * 4.5) * smoothstep(0.15, 0.70, t);
            float shape = clamp(band * 0.72 + settle * 0.55, 0.0, 1.0);
            float env = smoothstep(0.0, 0.12, t) * inv * inv;
            vec3 glow = mix(vec3(0.24, 0.66, 0.50), vec3(0.50, 0.90, 0.74), u_dark);
            float strength = mix(0.085, 0.11, u_dark) * amt * shape * env;
            col = mix(col, glow, strength);
        } else {
            // Falha: breve queda sutil de luminância com toque discreto de alerta.
            float t = clamp(age / 0.85, 0.0, 1.0);
            float inv = 1.0 - t;
            float env = smoothstep(0.0, 0.09, t) * inv * inv;
            float dip = mix(0.065, 0.14, u_dark) * amt * env;
            col *= 1.0 - dip;
            vec3 tint = mix(vec3(0.76, 0.36, 0.38), vec3(0.42, 0.14, 0.16), u_dark);
            col = mix(col, tint, mix(0.055, 0.075, u_dark) * amt * env);
        }
    }

    return vec4(bd_dither(col), 1.0);
}
