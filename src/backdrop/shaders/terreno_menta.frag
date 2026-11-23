// Preset "Terreno Menta": malha topográfica 3D de pontos esmeralda e branco-menta
// ascendente sob céu noturno verde-pinho.

float terreno_height(vec2 xz, float t) {
    float wave_a = sin(xz.x * 1.25 + t * 0.20) * cos(xz.y * 1.10 - t * 0.14) * 0.22;
    float wave_b = sin(xz.x * 2.40 - xz.y * 1.70 + t * 0.16) * 0.09;
    float ridge  = exp(-pow((xz.x - 0.55) / 1.35, 2.0)) * 0.26;
    return -0.22 + wave_a + wave_b + ridge;
}

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;

    // Sistema de projeção 3D simplificado com refinamento iterativo de profundidade (5 passos),
    // garantindo pontos em verdadeira perspectiva sem artefatos de serrilhado.
    vec2 sc = vec2((uv.x - 0.5) * aspect, 0.54 - uv.y + u_in_session * 0.05);

    // Plano base sob a câmera; y_cam > terrain implica área acima da linha do horizonte.
    float z = 1.9 / max(0.28 - sc.y, 0.22);
    float h = 0.0;
    for (int i = 0; i < 5; i++) {
        vec2 xz = vec2(sc.x * z * 1.15, z);
        h = terreno_height(xz, t);
        float target_z = (0.65 - h) / max(0.06 - sc.y, 0.06);
        z = mix(z, clamp(target_z, 0.7, 7.5), 0.55);
    }

    vec2 xz = vec2(sc.x * z * 1.15, z);
    h = terreno_height(xz, t);
    float proj_y = (h - 0.65) / z + 0.06;
    float in_terrain = smoothstep(0.06, 0.005, sc.y - proj_y);

    // Densidade da malha ajustada entre miniaturas e desktop.
    float freq = mix(10.0, 15.0, smoothstep(220.0, 900.0, u_resolution.y));
    vec2 g = xz * freq;
    vec2 cuv = fract(g) - 0.5;
    float dot_r = mix(0.25, 0.14, smoothstep(1.2, 6.2, z));
    float aa = 0.065;
    float dot_mask = (1.0 - smoothstep(dot_r - aa, dot_r + aa, length(cuv))) * in_terrain;

    // Luminosidade nas cristas mais altas e à direita média como na referência.
    float peak = clamp((h + 0.35) * 1.45, 0.0, 1.0);
    float crest_glow = exp(-pow((xz.x - 0.55) / 1.1, 2.0)) * exp(-pow((z - 2.4) / 1.2, 2.0));
    float dist_fade = 1.0 - smoothstep(3.8, 7.2, z);
    float energy = clamp(dot_mask * dist_fade * (0.45 + 0.65 * peak), 0.0, 1.0) * mix(1.0, 0.62, u_in_session);

    // --- Versão escura (pinho profundo + pontos esmeralda -> menta-luminosa) ---
    vec3 dark_bg = vec3(0.012, 0.042, 0.022);
    dark_bg += vec3(0.02, 0.09, 0.05) * crest_glow * in_terrain * 0.55;
    vec3 mint_dot = mix(vec3(0.18, 0.58, 0.36), vec3(0.84, 0.99, 0.90), clamp(peak * 0.72 + crest_glow * 0.58, 0.0, 1.0));
    vec3 dark_col = mix(dark_bg, mint_dot, energy);

    // --- Versão clara (papel menta suave + grade esmeralda) ---
    vec3 light_bg = vec3(0.958, 0.978, 0.966);
    vec3 light_dot = mix(vec3(0.32, 0.68, 0.48), vec3(0.10, 0.46, 0.28), peak);
    vec3 light_col = mix(light_bg, light_dot, energy * 0.68);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
