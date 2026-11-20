// Preset "Prisma": onda sedosa escultural azul-ardósia com dispersão cromática
// (coral/pêssego -> creme suave -> ciano) na crista e granulação cinematográfica fina.

float prisma_main_curve(float x, float t) {
    // Pico assimétrico suave um pouco à esquerda do centro, posicionado na metade inferior para
    // manter o composer e os atalhos sobre o topo calmo e escuro.
    float drift = 0.014 * sin(t * 0.22) + 0.007 * cos(t * 0.15 + x * 2.4);
    float peak_x = 0.43 + 0.024 * sin(t * 0.14);
    float dx = (x - peak_x);
    float dome = exp(-dx * dx * 7.2) * 0.25;
    float shoulder_l = exp(-pow(x - 0.08, 2.0) * 14.0) * 0.045;
    float slope_r = 0.10 * smoothstep(0.42, 1.05, x);
    return 0.81 - dome - shoulder_l + slope_r + drift;
}

float prisma_veil1_curve(float x, float t) {
    // Véu translúcido superior que arqueia acima da crista principal e varre até a direita.
    float drift = 0.011 * cos(t * 0.18 + x * 1.9);
    float dx = x - (0.34 + 0.02 * cos(t * 0.13));
    float arch = exp(-dx * dx * 5.8) * 0.23;
    float tail = 0.05 * smoothstep(0.35, 1.0, x) - 0.035 * sin(x * 3.1 + t * 0.11);
    return 0.68 - arch + tail + drift;
}

float prisma_veil2_curve(float x, float t) {
    float drift = 0.009 * sin(t * 0.20 - x * 2.1);
    float dx = x - (0.40 + 0.018 * sin(t * 0.16));
    float arch = exp(-dx * dx * 6.8) * 0.23;
    float tail = 0.075 * smoothstep(0.40, 1.0, x);
    return 0.74 - arch + tail + drift;
}

void main() {
    vec2 uv = v_uv;
    float t = u_time;

    // Na conversa, abaixa um pouco mais a onda para preservar leitura confortável.
    float y_shift = mix(0.0, 0.045, u_in_session);
    float y = uv.y - y_shift;
    float x = uv.x;

    float y_main  = prisma_main_curve(x, t);
    float y_veil1 = prisma_veil1_curve(x, t);
    float y_veil2 = prisma_veil2_curve(x, t);

    float d_main  = y - y_main;
    float d_veil1 = y - y_veil1;
    float d_veil2 = y - y_veil2;

    // Espessura da faixa prismática: nítida no ápice, florescendo nas encostas laterais.
    float shoulder_boost = 1.0 + 0.60 * smoothstep(0.10, 0.42, abs(x - 0.43));
    float w = 0.027 * shoulder_boost;

    // --- Versão escura (fiel à referência, calibrada para não estourar texto branco) ---
    vec3 dark_col = vec3(0.014, 0.016, 0.022);

    // 1) Véus translúcidos superiores (dobras de seda azul-petróleo atrás da crista principal).
    float in_veil1 = smoothstep(-0.008, 0.025, d_veil1) * (1.0 - smoothstep(-0.01, 0.025, d_main));
    float veil1_rim = exp(-pow(d_veil1 / 0.016, 2.0)) * smoothstep(0.02, 0.98, x);
    float veil1_grad = exp(-max(d_veil1, 0.0) * 5.2);
    dark_col += vec3(0.085, 0.160, 0.245) * in_veil1 * (0.35 + 0.65 * veil1_grad);
    dark_col += vec3(0.32, 0.49, 0.65) * veil1_rim * 0.44;

    float in_veil2 = smoothstep(-0.006, 0.022, d_veil2) * (1.0 - smoothstep(-0.01, 0.02, d_main));
    float veil2_rim = exp(-pow(d_veil2 / 0.013, 2.0)) * smoothstep(0.14, 0.92, x);
    dark_col += vec3(0.055, 0.120, 0.205) * in_veil2 * 0.52;
    dark_col += vec3(0.25, 0.41, 0.58) * veil2_rim * 0.30;

    // 2) Corpo da onda principal (seda azul-marinho profunda clareando suavemente na base direita).
    float inside = smoothstep(-0.012, 0.028, d_main);
    float depth = clamp(d_main / 0.48, 0.0, 1.0);
    float sheen_lobe = exp(-pow((x - 0.72) / 0.55, 2.0)) * smoothstep(0.12, 0.92, depth);
    float deep_hollow = exp(-pow((x - 0.38) / 0.34, 2.0)) * exp(-pow((depth - 0.34) / 0.28, 2.0));

    vec3 body_dark = mix(vec3(0.030, 0.058, 0.110), vec3(0.19, 0.31, 0.44), pow(depth, 1.25));
    body_dark += vec3(0.13, 0.22, 0.32) * sheen_lobe;
    body_dark *= (1.0 - 0.56 * deep_hollow);
    dark_col = mix(dark_col, body_dark, inside);

    // 3) Dispersão cromática / refração espectral ao longo da crista principal.
    float disp = 0.012 * shoulder_boost;
    float g_warm = exp(-pow((d_main + disp * 0.70) / (w * 0.95), 2.0));
    float g_core = exp(-pow((d_main - disp * 0.05) / (w * 0.58), 2.0));
    float g_cyan = exp(-pow((d_main - disp * 1.15) / (w * 1.15), 2.0));
    float g_blue = exp(-pow((d_main - disp * 2.45) / (w * 1.90), 2.0));

    float crest_mod = mix(0.60, 0.96, smoothstep(0.06, 0.38, abs(x - 0.43)));

    vec3 prism_dark = vec3(0.0);
    prism_dark += vec3(0.88, 0.41, 0.26) * g_warm * 0.72;
    prism_dark += vec3(0.95, 0.79, 0.68) * g_core * 0.42;
    prism_dark += vec3(0.32, 0.70, 0.88) * g_cyan * 0.62;
    prism_dark += vec3(0.13, 0.32, 0.58) * g_blue * 0.54;
    dark_col += prism_dark * crest_mod;
    // Compressão suave (soft knee) para manter a crista luminosa sem estourar em branco puro.
    dark_col = dark_col / (vec3(1.0) + dark_col * 0.22);

    // 4) Granulação cinematográfica sutil sobre as áreas iluminadas.
    float lum = dot(dark_col, vec3(0.299, 0.587, 0.114));
    float grain = (bd_hash21(gl_FragCoord.xy * 0.85 + vec2(17.3, 9.1)) - 0.5);
    dark_col += grain * 0.034 * smoothstep(0.02, 0.24, lum);

    // --- Versão clara (seda pérola/gelo com refração pastel suave) ---
    vec3 light_col = vec3(0.972, 0.976, 0.985);
    vec3 body_light = mix(vec3(0.86, 0.91, 0.96), vec3(0.76, 0.84, 0.92), pow(depth, 1.1));
    light_col = mix(light_col, vec3(0.89, 0.93, 0.97), clamp(in_veil1 * 0.6 + veil1_rim * 0.35, 0.0, 1.0));
    light_col = mix(light_col, body_light, inside * 0.85);
    light_col = mix(light_col, vec3(0.99, 0.82, 0.74), clamp(g_warm * crest_mod * 0.52, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.75, 0.91, 0.98), clamp(g_cyan * crest_mod * 0.50, 0.0, 1.0));
    light_col += grain * 0.018 * inside;

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
