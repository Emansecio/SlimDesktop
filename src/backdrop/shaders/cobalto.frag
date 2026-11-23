// Preset "Matriz Azul": topo grafite fosco calmo dissolvendo-se em cachos e cristas
// de pontos halftone azul-cobalto emergindo da base (família Matriz Prata / Laranja).

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;

    float cols = mix(56.0, 110.0, smoothstep(220.0, 900.0, u_resolution.y));
    vec2 grid = vec2(uv.x * cols * aspect, uv.y * cols);
    vec2 cid = floor(grid);
    vec2 cuv = fract(grid) - 0.5;
    vec2 cell_uv = vec2((cid.x + 0.5) / (cols * aspect), (cid.y + 0.5) / cols);

    float n1 = bd_fbm(cell_uv * vec2(3.4, 2.8) + vec2(-t * 0.045, t * 0.03));
    float n2 = bd_fbm(cell_uv * vec2(6.2, 5.2) + vec2(t * 0.03, -t * 0.035));
    float wave = mix(n1, n2, 0.42);

    // Cristas emergindo de baixo para cima (topo permanece limpo para leitura).
    float rise = smoothstep(0.28, 0.96, cell_uv.y + (wave - 0.5) * 0.52 - u_in_session * 0.08);
    // Bolsão cobalto marcante à direita inferior como na referência.
    float right_mass = exp(-pow((cell_uv.x - 0.88) / 0.26, 2.0)) * exp(-pow((cell_uv.y - 0.68) / 0.30, 2.0)) * 0.48;
    float left_mass  = exp(-pow((cell_uv.x - 0.14) / 0.28, 2.0)) * exp(-pow((cell_uv.y - 0.78) / 0.26, 2.0)) * 0.30;

    float density = clamp(rise * (0.48 + 0.78 * wave) + right_mass + left_mass - 0.12, 0.0, 1.0);
    float cell_rnd = bd_hash21(cid + vec2(3.7, 9.1));
    float sparse = smoothstep(0.05, 0.22, density) * mix(step(0.58, cell_rnd), 1.0, smoothstep(0.18, 0.38, density));

    float max_r = mix(0.41, 0.32, u_in_session);
    float radius = mix(0.06, max_r, pow(density, 1.08)) * sparse;
    float aa = 1.15 / max(u_resolution.y / cols, 6.0);
    float dot_mask = (1.0 - smoothstep(radius - aa, radius + aa, length(cuv))) * step(0.03, radius);

    // --- Versão escura (grafite fosco + pontos cobalto) ---
    vec3 dark_bg = vec3(0.095, 0.098, 0.108);
    vec3 dark_dot = mix(vec3(0.18, 0.35, 0.60), vec3(0.26, 0.49, 0.82), density);
    vec3 dark_col = mix(dark_bg, dark_dot, dot_mask * mix(0.86, 0.54, u_in_session));

    // --- Versão clara (papel gelo + pontos cobalto) ---
    vec3 light_bg = vec3(0.966, 0.972, 0.982);
    vec3 light_dot = mix(vec3(0.56, 0.70, 0.90), vec3(0.22, 0.44, 0.78), density);
    vec3 light_col = mix(light_bg, light_dot, dot_mask * mix(0.76, 0.46, u_in_session));

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
