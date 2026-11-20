// Preset "Matriz Laranja": grade halftone em laranja internacional / vermelhão vibrante sobre
// grafite fosco, com raios orgânicos pulsando suavemente (estética Braun / Nothing).

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;

    float cols = mix(56.0, 108.0, smoothstep(220.0, 900.0, u_resolution.y));
    vec2 grid = vec2(uv.x * cols * aspect, uv.y * cols);
    vec2 cid = floor(grid);
    vec2 cuv = fract(grid) - 0.5;
    vec2 cell_uv = vec2((cid.x + 0.5) / (cols * aspect), (cid.y + 0.5) / cols);

    float n1 = bd_fbm(cell_uv * vec2(3.0, 2.6) + vec2(t * 0.055 + 2.1, -t * 0.035));
    float n2 = bd_fbm(cell_uv * vec2(5.4, 4.8) - vec2(t * 0.035, t * 0.045 - 1.4));
    float wave = mix(n1, n2, 0.35);

    float cascade = smoothstep(0.84, 0.08, cell_uv.y + (wave - 0.5) * 0.56);
    float side_lobe = exp(-pow((cell_uv.x - 0.08) / 0.24, 2.0)) * exp(-pow((cell_uv.y - 0.38) / 0.28, 2.0)) * 0.42;
    float right_lobe = exp(-pow((cell_uv.x - 0.90) / 0.24, 2.0)) * exp(-pow((cell_uv.y - 0.22) / 0.26, 2.0)) * 0.36;
    float center_calm = exp(-pow((cell_uv.x - 0.50) / 0.34, 2.0)) * exp(-pow((cell_uv.y - 0.48) / 0.22, 2.0)) * 0.24;

    float density = clamp(cascade * (0.55 + 0.72 * wave) + side_lobe + right_lobe - center_calm - 0.16, 0.0, 1.0);
    float cell_rnd = bd_hash21(cid + vec2(17.0, 3.0));
    float sparse = smoothstep(0.04, 0.24, density) * mix(step(0.55, cell_rnd), 1.0, smoothstep(0.18, 0.38, density));

    float max_r = mix(0.39, 0.30, u_in_session);
    float radius = mix(0.05, max_r, pow(density, 1.15)) * sparse;
    float aa = 1.15 / max(u_resolution.y / cols, 6.0);
    float dot_mask = (1.0 - smoothstep(radius - aa, radius + aa, length(cuv))) * step(0.025, radius);

    // --- Versão escura (grafite fosco + laranja vermelhão vibrante) ---
    vec3 dark_bg = vec3(0.074, 0.073, 0.078);
    vec3 dark_dot = mix(vec3(0.64, 0.22, 0.10), vec3(0.90, 0.34, 0.16), density);
    vec3 dark_col = mix(dark_bg, dark_dot, dot_mask * mix(0.74, 0.44, u_in_session));

    // --- Versão clara (papel marfim + pontos vermelhão) ---
    vec3 light_bg = vec3(0.974, 0.968, 0.962);
    vec3 light_dot = mix(vec3(0.93, 0.62, 0.50), vec3(0.86, 0.31, 0.15), density);
    vec3 light_col = mix(light_bg, light_dot, dot_mask * mix(0.70, 0.38, u_in_session));

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
