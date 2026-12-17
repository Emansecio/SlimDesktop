// Preset "Cítrico": malha difusa orgânica em amarelo-lima, verde-folha, menta suave
// e cinza-prata acetinado.

void main() {
    vec2 uv = v_uv;
    float t = u_time;

    // Movimento respiratório muito suave dos campos de cor.
    vec2 p_yellow = vec2(0.18 + 0.04 * sin(t * 0.18), 0.34 + 0.03 * cos(t * 0.14));
    vec2 p_lime   = vec2(0.34 + 0.03 * cos(t * 0.15), 0.72 + 0.04 * sin(t * 0.16));
    vec2 p_mint   = vec2(0.62 + 0.04 * sin(t * 0.13 + 1.0), 0.38 + 0.04 * cos(t * 0.17));
    vec2 p_mint2  = vec2(0.84 + 0.03 * cos(t * 0.16), 0.78 + 0.03 * sin(t * 0.12));
    vec2 p_silver = vec2(0.76 + 0.03 * sin(t * 0.11), 0.12 + 0.03 * cos(t * 0.13));

    float w_yellow = exp(-dot((uv - p_yellow) / vec2(0.34, 0.38), (uv - p_yellow) / vec2(0.34, 0.38)));
    float w_lime   = exp(-dot((uv - p_lime)   / vec2(0.38, 0.36), (uv - p_lime)   / vec2(0.38, 0.36)));
    float w_mint   = exp(-dot((uv - p_mint)   / vec2(0.36, 0.38), (uv - p_mint)   / vec2(0.36, 0.38)));
    float w_mint2  = exp(-dot((uv - p_mint2)  / vec2(0.32, 0.34), (uv - p_mint2)  / vec2(0.32, 0.34)));
    float w_silver = exp(-dot((uv - p_silver) / vec2(0.42, 0.32), (uv - p_silver) / vec2(0.42, 0.32)));

    // --- Versão clara (fiel à referência vibrante e luminosa) ---
    vec3 base_light = vec3(0.77, 0.78, 0.80); // prata neutro suave
    vec3 light_col = base_light;
    light_col = mix(light_col, vec3(0.60, 0.93, 0.67), clamp((w_mint + w_mint2 * 0.85) * 0.88, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.56, 0.82, 0.24), clamp(w_lime * 0.86, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.92, 0.87, 0.06), clamp(w_yellow * 0.92, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.78, 0.80, 0.83), clamp(w_silver * 0.72, 0.0, 1.0));

    // --- Versão escura (oliva profundo + brilho esmeralda-lima calibrado para texto claro) ---
    vec3 base_dark = vec3(0.068, 0.078, 0.072);
    vec3 dark_col = base_dark;
    dark_col += vec3(0.10, 0.30, 0.20) * (w_mint + w_mint2 * 0.8) * 0.62;
    dark_col += vec3(0.19, 0.32, 0.06) * w_lime * 0.78;
    dark_col += vec3(0.34, 0.33, 0.03) * w_yellow * 0.74;
    dark_col = mix(dark_col, vec3(0.10, 0.11, 0.12), clamp(w_silver * 0.48, 0.0, 1.0));

    float grain = (bd_hash21(gl_FragCoord.xy * 0.7 + vec2(3.1, 17.7)) - 0.5) * 0.016;
    light_col = clamp(light_col + grain * 0.6, 0.0, 1.0);
    dark_col = clamp(dark_col + grain, 0.0, 1.0);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
