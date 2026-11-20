// Preset "Espectro": ondas desfocadas de luz cinematográfica (azul-petróleo, carmesim/laranja
// quente, branco-gelo e cobalto elétrico sobre base abissal).

void main() {
    vec2 uv = v_uv;
    float t = u_time;

    // Ondulação líquida muito lenta, como luz refratada em vidro fosco.
    float w1 = 0.065 * sin(uv.x * 2.6 + t * 0.22) + 0.035 * cos(uv.x * 4.1 - t * 0.16);
    float w2 = 0.055 * cos(uv.x * 2.1 - t * 0.19 + 1.2) + 0.03 * sin(uv.x * 3.4 + t * 0.14);
    float y = uv.y;

    // Curvas das camadas de cor (adaptadas à janela horizontal do desktop).
    float y_warm   = 0.42 + w1 * 0.65 - 0.05 * smoothstep(0.0, 1.0, uv.x);
    float y_ice    = 0.57 + w2 * 0.70 - 0.08 * sin(uv.x * 2.4 + 0.6);
    float y_cobalt = 0.66 + w1 * 0.55 - 0.07 * smoothstep(0.15, 0.95, uv.x);
    float y_rim    = 0.86 - 0.08 * exp(-pow((uv.x - 0.48) / 0.42, 2.0)) + w2 * 0.35;

    // --- Versão escura (rica e cinematográfica) ---
    // Topo azul-oceano profundo descendo para abismo escuro antes da faixa quente.
    vec3 dark_col = mix(vec3(0.08, 0.30, 0.45), vec3(0.02, 0.07, 0.12), smoothstep(0.0, 0.34, y));

    // Faixa difusa violeta-avermelhada / carmesim-laranja quente (assinatura da referência).
    float warm_band = exp(-pow((y - y_warm) / 0.135, 2.0));
    float warm_hot = exp(-pow((y - (y_warm + 0.02)) / 0.075, 2.0)) * smoothstep(0.05, 0.88, uv.x);
    vec3 warm_col = mix(vec3(0.46, 0.24, 0.38), vec3(0.78, 0.22, 0.10), smoothstep(0.08, 0.72, uv.x));
    dark_col = mix(dark_col, warm_col, clamp(warm_band * 0.82, 0.0, 1.0));
    dark_col += vec3(0.32, 0.12, 0.04) * warm_hot * 0.55;

    // Faixa branco-gelo / ciano-claro suave fluindo da esquerda para o centro-direita.
    float ice_left = exp(-pow((y - y_ice) / 0.115, 2.0)) * (1.0 - smoothstep(0.12, 0.78, uv.x));
    float ice_right = exp(-pow((y - (y_cobalt + 0.03)) / 0.10, 2.0)) * smoothstep(0.32, 0.96, uv.x);
    dark_col = mix(dark_col, vec3(0.56, 0.72, 0.80), clamp(ice_left * 0.75, 0.0, 1.0));
    dark_col = mix(dark_col, vec3(0.36, 0.74, 0.84), clamp(ice_right * 0.78, 0.0, 1.0));

    // Arco azul-cobalto / cerúleo envolvente.
    float cobalt = exp(-pow((y - y_cobalt) / 0.095, 2.0)) * smoothstep(0.08, 0.92, uv.x);
    dark_col = mix(dark_col, vec3(0.06, 0.36, 0.68), clamp(cobalt * 0.80, 0.0, 1.0));

    // Base abissal escura com arco inferior ciano sutil (igual à parte de baixo da referência).
    float dark_floor = smoothstep(0.68, 0.90, y - w2 * 0.35);
    dark_col = mix(dark_col, vec3(0.015, 0.014, 0.018), dark_floor * 0.92);
    float lower_arc = exp(-pow((y - y_rim) / 0.065, 2.0)) * exp(-pow((uv.x - 0.50) / 0.48, 2.0));
    dark_col += vec3(0.08, 0.36, 0.52) * lower_arc * 0.90;

    // Atenuação elegante no modo escuro para que o texto branco fique sempre confortável de ler.
    dark_col *= 0.80;
    // Granulação sutil de lente desfocada.
    float grain = (bd_hash21(gl_FragCoord.xy * 0.9 + vec2(3.1, 7.7)) - 0.5) * 0.022;
    dark_col = clamp(dark_col + grain, 0.0, 1.0);

    // --- Versão clara (aquarela luminosa pastel) ---
    vec3 light_col = mix(vec3(0.84, 0.91, 0.96), vec3(0.96, 0.97, 0.98), smoothstep(0.0, 0.45, y));
    light_col = mix(light_col, vec3(0.97, 0.84, 0.80), clamp(warm_band * 0.55, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.79, 0.91, 0.97), clamp((cobalt + ice_right) * 0.45, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.88, 0.92, 0.96), dark_floor * 0.35);
    light_col = clamp(light_col + grain * 0.5, 0.0, 1.0);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
