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

float bd_sq(float x) {
    return x * x;
}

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
    // Na conversa ativa, acalma suavemente o canal central de leitura e preserva mais cor nas margens.
    float dx_px = abs(v_uv.x - 0.5) * u_resolution.x;
    float wing_t = smoothstep(370.0, 560.0, dx_px);
    float session_channel = mix(0.26, 0.56, wing_t);
    float session_scale = mix(1.0, session_channel, u_in_session);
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

// Biblioteca compartilhada de glifos ASCII 5x7 procedurais (sem texturas e sem operações bitwise,
// 100% compatível com GLSL 120 / 150 / 300 es / 410 Core).
vec2 bd_ascii_bits(int idx) {
    if (idx == 0)  return vec2(0.0, 4096.0);       // '.'
    if (idx == 1)  return vec2(0.0, 69760.0);      // ','
    if (idx == 2)  return vec2(128.0, 128.0);      // ':'
    if (idx == 3)  return vec2(128.0, 69760.0);    // ';'
    if (idx == 4)  return vec2(0.0, 14.0);         // '-'
    if (idx == 5)  return vec2(10240.0, 21.0);     // '~'
    if (idx == 6)  return vec2(14336.0, 448.0);    // '='
    if (idx == 7)  return vec2(8464.0, 34884.0);   // '/'
    if (idx == 8)  return vec2(2184.0, 266306.0);  // '('
    if (idx == 9)  return vec2(4224.0, 4255.0);    // '+'
    if (idx == 10) return vec2(10784.0, 17732.0);  // 'x'
    if (idx == 11) return vec2(21632.0, 4782.0);   // '*'
    if (idx == 12) return vec2(17856.0, 14897.0);  // 'o'
    if (idx == 13) return vec2(4467.0, 26436.0);   // '%'
    if (idx == 14) return vec2(32074.0, 338922.0); // '#'
    return vec2(30254.0, 460725.0);                // '@'
}

float bd_ascii_scale(vec2 res) {
    if (res.y >= 2300.0) return 3.0;
    if (res.y >= 1100.0) return 2.0;
    return 1.0;
}

vec2 bd_ascii_cell_size(vec2 res) {
    float s = bd_ascii_scale(res);
    float ch = (res.y < 300.0) ? 10.0 : (11.0 * s);
    return vec2(7.0 * s, ch);
}

float bd_ascii_glyph(int idx, vec2 local_px, float s) {
    float pad_x = 1.0 * s;
    float pad_y = (u_resolution.y < 300.0) ? 1.0 : (2.0 * s);
    float gx = floor((local_px.x - pad_x) / s);
    float gy = floor((local_px.y - pad_y) / s);
    if (gx < 0.0 || gx > 4.0 || gy < 0.0 || gy > 6.0) {
        return 0.0;
    }
    vec2 bits = bd_ascii_bits(idx);
    float val = (gy < 2.5) ? bits.x : bits.y;
    float row = (gy < 2.5) ? gy : (gy - 3.0);
    float p = floor(exp2(row * 5.0 + gx) + 0.5);
    return mod(floor(val / p), 2.0);
}

// Clareira suave no centro da tela (atrás do título, composer e chips), atenuada em miniaturas.
float bd_ascii_center_mask(vec2 cell_uv, float rx, float ry, float session_widen) {
    float thumb = 1.0 - smoothstep(200.0, 420.0, u_resolution.y);
    float widen = mix(1.0, session_widen, u_in_session);
    vec2 d = (cell_uv - vec2(0.50, 0.39)) / vec2(rx * widen, ry * widen);
    float r2 = dot(d, d);
    float clear_full = smoothstep(0.36, 1.48, r2);
    float clear_thumb = mix(0.35, 1.0, smoothstep(0.14, 0.95, r2));
    return mix(clear_full, clear_thumb, thumb);
}

// Faíscas sutis ao redor da região central (constelação discreta como na referência).
float bd_ascii_spark(vec2 cid, vec2 cell_uv, vec2 local_px, float s, float t, float seed) {
    float thumb = 1.0 - smoothstep(200.0, 420.0, u_resolution.y);
    if (thumb > 0.5 || u_in_session > 0.5) {
        return 0.0;
    }
    vec2 d = (cell_uv - vec2(0.50, 0.24)) / vec2(0.24, 0.19);
    float zone = exp(-dot(d, d) * 2.1);
    float h = bd_hash21(cid + vec2(seed, seed * 1.7));
    if (h < 0.948 || zone < 0.08) {
        return 0.0;
    }
    float tw = 0.5 + 0.5 * sin(t * (1.3 + fract(h * 37.0) * 1.7) + h * 62.83);
    float mask = smoothstep(0.28, 0.94, tw) * zone;
    int gidx = (h > 0.986) ? 11 : ((h > 0.972) ? 9 : ((h > 0.960) ? 2 : 0));
    return bd_ascii_glyph(gidx, local_px, s) * mask;
}
