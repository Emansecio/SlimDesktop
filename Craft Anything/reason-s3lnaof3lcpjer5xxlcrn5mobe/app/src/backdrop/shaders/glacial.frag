// Preset "Glacial": faixas diagonais luminosas de azul-safira a azul-gelo acetinado
// com granulação analógica sutil.

void main() {
    vec2 uv = v_uv;
    float t = u_time;

    // Deformação fluida lenta para as dobras de luz respirarem suavemente.
    float w1 = bd_fbm(uv * vec2(1.9, 2.2) + vec2(t * 0.032, -t * 0.022));
    float w2 = bd_fbm(uv * vec2(3.1, 2.6) - vec2(t * 0.021, t * 0.028));
    vec2 p = uv + (vec2(w1, w2) - 0.5) * 0.12;

    // Três faixas diagonais fluidas inspiradas na referência.
    float diag_top_right = exp(-pow(((p.x * 0.78 - p.y * 0.62) - 0.42) / 0.22, 2.0));
    float diag_mid = exp(-pow(((p.x * 0.68 + p.y * 0.74) - 0.84) / 0.24, 2.0));
    float core_ice = exp(-dot((p - vec2(0.46, 0.64)) / vec2(0.30, 0.23), (p - vec2(0.46, 0.64)) / vec2(0.30, 0.23)));
    float upper_ice = exp(-dot((p - vec2(0.76, 0.12)) / vec2(0.28, 0.20), (p - vec2(0.76, 0.12)) / vec2(0.28, 0.20)));
    float left_sheen = exp(-dot((p - vec2(0.10, 0.44)) / vec2(0.24, 0.30), (p - vec2(0.10, 0.44)) / vec2(0.24, 0.30)));

    // --- Versão escura (safira abissal + seda cerúlea + brilho azul-gelo controlado) ---
    vec3 abyss = vec3(0.035, 0.075, 0.165);
    vec3 royal = vec3(0.075, 0.28, 0.62);
    vec3 azure = vec3(0.15, 0.52, 0.88);
    vec3 ice   = vec3(0.68, 0.88, 0.98);

    vec3 dark_col = abyss;
    dark_col = mix(dark_col, royal, clamp(diag_top_right * 0.82 + diag_mid * 0.65, 0.0, 1.0));
    dark_col = mix(dark_col, azure, clamp(left_sheen * 0.72 + diag_mid * 0.55, 0.0, 1.0));
    float lum_peak = clamp(core_ice * 0.78 + upper_ice * 0.68, 0.0, 1.0) * mix(1.0, 0.62, u_in_session);
    dark_col = mix(dark_col, ice, lum_peak * 0.78);

    // Vinheta calma nas bordas superior-esquerda e inferior-direita como na referência.
    float corner_calm = exp(-dot(uv / 0.34, uv / 0.34)) + exp(-dot((uv - 1.0) / 0.36, (uv - 1.0) / 0.36));
    dark_col = mix(dark_col, vec3(0.025, 0.055, 0.125), clamp(corner_calm * 0.62, 0.0, 0.85));

    // Granulação fotográfica tátil.
    float grain = (bd_hash21(gl_FragCoord.xy * 0.85 + vec2(7.3, 19.1)) - 0.5) * 0.032;
    dark_col = clamp(dark_col + grain, 0.0, 1.0);

    // --- Versão clara (gelo perolado com fitas ciano-cerúleas luminosas) ---
    vec3 light_col = vec3(0.90, 0.96, 1.00);
    light_col = mix(light_col, vec3(0.60, 0.82, 0.97), clamp(diag_mid * 0.65 + left_sheen * 0.55, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.32, 0.66, 0.94), clamp(diag_top_right * 0.45 + corner_calm * 0.35, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.95, 0.98, 1.00), clamp((core_ice + upper_ice) * 0.55, 0.0, 1.0));
    light_col = clamp(light_col + grain * 0.55, 0.0, 1.0);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
