// Preset "Matriz Prata": grade halftone monocromática com pontos de raio variável modulados por
// nuvens orgânicas que dissolvem suavemente em direção à base (estética suíça / Nothing).

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;

    // Grade quadrada fina que se adapta entre miniaturas (FBO) e tela cheia desktop.
    float cols = mix(56.0, 108.0, smoothstep(220.0, 900.0, u_resolution.y));
    vec2 grid = vec2(uv.x * cols * aspect, uv.y * cols);
    vec2 cid = floor(grid);
    vec2 cuv = fract(grid) - 0.5;

    // Coordenada normalizada do centro da célula para que cada ponto tenha raio uniforme.
    vec2 cell_uv = vec2((cid.x + 0.5) / (cols * aspect), (cid.y + 0.5) / cols);

    // Campo orgânico lento que decide o tamanho dos pontos (mais denso no alto e laterais,
    // dissolvendo suavemente em áreas calmas embaixo).
    float n1 = bd_fbm(cell_uv * vec2(3.0, 2.6) + vec2(t * 0.055, -t * 0.035));
    float n2 = bd_fbm(cell_uv * vec2(5.4, 4.8) - vec2(t * 0.035, t * 0.045));
    float wave = mix(n1, n2, 0.35);

    // Cascata do topo para baixo, deixando a metade inferior mais limpa como na referência.
    float cascade = smoothstep(0.84, 0.08, cell_uv.y + (wave - 0.5) * 0.56);
    // Bolsões de densidade na lateral esquerda/direita superior (assinatura da referência).
    float side_lobe = exp(-pow((cell_uv.x - 0.08) / 0.24, 2.0)) * exp(-pow((cell_uv.y - 0.38) / 0.28, 2.0)) * 0.42;
    float right_lobe = exp(-pow((cell_uv.x - 0.90) / 0.24, 2.0)) * exp(-pow((cell_uv.y - 0.22) / 0.26, 2.0)) * 0.36;
    // Clareira sutil atrás do bloco central de texto/composer para leitura sem esforço.
    float center_calm = exp(-pow((cell_uv.x - 0.50) / 0.34, 2.0)) * exp(-pow((cell_uv.y - 0.48) / 0.22, 2.0)) * 0.24;

    float density = clamp(cascade * (0.55 + 0.72 * wave) + side_lobe + right_lobe - center_calm - 0.16, 0.0, 1.0);
    // Pequeno desbaste orgânico na zona de transição para pontos isolados cintilarem.
    float cell_rnd = bd_hash21(cid);
    float sparse = smoothstep(0.04, 0.24, density) * mix(step(0.55, cell_rnd), 1.0, smoothstep(0.18, 0.38, density));

    float max_r = mix(0.39, 0.30, u_in_session);
    float radius = mix(0.05, max_r, pow(density, 1.15)) * sparse;
    float aa = 1.15 / max(u_resolution.y / cols, 6.0);
    float dot_mask = (1.0 - smoothstep(radius - aa, radius + aa, length(cuv))) * step(0.025, radius);

    // --- Versão escura (grafite fosco + pontos prata) ---
    vec3 dark_bg = vec3(0.075, 0.077, 0.082);
    vec3 dark_dot = mix(vec3(0.42, 0.43, 0.46), vec3(0.62, 0.63, 0.67), density);
    vec3 dark_col = mix(dark_bg, dark_dot, dot_mask * mix(0.70, 0.42, u_in_session));

    // --- Versão clara (papel fosco + pontos grafite) ---
    vec3 light_bg = vec3(0.968, 0.969, 0.974);
    vec3 light_dot = mix(vec3(0.72, 0.74, 0.78), vec3(0.36, 0.38, 0.43), density);
    vec3 light_col = mix(light_bg, light_dot, dot_mask * mix(0.68, 0.38, u_in_session));

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
