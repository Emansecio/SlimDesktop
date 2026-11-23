// Preset "Crepúsculo": névoa etérea em preto-obsidiana, violeta-ameixa, sussurro
// âmbar à esquerda e brilho azul-cobalto no canto inferior direito.

void main() {
    vec2 uv = v_uv;
    float t = u_time;

    // Deformação orgânica suave criando véus diagonais de fumaça.
    float q1 = bd_fbm(uv * vec2(2.3, 2.0) + vec2(t * 0.028, -t * 0.018));
    float q2 = bd_fbm(uv * vec2(3.6, 3.2) - vec2(t * 0.020, t * 0.025));
    vec2 p = uv + (vec2(q1, q2) - 0.5) * 0.16;

    // Faixa diagonal etérea do canto superior esquerdo ao inferior direito.
    float veil = exp(-pow(((p.x * 0.75 - p.y * 0.65) + 0.12) / 0.36, 2.0));
    float w_violet_top = exp(-dot((p - vec2(0.18, 0.16)) / vec2(0.34, 0.26), (p - vec2(0.18, 0.16)) / vec2(0.34, 0.26)));
    float w_violet_bot = exp(-dot((p - vec2(0.46, 0.80)) / vec2(0.38, 0.28), (p - vec2(0.46, 0.80)) / vec2(0.38, 0.28)));
    float w_amber      = exp(-dot((p - vec2(0.06, 0.40)) / vec2(0.22, 0.20), (p - vec2(0.06, 0.40)) / vec2(0.22, 0.20)));
    float w_slate      = exp(-dot((p - vec2(0.36, 0.50)) / vec2(0.30, 0.26), (p - vec2(0.36, 0.50)) / vec2(0.30, 0.26)));
    float w_cobalt     = exp(-dot((p - vec2(0.92, 0.88)) / vec2(0.28, 0.26), (p - vec2(0.92, 0.88)) / vec2(0.28, 0.26)));

    // --- Versão escura (fiel à referência) ---
    vec3 dark_col = vec3(0.016, 0.015, 0.024);
    dark_col += vec3(0.18, 0.19, 0.27) * w_slate * veil * 0.65;
    dark_col += vec3(0.24, 0.08, 0.38) * (w_violet_top * 0.78 + w_violet_bot * 0.95);
    dark_col += vec3(0.28, 0.15, 0.06) * w_amber * 0.55;
    dark_col += vec3(0.10, 0.26, 0.68) * w_cobalt * 0.78;

    // Canto superior direito mantido bem calmo em preto puro.
    float void_tr = exp(-dot((uv - vec2(0.88, 0.14)) / vec2(0.36, 0.36), (uv - vec2(0.88, 0.14)) / vec2(0.36, 0.36)));
    dark_col *= (1.0 - 0.82 * void_tr);

    // Pincelada sutil vertical/diagonal como na referência.
    float streak = (bd_vnoise(vec2(gl_FragCoord.x * 0.38, gl_FragCoord.y * 0.04)) - 0.5) * 0.024;
    float grain  = (bd_hash21(gl_FragCoord.xy * 0.8 + vec2(13.1, 29.7)) - 0.5) * 0.020;
    dark_col = clamp(dark_col + streak + grain, 0.0, 1.0);

    // --- Versão clara (névoa lavanda-ardósia com toque cobalto e pêssego) ---
    vec3 light_col = vec3(0.964, 0.962, 0.976);
    light_col = mix(light_col, vec3(0.85, 0.78, 0.95), clamp((w_violet_top + w_violet_bot) * 0.55, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.94, 0.86, 0.80), clamp(w_amber * 0.45, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.76, 0.84, 0.97), clamp(w_cobalt * 0.62, 0.0, 1.0));
    light_col = clamp(light_col + streak * 0.4 + grain * 0.5, 0.0, 1.0);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
