// Preset "Antigravity": vazio superior profundo, névoa azul-petróleo/índigo emergindo da base
// e malha ondulante de micropontos revelada pela luminosidade da névoa.

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;

    // Deformação orgânica lenta para a névoa respirar de forma quase imperceptível.
    vec2 cloud_uv = vec2(uv.x * 2.2, uv.y * 1.9);
    float n1 = bd_fbm(cloud_uv + vec2(t * 0.045, -t * 0.028));
    float n2 = bd_fbm(cloud_uv * 1.7 - vec2(t * 0.032, t * 0.022));
    float mist = mix(n1, n2, 0.45);

    // Na conversa, a névoa fica ligeiramente mais baixa para deixar a leitura bem limpa.
    float rise = mix(0.0, 0.05, u_in_session);
    float y = uv.y + rise;

    // Quatro lobos atmosféricos suaves ancorados na borda inferior.
    vec2 c_left = vec2(0.18 + 0.05 * sin(t * 0.17), 0.97 + 0.03 * cos(t * 0.13));
    vec2 c_mid  = vec2(0.45 + 0.04 * cos(t * 0.15), 0.95 + 0.03 * sin(t * 0.19));
    vec2 c_teal = vec2(0.69 + 0.05 * sin(t * 0.14 + 1.2), 0.91 + 0.04 * cos(t * 0.16));
    vec2 c_far  = vec2(0.92 + 0.03 * cos(t * 0.12), 0.98);

    vec2 p_left = (vec2(uv.x, y) - c_left) / vec2(0.50, 0.44);
    vec2 p_mid  = (vec2(uv.x, y) - c_mid)  / vec2(0.46, 0.42);
    vec2 p_teal = (vec2(uv.x, y) - c_teal) / vec2(0.44, 0.48);
    vec2 p_far  = (vec2(uv.x, y) - c_far)  / vec2(0.36, 0.38);

    float w_left = exp(-dot(p_left, p_left) * 1.85) * (0.78 + 0.38 * mist);
    float w_mid  = exp(-dot(p_mid, p_mid)   * 1.95) * (0.76 + 0.42 * n1);
    float w_teal = exp(-dot(p_teal, p_teal) * 1.75) * (0.82 + 0.40 * n2);
    float w_far  = exp(-dot(p_far, p_far)   * 2.20) * (0.70 + 0.35 * mist);

    // Máscara vertical: topo quase puro, névoa crescendo na metade inferior.
    float lower = smoothstep(0.34, 0.96, y + (mist - 0.5) * 0.18);

    // --- Versão escura (fiel à referência) ---
    vec3 dark_base = vec3(0.022, 0.025, 0.033);
    vec3 dark_col = dark_base;
    dark_col += vec3(0.065, 0.145, 0.285) * w_left * lower;
    dark_col += vec3(0.075, 0.195, 0.315) * w_mid  * lower;
    dark_col += vec3(0.115, 0.295, 0.365) * w_teal * lower;
    dark_col += vec3(0.060, 0.155, 0.235) * w_far  * lower;
    // Pequeno núcleo luminoso ciano suave no centro-direita inferior.
    float core = exp(-dot(p_teal * 1.55, p_teal * 1.55) * 2.2) * lower;
    dark_col += vec3(0.085, 0.175, 0.205) * core;

    // --- Versão clara (névoa gelo/ardósia suave) ---
    vec3 light_base = vec3(0.968, 0.974, 0.986);
    vec3 light_col = light_base;
    light_col = mix(light_col, vec3(0.84, 0.90, 0.97), clamp(w_left * lower * 0.72, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.81, 0.91, 0.95), clamp(w_mid  * lower * 0.65, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.77, 0.90, 0.93), clamp(w_teal * lower * 0.78, 0.0, 1.0));

    // --- Malha ondulante de micropontos (dot-matrix wave field) ---
    vec2 ap = vec2((uv.x - 0.5) * aspect, uv.y);
    float wave1 = sin(ap.x * 3.1 + t * 0.28) * 0.032 + cos(ap.x * 1.6 - ap.y * 2.8 + t * 0.20) * 0.022;
    float wave2 = sin(ap.x * 2.3 - ap.y * 4.2 - t * 0.24) * 0.018;

    // Leve perspectiva no espaçamento para a grade parecer uma superfície fluida.
    float persp = 1.0 + (1.0 - uv.y) * 0.32;
    vec2 grid_p = vec2(
        ap.x * 86.0 * persp + wave2 * 65.0,
        (ap.y - 0.52 + wave1) * 86.0 * persp
    );
    vec2 cell_id = floor(grid_p);
    vec2 cell_uv = fract(grid_p) - 0.5;

    // Variação sutil por ponto para cintilação suave e orgânica.
    float jitter = bd_hash21(cell_id);
    float pulse = 0.78 + 0.22 * sin(t * 0.85 + jitter * 6.28318 + ap.x * 2.5);
    float dot_r = mix(0.11, 0.165, pulse);
    float dot_shape = 1.0 - smoothstep(dot_r * 0.42, dot_r, length(cell_uv));

    // Envelopes ondulados onde os pontos aparecem (dois bolsões fluidos como na referência).
    float band_y = smoothstep(0.50, 0.74, uv.y + wave1 * 1.4) * (1.0 - smoothstep(0.92, 1.03, uv.y));
    float pocket = smoothstep(0.28, 0.78, bd_fbm(vec2(uv.x * 3.4 - t * 0.03, uv.y * 2.8 + wave1 * 4.0)));
    float edge_x = smoothstep(0.02, 0.18, uv.x) * smoothstep(0.98, 0.80, uv.x);
    float nebula_energy = clamp(w_left * 0.55 + w_mid * 0.85 + w_teal * 1.15 + w_far * 0.4, 0.0, 1.2);
    float dot_alpha = dot_shape * band_y * edge_x * mix(0.32, 1.0, pocket) * clamp(nebula_energy, 0.15, 1.0);

    dark_col += vec3(0.62, 0.82, 0.94) * dot_alpha * 0.34;
    light_col = mix(light_col, vec3(0.28, 0.45, 0.60), clamp(dot_alpha * 0.28, 0.0, 1.0));

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
